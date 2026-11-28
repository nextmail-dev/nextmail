use async_trait::async_trait;
use sqlx::{QueryBuilder, Row, Sqlite};
use uuid::Uuid;

use crate::core::{
    CommandError, CommandResult, MailSyncSink, MailboxRole, MessageUpsertOutcome, RemoteMailbox,
    RemoteMessage, RemoteMessageBody, RemoteMessageState, StoredMailbox, StoredMailboxSyncState,
    StoredMessageLocation,
};

use super::{
    map_storage_err, now, role_to_db, storage_read_error, write_actor::prepare_message_upsert,
    SyncSinkRepository,
};

const RECONCILE_UID_INSERT_BATCH_SIZE: usize = 500;

fn is_default_favorite_role(role: &MailboxRole) -> bool {
    matches!(role, MailboxRole::Inbox)
}

#[async_trait]
impl MailSyncSink for SyncSinkRepository {
    async fn ensure_mailbox(
        &self,
        account_slot_id: &str,
        mailbox: &RemoteMailbox,
    ) -> CommandResult<Option<StoredMailbox>> {
        let id = Uuid::new_v4().to_string();
        let is_favorite = is_default_favorite_role(&mailbox.role);
        let inserted = sqlx::query(
            "INSERT INTO mailboxes(id, account_slot_id, remote_name, display_name, delimiter, role, selectable, \
                    uid_validity, uid_next, highest_modseq, total_count, unread_count, is_favorite, revision) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1) \
             ON CONFLICT(account_slot_id, remote_name) DO NOTHING",
        )
        .bind(&id)
        .bind(account_slot_id)
        .bind(&mailbox.name)
        .bind(&mailbox.display_name)
        .bind(&mailbox.delimiter)
        .bind(role_to_db(&mailbox.role))
        .bind(i64::from(mailbox.selectable))
        .bind(i64::from(mailbox.uid_validity))
        .bind(i64::from(mailbox.uid_next))
        .bind(mailbox.highest_modseq.map(|value| value as i64))
        .bind(i64::from(mailbox.total_count))
        .bind(i64::from(mailbox.unread_count))
        .bind(i64::from(is_favorite))
        .execute(&self.pool)
        .await
        .map_err(map_storage_err("storage.mailbox_write_failed"))?;
        if inserted.rows_affected() == 0 {
            return Ok(None);
        }
        Ok(Some(StoredMailbox {
            id,
            last_uid: 0,
            highest_modseq: None,
            notification_baseline_required: true,
        }))
    }

    async fn upsert_mailbox(
        &self,
        account_slot_id: &str,
        mailbox: &RemoteMailbox,
    ) -> CommandResult<StoredMailbox> {
        let existing = sqlx::query(
            "SELECT id, uid_validity, last_uid FROM mailboxes WHERE account_slot_id = ? AND remote_name = ?",
        )
        .bind(account_slot_id)
        .bind(&mailbox.name)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_storage_err("storage.mailbox_write_failed"))?;
        let (id, last_uid, reset_locations, notification_baseline_required) = if let Some(row) =
            existing
        {
            let previous_validity: i64 = row.try_get("uid_validity").map_err(storage_read_error)?;
            let previous_uid: i64 = row.try_get("last_uid").map_err(storage_read_error)?;
            let validity_changed =
                previous_validity != 0 && previous_validity as u32 != mailbox.uid_validity;
            (
                row.try_get("id").map_err(storage_read_error)?,
                if !validity_changed {
                    previous_uid as u32
                } else {
                    0
                },
                validity_changed,
                previous_validity == 0 || validity_changed,
            )
        } else {
            (Uuid::new_v4().to_string(), 0, false, true)
        };

        let is_favorite = is_default_favorite_role(&mailbox.role);

