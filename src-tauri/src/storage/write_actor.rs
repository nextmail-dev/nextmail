use std::time::{Duration, Instant};

use sqlx::{QueryBuilder, Sqlite, SqlitePool, Transaction};
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

use crate::core::{
    CommandError, CommandResult, MessageUpsertOutcome, RemoteAttachment, RemoteContactAddress,
    RemoteMessage, MISSING_MESSAGE_PREVIEW,
};

use super::{
    begin_write, encode_json, map_storage_err, now, upsert_remote_message_contacts, ContentStore,
};

const ATTACHMENT_INSERT_BATCH_SIZE: usize = 100;
const WRITE_QUEUE_CAPACITY: usize = 256;
const MAX_GROUP_MESSAGES: usize = 32;
const GROUP_COMMIT_WINDOW: Duration = Duration::from_millis(8);

pub(crate) struct PreparedMessageUpsert {
    pub(crate) uid: u32,
    pub(crate) uid_validity: u32,
    pub(crate) subject: String,
    pub(crate) from_json: String,
    pub(crate) to_json: String,
    pub(crate) cc_json: String,
    pub(crate) references_json: String,
    pub(crate) received_at: i64,
    pub(crate) preview: String,
    pub(crate) size: u64,
    pub(crate) message_id: Option<String>,
    pub(crate) in_reply_to: Option<String>,
    pub(crate) raw_hash: Option<String>,
    pub(crate) body_available: bool,
    pub(crate) plain_text: Option<String>,
    pub(crate) safe_html: Option<String>,
    pub(crate) remote_images_blocked: bool,
    pub(crate) high_priority: bool,
    pub(crate) unread: bool,
    pub(crate) flagged: bool,
    pub(crate) modseq: Option<u64>,
    pub(crate) attachments: Vec<RemoteAttachment>,
    pub(crate) contact_addresses: Vec<RemoteContactAddress>,
}

pub(crate) async fn prepare_message_upsert(
    content: &ContentStore,
    message: &RemoteMessage,
) -> CommandResult<PreparedMessageUpsert> {
    let from_json = encode_json(&message.from)?;
    let to_json = encode_json(&message.to)?;
    let cc_json = encode_json(&message.cc)?;
    let references_json = encode_json(&message.references)?;
    let raw_hash = match message.raw.as_deref() {
        Some(raw) => Some(content.write_raw(raw).await?),
        None => None,
    };
    let body_available = message.plain_text.is_some() || message.safe_html.is_some();
    Ok(PreparedMessageUpsert {
        uid: message.uid,
        uid_validity: message.uid_validity,
        subject: message.subject.clone(),
        from_json,
        to_json,
        cc_json,
        references_json,
        received_at: message.received_at,
        preview: message.preview.clone(),
        size: message.size,
        message_id: message.message_id.clone(),
        in_reply_to: message.in_reply_to.clone(),
        raw_hash,
        body_available,
        plain_text: message.plain_text.clone(),
        safe_html: message.safe_html.clone(),
        remote_images_blocked: message.remote_images_blocked,
        high_priority: message.high_priority,
        unread: message.unread,
        flagged: message.flagged,
        modseq: message.modseq,
        attachments: message.attachments.clone(),
        contact_addresses: message.contact_addresses.clone(),
    })
}

struct UpsertBatchRequest {
    account_slot_id: String,
    mailbox_id: String,
    prepared: Vec<PreparedMessageUpsert>,
    reply: oneshot::Sender<CommandResult<Vec<MessageUpsertOutcome>>>,
}

/// Single-writer actor that coalesces concurrent sync upserts from multiple
/// folders and accounts into short `BEGIN IMMEDIATE` group-commit transactions.
/// Each request runs inside its own SQLite `SAVEPOINT` so one caller's failure
/// never rolls back another caller's committed messages.
#[derive(Clone)]
pub(crate) struct SyncWriteActor {
    sender: mpsc::Sender<UpsertBatchRequest>,
}

impl SyncWriteActor {
    pub(crate) fn spawn(pool: SqlitePool) -> Self {
        let (sender, receiver) = mpsc::channel(WRITE_QUEUE_CAPACITY);
        tokio::spawn(run_write_actor(pool, receiver));
        Self { sender }
    }

    pub(crate) async fn upsert_messages(
        &self,
        account_slot_id: &str,
        mailbox_id: &str,
        prepared: Vec<PreparedMessageUpsert>,
    ) -> CommandResult<Vec<MessageUpsertOutcome>> {
        if prepared.is_empty() {
            return Ok(Vec::new());
        }
        let (reply_tx, reply_rx) = oneshot::channel();
        self.sender
            .send(UpsertBatchRequest {
                account_slot_id: account_slot_id.to_owned(),
                mailbox_id: mailbox_id.to_owned(),
                prepared,
                reply: reply_tx,
            })
            .await
            .map_err(|_| CommandError::retryable("storage.message_write_failed"))?;
        reply_rx
            .await
            .map_err(|_| CommandError::retryable("storage.message_write_failed"))?
    }
}

async fn run_write_actor(pool: SqlitePool, mut receiver: mpsc::Receiver<UpsertBatchRequest>) {
    while let Some(first) = receiver.recv().await {
        let mut group = Vec::with_capacity(8);
        let mut total_messages = first.prepared.len();
        group.push(first);

        let deadline = Instant::now() + GROUP_COMMIT_WINDOW;
        while total_messages < MAX_GROUP_MESSAGES {
            match receiver.try_recv() {
                Ok(request) => {
                    total_messages += request.prepared.len();
                    group.push(request);
                }
                Err(mpsc::error::TryRecvError::Empty) => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        break;
                    }
                    match tokio::time::timeout(remaining, receiver.recv()).await {
                        Ok(Some(request)) => {
                            total_messages += request.prepared.len();
                            group.push(request);
                        }
                        Ok(None) | Err(_) => break,
                    }
                }
                Err(mpsc::error::TryRecvError::Disconnected) => break,
            }
        }

        commit_group(&pool, group).await;
    }
}

async fn commit_group(pool: &SqlitePool, group: Vec<UpsertBatchRequest>) {
    let mut transaction = match begin_write(pool).await {
        Ok(tx) => tx,
        Err(error) => {
            let err = map_storage_err("storage.message_write_failed")(error);
            for request in group {
                let _ = request.reply.send(Err(err.clone()));
            }
            return;
        }
    };

    let mut pending_replies = Vec::with_capacity(group.len());
    let mut any_succeeded = false;

    for request in group {
        if let Err(error) = sqlx::query("SAVEPOINT sync_write_batch")
            .execute(&mut *transaction)
            .await
        {
            let _ = request
                .reply
                .send(Err(map_storage_err("storage.message_write_failed")(error)));
            continue;
        }

        let mut outcomes = Vec::with_capacity(request.prepared.len());
        let mut request_error = None;
        for item in &request.prepared {
            match upsert_prepared_in_tx(
                &mut transaction,
                &request.account_slot_id,
                &request.mailbox_id,
                item,
            )
            .await
            {
                Ok(outcome) => outcomes.push(outcome),
                Err(error) => {
                    request_error = Some(error);
                    break;
                }
            }
        }

        if let Some(error) = request_error {
            let _ = sqlx::query("ROLLBACK TO SAVEPOINT sync_write_batch")
                .execute(&mut *transaction)
                .await;
            let _ = sqlx::query("RELEASE SAVEPOINT sync_write_batch")
                .execute(&mut *transaction)
                .await;
            let _ = request.reply.send(Err(error));
        } else if let Err(error) = sqlx::query("RELEASE SAVEPOINT sync_write_batch")
            .execute(&mut *transaction)
            .await
        {
            let _ = request
                .reply
                .send(Err(map_storage_err("storage.message_write_failed")(error)));
        } else {
            any_succeeded = true;
            pending_replies.push((request.reply, outcomes));
        }
    }

    if !any_succeeded {
        let _ = transaction.rollback().await;
        return;
    }

    match transaction.commit().await {
        Ok(()) => {
            for (reply, outcomes) in pending_replies {
                let _ = reply.send(Ok(outcomes));
            }
        }
        Err(error) => {
            let err = map_storage_err("storage.message_write_failed")(error);
            for (reply, _) in pending_replies {
                let _ = reply.send(Err(err.clone()));
            }
        }
    }
}