        if reset_locations {
            sqlx::query("DELETE FROM message_locations WHERE mailbox_id = ?")
                .bind(&id)
                .execute(&self.pool)
                .await
                .map_err(map_storage_err("storage.mailbox_reset_failed"))?;
        }
        sqlx::query(
            "INSERT INTO mailboxes(id, account_slot_id, remote_name, display_name, delimiter, role, selectable, \
                    uid_validity, uid_next, highest_modseq, total_count, unread_count, is_favorite, revision) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 1) \
             ON CONFLICT(account_slot_id, remote_name) DO UPDATE SET \
             display_name = excluded.display_name, delimiter = excluded.delimiter, \
             role = excluded.role, selectable = excluded.selectable, \
             uid_validity = excluded.uid_validity, uid_next = excluded.uid_next, \
             highest_modseq = COALESCE(excluded.highest_modseq, mailboxes.highest_modseq), \
             total_count = excluded.total_count, unread_count = excluded.unread_count, revision = revision + 1",
        )
        .bind(&id)
        .bind(account_slot_id)
        .bind(&mailbox.name)
        .bind(&mailbox.display_name)
        .bind(&mailbox.delimiter)
        .bind(role_to_db(&mailbox.role))
        .bind(i64::from(mailbox.selectable))
        .bind(i64::from(mailbox.uid_validity))
        .bind(i64::from(mailbox.uid_next))
        .bind(mailbox.highest_modseq.map(|value| value as i64))
        .bind(i64::from(mailbox.total_count))
        .bind(i64::from(mailbox.unread_count))
        .bind(i64::from(is_favorite))
        .execute(&self.pool)
        .await
        .map_err(map_storage_err("storage.mailbox_write_failed"))?;
        Ok(StoredMailbox {
            id,
            last_uid,
            highest_modseq: mailbox.highest_modseq,
            notification_baseline_required,
        })
    }

    async fn upsert_message(
        &self,
        account_slot_id: &str,
        mailbox_id: &str,
        message: &RemoteMessage,
    ) -> CommandResult<MessageUpsertOutcome> {
        let prepared = prepare_message_upsert(&self.content, message).await?;
        let mut outcomes = self
            .write_actor
            .upsert_messages(account_slot_id, mailbox_id, vec![prepared])
            .await?;
        outcomes
            .pop()
            .ok_or_else(|| CommandError::retryable("storage.message_write_failed"))
    }

    async fn upsert_messages(
        &self,
        account_slot_id: &str,
        mailbox_id: &str,
        messages: &[RemoteMessage],
    ) -> CommandResult<Vec<MessageUpsertOutcome>> {
        if messages.is_empty() {
            return Ok(Vec::new());
        }
        let mut prepared = Vec::with_capacity(messages.len());
        for message in messages {
            prepared.push(prepare_message_upsert(&self.content, message).await?);
        }
        self.write_actor
            .upsert_messages(account_slot_id, mailbox_id, prepared)
            .await
    }

    async fn list_mailbox_sync_states(
        &self,
        account_slot_id: &str,
    ) -> CommandResult<Vec<StoredMailboxSyncState>> {
        let rows = sqlx::query(
            "SELECT id, remote_name, uid_validity, uid_next, total_count, unread_count, \
                    last_uid, highest_modseq, last_synced_at \
             FROM mailboxes WHERE account_slot_id = ?",
        )
        .bind(account_slot_id)
        .fetch_all(&self.pool)
        .await
        .map_err(map_storage_err("storage.read_failed"))?;
        rows.into_iter()
            .map(|row| {
                Ok(StoredMailboxSyncState {
                    id: row.try_get("id").map_err(storage_read_error)?,
                    remote_name: row.try_get("remote_name").map_err(storage_read_error)?,
                    uid_validity: row
                        .try_get::<i64, _>("uid_validity")
                        .map_err(storage_read_error)? as u32,
                    uid_next: row
                        .try_get::<i64, _>("uid_next")
                        .map_err(storage_read_error)? as u32,
                    total_count: row
                        .try_get::<i64, _>("total_count")
                        .map_err(storage_read_error)? as u32,
                    unread_count: row
                        .try_get::<i64, _>("unread_count")
                        .map_err(storage_read_error)? as u32,
                    last_uid: row
                        .try_get::<i64, _>("last_uid")
                        .map_err(storage_read_error)? as u32,
                    highest_modseq: row
                        .try_get::<Option<i64>, _>("highest_modseq")
                        .map_err(storage_read_error)?
                        .map(|value| value as u64),
                    last_synced_at: row
                        .try_get::<Option<i64>, _>("last_synced_at")
                        .map_err(storage_read_error)?,
                })
            })
            .collect()
    }

    async fn complete_notification_baseline(&self, account_slot_id: &str) -> CommandResult<()> {
        let result =
            sqlx::query("UPDATE account_slots SET notification_baseline_at = ? WHERE id = ?")
                .bind(now())
                .bind(account_slot_id)
                .execute(&self.pool)
                .await
                .map_err(map_storage_err(
                    "storage.notification_baseline_write_failed",
                ))?;
        if result.rows_affected() != 1 {
            return Err(CommandError::new("account.not_found"));
        }
        Ok(())
    }

    async fn complete_mailbox(&self, mailbox_id: &str, last_uid: u32) -> CommandResult<()> {
        sqlx::query(
            "UPDATE mailboxes SET last_uid = ?, last_synced_at = ?, revision = revision + 1 WHERE id = ?",
        )
        .bind(i64::from(last_uid))
        .bind(now())
        .bind(mailbox_id)
        .execute(&self.pool)
        .await
        .map_err(map_storage_err("storage.mailbox_write_failed"))?;
        Ok(())
    }

    async fn stored_uids(&self, mailbox_id: &str, uid_validity: u32) -> CommandResult<Vec<u32>> {
        let uids = sqlx::query_scalar::<_, i64>(
            "SELECT uid FROM message_locations WHERE mailbox_id = ? AND uid_validity = ?",
        )
        .bind(mailbox_id)
        .bind(i64::from(uid_validity))
        .fetch_all(&self.pool)
        .await
        .map_err(map_storage_err("storage.stored_uids_read_failed"))?;
        Ok(uids.into_iter().map(|uid| uid as u32).collect())
    }

    async fn pending_body_locations(
        &self,
        mailbox_id: &str,
        received_after: Option<i64>,
    ) -> CommandResult<Vec<StoredMessageLocation>> {
        let rows = sqlx::query(
            "SELECT l.message_id, l.uid, l.uid_validity FROM message_locations l \
             JOIN messages m ON m.id = l.message_id \
             WHERE l.mailbox_id = ? AND m.body_availability != 'available' \
               AND (? IS NULL OR l.internal_date >= ?) ORDER BY l.uid",
        )
        .bind(mailbox_id)
        .bind(received_after)
        .bind(received_after)
        .fetch_all(&self.pool)
        .await
        .map_err(map_storage_err("storage.pending_bodies_read_failed"))?;
        rows.into_iter()
            .map(|row| {
                Ok(StoredMessageLocation {
                    message_id: row.try_get("message_id").map_err(storage_read_error)?,
                    uid: row.try_get::<i64, _>("uid").map_err(storage_read_error)? as u32,
                    uid_validity: row
                        .try_get::<i64, _>("uid_validity")
                        .map_err(storage_read_error)? as u32,
                })
            })
            .collect()
    }

    async fn replace_message_body(
        &self,
        account_slot_id: &str,
        message_id: &str,
        body: &RemoteMessageBody,
    ) -> CommandResult<()> {
        SyncSinkRepository::replace_message_body(self, account_slot_id, message_id, body).await
    }

    async fn reconcile_mailbox(
        &self,
        mailbox_id: &str,
        uid_validity: u32,
        highest_modseq: Option<u64>,
        states: &[RemoteMessageState],
    ) -> CommandResult<bool> {
        let mut transaction = super::begin_write(&self.pool)
            .await
            .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
        let mut changed_rows = 0u64;
        for state in states {
            let unread = i64::from(state.unread);
            let flagged = i64::from(state.flagged);
            let modseq = state.modseq.map(|value| value as i64);
            let updated = sqlx::query(
                "UPDATE message_locations SET unread = ?, flagged = ?, modseq = ? \
                 WHERE mailbox_id = ? AND uid_validity = ? AND uid = ? AND local_hidden = 0 \
                 AND (unread != ? OR flagged != ? OR modseq IS NOT ?) \
                 AND NOT EXISTS (SELECT 1 FROM pending_operations o WHERE \
                   o.message_id = message_locations.message_id AND o.source_mailbox_id = message_locations.mailbox_id \
                   AND o.kind IN ('set_read','set_flagged') AND o.status IN ('queued','running','retry_wait'))",
            )
            .bind(unread)
            .bind(flagged)
            .bind(modseq)
            .bind(mailbox_id)
            .bind(i64::from(uid_validity))
            .bind(i64::from(state.uid))
            .bind(unread)
            .bind(flagged)
            .bind(modseq)
            .execute(&mut *transaction)
            .await
            .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
            changed_rows += updated.rows_affected();
        }
        sqlx::query(
            "CREATE TEMP TABLE IF NOT EXISTS nextmail_reconcile_remote_uids(\
             uid INTEGER PRIMARY KEY) WITHOUT ROWID",
        )
        .execute(&mut *transaction)
        .await
        .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
        sqlx::query("DELETE FROM nextmail_reconcile_remote_uids")
            .execute(&mut *transaction)
            .await
            .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
        for state_batch in states.chunks(RECONCILE_UID_INSERT_BATCH_SIZE) {
            let mut query = QueryBuilder::<Sqlite>::new(
                "INSERT OR IGNORE INTO nextmail_reconcile_remote_uids(uid) ",
            );
            query.push_values(state_batch, |mut row, state| {
                row.push_bind(i64::from(state.uid));
            });
            query
                .build()
                .execute(&mut *transaction)
                .await
                .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
        }
        let deleted = sqlx::query(
            "DELETE FROM message_locations WHERE mailbox_id = ? AND uid_validity = ? \
             AND NOT EXISTS (SELECT 1 FROM nextmail_reconcile_remote_uids remote WHERE remote.uid = message_locations.uid) \
             AND NOT EXISTS (SELECT 1 FROM pending_operations operation WHERE \
               operation.message_id = message_locations.message_id \
               AND operation.source_mailbox_id = message_locations.mailbox_id \
               AND operation.status IN ('queued','running','retry_wait'))",
        )
        .bind(mailbox_id)
        .bind(i64::from(uid_validity))
        .execute(&mut *transaction)
        .await
        .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
        changed_rows += deleted.rows_affected();
        sqlx::query(
            "UPDATE mailboxes SET highest_modseq = COALESCE(?, highest_modseq), \
             total_count = (SELECT COUNT(*) FROM message_locations \
             WHERE mailbox_id = ? AND local_hidden = 0), unread_count = (SELECT COUNT(*) FROM message_locations \
             WHERE mailbox_id = ? AND local_hidden = 0 AND unread = 1), last_synced_at = ?, revision = revision + 1 \
             WHERE id = ?",
        )
        .bind(highest_modseq.map(|value| value as i64))
        .bind(mailbox_id)
        .bind(mailbox_id)
        .bind(now())
        .bind(mailbox_id)
        .execute(&mut *transaction)
        .await
        .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
        transaction
            .commit()
            .await
            .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
        Ok(changed_rows > 0)
    }

    async fn apply_flag_deltas(
        &self,
        mailbox_id: &str,
        uid_validity: u32,
        highest_modseq: Option<u64>,
        changed: &[RemoteMessageState],
    ) -> CommandResult<bool> {
        let mut transaction = super::begin_write(&self.pool)
            .await
            .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
        let mut changed_rows = 0u64;
        for state in changed {
            let unread = i64::from(state.unread);
            let flagged = i64::from(state.flagged);
            let modseq = state.modseq.map(|value| value as i64);
            let updated = sqlx::query(
                "UPDATE message_locations SET unread = ?, flagged = ?, modseq = ? \
                 WHERE mailbox_id = ? AND uid_validity = ? AND uid = ? AND local_hidden = 0 \
                 AND (unread != ? OR flagged != ? OR modseq IS NOT ?) \
                 AND NOT EXISTS (SELECT 1 FROM pending_operations o WHERE \
                   o.message_id = message_locations.message_id AND o.source_mailbox_id = message_locations.mailbox_id \
                   AND o.kind IN ('set_read','set_flagged') AND o.status IN ('queued','running','retry_wait'))",
            )
            .bind(unread)
            .bind(flagged)
            .bind(modseq)
            .bind(mailbox_id)
            .bind(i64::from(uid_validity))
            .bind(i64::from(state.uid))
            .bind(unread)
            .bind(flagged)
            .bind(modseq)
            .execute(&mut *transaction)
            .await
            .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
            changed_rows += updated.rows_affected();
        }
        sqlx::query(
            "UPDATE mailboxes SET highest_modseq = COALESCE(?, highest_modseq), \
             total_count = (SELECT COUNT(*) FROM message_locations \
             WHERE mailbox_id = ? AND local_hidden = 0), unread_count = (SELECT COUNT(*) FROM message_locations \
             WHERE mailbox_id = ? AND local_hidden = 0 AND unread = 1), last_synced_at = ?, revision = revision + 1 \
             WHERE id = ?",
        )
        .bind(highest_modseq.map(|value| value as i64))
        .bind(mailbox_id)
        .bind(mailbox_id)
        .bind(now())
        .bind(mailbox_id)
        .execute(&mut *transaction)
        .await
        .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
        transaction
            .commit()
            .await
            .map_err(map_storage_err("storage.mailbox_reconcile_failed"))?;
        Ok(changed_rows > 0)
    }

    async fn get_imap_session_ceiling(&self, account_slot_id: &str) -> CommandResult<Option<u8>> {
        let value = sqlx::query_scalar::<_, i64>(
            "SELECT ceiling FROM account_imap_session_ceilings WHERE account_slot_id = ?",
        )
        .bind(account_slot_id)
        .fetch_optional(&self.pool)
        .await
        .map_err(map_storage_err("storage.read_failed"))?;
        Ok(value.and_then(|v| u8::try_from(v).ok()))
    }

    async fn save_imap_session_ceiling(
        &self,
        account_slot_id: &str,
        ceiling: u8,
    ) -> CommandResult<()> {
        sqlx::query(
            "INSERT INTO account_imap_session_ceilings(account_slot_id, ceiling, updated_at) \
             VALUES (?, ?, ?) \
             ON CONFLICT(account_slot_id) DO UPDATE SET ceiling = excluded.ceiling, updated_at = excluded.updated_at",
        )
        .bind(account_slot_id)
        .bind(i64::from(ceiling))
        .bind(now())
        .execute(&self.pool)
        .await
        .map_err(map_storage_err("storage.mailbox_write_failed"))?;
        Ok(())
    }
}