pub(crate) async fn upsert_prepared_in_tx(
    transaction: &mut Transaction<'_, Sqlite>,
    account_slot_id: &str,
    mailbox_id: &str,
    item: &PreparedMessageUpsert,
) -> CommandResult<MessageUpsertOutcome> {
    let existing_location = sqlx::query_scalar::<_, String>(
        "SELECT message_id FROM message_locations WHERE mailbox_id = ? AND uid_validity = ? AND uid = ?",
    )
    .bind(mailbox_id)
    .bind(i64::from(item.uid_validity))
    .bind(i64::from(item.uid))
    .fetch_optional(&mut **transaction)
    .await
    .map_err(map_storage_err("storage.message_write_failed"))?;

    let is_new_location = existing_location.is_none();
    let message_id = if let Some(id) = existing_location {
        id
    } else if let Some(remote_id) = item.message_id.as_deref() {
        sqlx::query_scalar::<_, String>(
            "SELECT id FROM messages WHERE account_slot_id = ? AND message_id = ? \
             AND rfc822_size = ? AND received_at = ? LIMIT 1",
        )
        .bind(account_slot_id)
        .bind(remote_id)
        .bind(item.size as i64)
        .bind(item.received_at)
        .fetch_optional(&mut **transaction)
        .await
        .map_err(map_storage_err("storage.message_write_failed"))?
        .unwrap_or_else(|| Uuid::new_v4().to_string())
    } else {
        Uuid::new_v4().to_string()
    };

    sqlx::query(
        "INSERT INTO messages(id, account_slot_id, subject, from_json, to_json, cc_json, \
                received_at, preview, rfc822_size, message_id, references_json, in_reply_to, \
                has_attachments, raw_content_hash, body_availability, remote_images_blocked, high_priority, revision) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1) \
         ON CONFLICT(id) DO UPDATE SET subject = excluded.subject, from_json = excluded.from_json, \
         to_json = excluded.to_json, cc_json = excluded.cc_json, received_at = excluded.received_at, \
         preview = CASE WHEN excluded.preview = '' THEN messages.preview \
                   WHEN excluded.preview = ? AND messages.preview != '' THEN messages.preview \
                   ELSE excluded.preview END, \
         rfc822_size = excluded.rfc822_size, message_id = COALESCE(excluded.message_id, messages.message_id), \
         references_json = excluded.references_json, in_reply_to = excluded.in_reply_to, \
         has_attachments = MAX(messages.has_attachments, excluded.has_attachments), \
         raw_content_hash = COALESCE(excluded.raw_content_hash, messages.raw_content_hash), \
         body_availability = CASE WHEN excluded.body_availability = 'available' THEN 'available' ELSE messages.body_availability END, \
         remote_images_blocked = excluded.remote_images_blocked, high_priority = excluded.high_priority, \
         revision = messages.revision + 1",
    )
    .bind(&message_id)
    .bind(account_slot_id)
    .bind(&item.subject)
    .bind(&item.from_json)
    .bind(&item.to_json)
    .bind(&item.cc_json)
    .bind(item.received_at)
    .bind(&item.preview)
    .bind(item.size as i64)
    .bind(&item.message_id)
    .bind(&item.references_json)
    .bind(&item.in_reply_to)
    .bind(i64::from(!item.attachments.is_empty()))
    .bind(&item.raw_hash)
    .bind(if item.body_available { "available" } else { "missing" })
    .bind(i64::from(item.remote_images_blocked))
    .bind(i64::from(item.high_priority))
    .bind(MISSING_MESSAGE_PREVIEW)
    .execute(&mut **transaction)
    .await
    .map_err(map_storage_err("storage.message_write_failed"))?;

    sqlx::query(
        "INSERT INTO message_locations(id, message_id, mailbox_id, uid, uid_validity, flags_json, \
                unread, flagged, internal_date, modseq) VALUES (?, ?, ?, ?, ?, '[]', ?, ?, ?, ?) \
         ON CONFLICT(mailbox_id, uid_validity, uid) DO UPDATE SET \
         unread = CASE WHEN EXISTS (SELECT 1 FROM pending_operations o WHERE \
           o.message_id = message_locations.message_id AND o.source_mailbox_id = message_locations.mailbox_id \
           AND o.kind IN ('set_read','set_flagged') AND o.status IN ('queued','running','retry_wait')) \
           THEN message_locations.unread ELSE excluded.unread END, \
         flagged = CASE WHEN EXISTS (SELECT 1 FROM pending_operations o WHERE \
           o.message_id = message_locations.message_id AND o.source_mailbox_id = message_locations.mailbox_id \
           AND o.kind IN ('set_read','set_flagged') AND o.status IN ('queued','running','retry_wait')) \
           THEN message_locations.flagged ELSE excluded.flagged END, \
         internal_date = excluded.internal_date, modseq = COALESCE(excluded.modseq, message_locations.modseq)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&message_id)
    .bind(mailbox_id)
    .bind(i64::from(item.uid))
    .bind(i64::from(item.uid_validity))
    .bind(i64::from(item.unread))
    .bind(i64::from(item.flagged))
    .bind(item.received_at)
    .bind(item.modseq.map(|value| value as i64))
    .execute(&mut **transaction)
    .await
    .map_err(map_storage_err("storage.message_location_write_failed"))?;

    if item.body_available {
        sqlx::query(
            "INSERT INTO message_bodies(message_id, plain_text, safe_html, updated_at) VALUES (?, ?, ?, ?) \
             ON CONFLICT(message_id) DO UPDATE SET plain_text = excluded.plain_text, \
             safe_html = excluded.safe_html, updated_at = excluded.updated_at",
        )
        .bind(&message_id)
        .bind(&item.plain_text)
        .bind(&item.safe_html)
        .bind(now())
        .execute(&mut **transaction)
        .await
        .map_err(map_storage_err("storage.message_body_write_failed"))?;
    }

    for attachments in item.attachments.chunks(ATTACHMENT_INSERT_BATCH_SIZE) {
        let mut query = QueryBuilder::<Sqlite>::new(
            "INSERT INTO attachments(id, message_id, part_index, imap_section, file_name, content_type, size, content_id) ",
        );
        query.push_values(attachments, |mut row, attachment| {
            row.push_bind(Uuid::new_v4().to_string())
                .push_bind(&message_id)
                .push_bind(i64::from(attachment.part_index))
                .push_bind(&attachment.imap_section)
                .push_bind(&attachment.file_name)
                .push_bind(&attachment.content_type)
                .push_bind(attachment.size as i64)
                .push_bind(&attachment.content_id);
        });
        query.push(
            " ON CONFLICT(message_id, part_index) DO UPDATE SET \
             imap_section = COALESCE(excluded.imap_section, attachments.imap_section), \
             file_name = excluded.file_name, content_type = excluded.content_type, \
             size = CASE WHEN attachments.availability = 'available' THEN attachments.size ELSE excluded.size END, \
             content_id = excluded.content_id",
        );
        query
            .build()
            .execute(&mut **transaction)
            .await
            .map_err(map_storage_err("storage.attachment_write_failed"))?;
    }

    let contacts_changed = upsert_remote_message_contacts(
        transaction,
        account_slot_id,
        &message_id,
        &item.contact_addresses,
    )
    .await?;

    Ok(MessageUpsertOutcome {
        message_id,
        is_new_location,
        contacts_changed,
    })
}

#[cfg(test)]
mod tests {
    use crate::{
        core::{MailSyncSink, MailboxRole, RemoteMailbox, RemoteMessage, RemoteMessageState},
        storage::{create_account_slot, initialize_content_database, MailRepository},
    };

    fn sample_message(uid: u32, unread: bool) -> RemoteMessage {
        RemoteMessage {
            uid,
            uid_validity: 7,
            subject: format!("Subject {uid}"),
            from: Vec::new(),
            to: Vec::new(),
            cc: Vec::new(),
            contact_addresses: Vec::new(),
            received_at: 1_000 + i64::from(uid),
            preview: format!("Preview {uid}"),
            unread,
            flagged: false,
            high_priority: false,
            size: 128,
            message_id: Some(format!("<msg-{uid}@example.test>")),
            references: Vec::new(),
            in_reply_to: None,
            plain_text: None,
            safe_html: None,
            raw: None,
            attachments: Vec::new(),
            remote_images_blocked: false,
            modseq: Some(10),
        }
    }

    #[tokio::test]
    async fn single_writer_actor_coalesces_concurrent_accounts_and_isolates_failures() {
        let dir = tempfile::tempdir().unwrap();
        initialize_content_database(dir.path()).await.unwrap();
        create_account_slot(dir.path(), "slot-a", 1).await.unwrap();
        create_account_slot(dir.path(), "slot-b", 2).await.unwrap();
        let repo = MailRepository::open(dir.path()).await.unwrap();
        let sink = repo.sync_sink();

        let mb_a = sink
            .upsert_mailbox(
                "slot-a",
                &RemoteMailbox {
                    name: "INBOX".into(),
                    display_name: "INBOX".into(),
                    delimiter: None,
                    role: MailboxRole::Inbox,
                    selectable: true,
                    uid_validity: 7,
                    uid_next: 10,
                    total_count: 2,
                    unread_count: 2,
                    highest_modseq: Some(10),
                },
            )
            .await
            .unwrap();
        let mb_b = sink
            .upsert_mailbox(
                "slot-b",
                &RemoteMailbox {
                    name: "INBOX".into(),
                    display_name: "INBOX".into(),
                    delimiter: None,
                    role: MailboxRole::Inbox,
                    selectable: true,
                    uid_validity: 7,
                    uid_next: 10,
                    total_count: 2,
                    unread_count: 2,
                    highest_modseq: Some(10),
                },
            )
            .await
            .unwrap();

        let batch_a = vec![sample_message(1, true), sample_message(2, true)];
        let batch_b = vec![sample_message(3, true), sample_message(4, false)];
        let bad_batch = vec![sample_message(99, true)];

        // Fire two valid accounts and one invalid-mailbox write concurrently so
        // they land in the same group-commit window. The invalid write must fail
        // inside its SAVEPOINT without rolling back the two valid accounts.
        let (res_a, res_bad, res_b) = tokio::join!(
            sink.upsert_messages("slot-a", &mb_a.id, &batch_a),
            sink.upsert_messages("slot-a", "nonexistent-mailbox", &bad_batch),
            sink.upsert_messages("slot-b", &mb_b.id, &batch_b),
        );

        assert_eq!(res_a.unwrap().len(), 2);
        assert!(res_bad.is_err());
        assert_eq!(res_b.unwrap().len(), 2);

        assert_eq!(sink.stored_uids(&mb_a.id, 7).await.unwrap().len(), 2);
        assert_eq!(sink.stored_uids(&mb_b.id, 7).await.unwrap().len(), 2);

        // Verify persisted session ceiling, sync state listing, and flag deltas.
        assert_eq!(sink.get_imap_session_ceiling("slot-a").await.unwrap(), None);
        sink.save_imap_session_ceiling("slot-a", 5).await.unwrap();
        assert_eq!(
            sink.get_imap_session_ceiling("slot-a").await.unwrap(),
            Some(5)
        );
        sink.save_imap_session_ceiling("slot-a", 4).await.unwrap();
        assert_eq!(
            sink.get_imap_session_ceiling("slot-a").await.unwrap(),
            Some(4)
        );

        let states = sink.list_mailbox_sync_states("slot-a").await.unwrap();
        assert_eq!(states.len(), 1);
        assert_eq!(states[0].remote_name, "INBOX");

        // No-op flag delta reports changed = false; real flag flip reports true.
        assert!(!sink
            .apply_flag_deltas(
                &mb_a.id,
                7,
                Some(10),
                &[RemoteMessageState {
                    uid: 1,
                    unread: true,
                    flagged: false,
                    modseq: Some(10),
                }],
            )
            .await
            .unwrap());
        assert!(sink
            .apply_flag_deltas(
                &mb_a.id,
                7,
                Some(11),
                &[RemoteMessageState {
                    uid: 1,
                    unread: false,
                    flagged: true,
                    modseq: Some(11),
                }],
            )
            .await
            .unwrap());
    }
}
