use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};

use crate::core::{
    MessageListItem, NewMailCandidate, SyncFocus, SyncInterval, SyncNotice, SyncObserver, SyncPhase,
};
use serde::Serialize;
use tauri::{AppHandle, Emitter};
use tokio::sync::Notify;

use super::MailRuntime;

const ARRIVAL_BATCH_MAX_ITEMS: usize = 32;
const ARRIVAL_BATCH_WINDOW: Duration = Duration::from_millis(32);

pub(super) struct RuntimeObserver<'a> {
    pub(super) runtime: &'a MailRuntime,
    pub(super) account_id: String,
    pub(super) generation: u64,
    pub(super) report_progress: bool,
    pub(super) candidates: Mutex<Vec<PendingNewMailCandidate>>,
    pub(super) contacts_changed: AtomicBool,
    pub(super) arrival_batcher: Arc<ArrivalBatcher>,
}

impl RuntimeObserver<'_> {
    pub(super) fn take_candidates(&self) -> Vec<PendingNewMailCandidate> {
        self.candidates
            .lock()
            .map(|mut candidates| std::mem::take(&mut *candidates))
            .unwrap_or_default()
    }

    pub(super) fn contacts_changed(&self) -> bool {
        self.contacts_changed.load(Ordering::Acquire)
    }

    pub(super) fn flush_arrivals(&self) {
        self.arrival_batcher.flush();
    }
}

#[derive(Default)]
struct ArrivalBuffer {
    items: Vec<MessageListItem>,
    dirty_mailboxes: HashMap<String, u32>,
    timer_armed: bool,
}

/// Per-account arrival aggregator that coalesces committed messages into small
/// ordered batches (~32ms or 32 items) and delivers them exclusively to the
/// `main` WebView window.
pub(super) struct ArrivalBatcher {
    app: AppHandle,
    account_id: String,
    buffer: Mutex<ArrivalBuffer>,
}

impl ArrivalBatcher {
    pub(super) fn new(app: AppHandle, account_id: String) -> Arc<Self> {
        Arc::new(Self {
            app,
            account_id,
            buffer: Mutex::new(ArrivalBuffer::default()),
        })
    }

    pub(super) fn push(
        self: &Arc<Self>,
        mailbox_id: String,
        focused_item: Option<MessageListItem>,
    ) {
        let should_flush_now;
        let should_arm_timer;
        {
            let mut buf = self
                .buffer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *buf.dirty_mailboxes.entry(mailbox_id).or_insert(0) += 1;
            if let Some(item) = focused_item {
                buf.items.push(item);
            }
            should_flush_now = buf.items.len() >= ARRIVAL_BATCH_MAX_ITEMS;
            should_arm_timer = !should_flush_now && !buf.timer_armed;
            if should_arm_timer {
                buf.timer_armed = true;
            }
        }
        if should_flush_now {
            self.flush();
        } else if should_arm_timer {
            let batcher = Arc::clone(self);
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(ARRIVAL_BATCH_WINDOW).await;
                batcher.flush();
            });
        }
    }

    pub(super) fn flush(&self) {
        let (items, dirty_mailboxes) = {
            let mut buf = self
                .buffer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            buf.timer_armed = false;
            if buf.items.is_empty() && buf.dirty_mailboxes.is_empty() {
                return;
            }
            let items = std::mem::take(&mut buf.items);
            let dirty = buf
                .dirty_mailboxes
                .drain()
                .map(|(mailbox_id, count)| DirtyMailboxCount { mailbox_id, count })
                .collect::<Vec<_>>();
            (items, dirty)
        };
        if let Err(error) = self.app.emit_to(
            "main",
            "messages-arrived",
            MessagesArrivedBatchEvent {
                account_id: self.account_id.clone(),
                items,
                dirty_mailboxes,
            },
        ) {
            tracing::warn!(
                account_id = %self.account_id,
                error_type = std::any::type_name_of_val(&error),
                "messages arrived batch event failed"
            );
        }
    }
}

#[derive(Clone, Debug)]
pub(super) struct PendingNewMailCandidate {
    pub(super) candidate: NewMailCandidate,
    pub(super) default_enabled: bool,
}

pub(super) fn eligible_new_mail_candidates(
    preferences: &crate::core::NotificationPreferences,
    account_id: &str,
    candidates: Vec<PendingNewMailCandidate>,
) -> Vec<NewMailCandidate> {
    if !preferences.enabled || !preferences.account_enabled(account_id) {
        return Vec::new();
    }
    let mut emitted = std::collections::HashSet::new();
    candidates
        .into_iter()
        .filter_map(|pending| {
            let candidate = pending.candidate;
            if emitted.insert((candidate.mailbox_id.clone(), candidate.message_id.clone()))
                && preferences.folder_enabled(
                    account_id,
                    &candidate.mailbox_id,
                    pending.default_enabled,
                )
            {
                Some(candidate)
            } else {
                None
            }
        })
        .collect()
}

pub(super) struct AccountSupervisor {
    pub(super) account_id: String,
    pub(super) generation: u64,
    pub(super) sync_wake: Notify,
    pub(super) operations_wake: Notify,
    pub(super) manual_sync_requested: AtomicBool,
    pub(super) pending_operations_requested: AtomicBool,
    pub(super) stopped: AtomicBool,
}

impl AccountSupervisor {
    pub(super) fn new(account_id: &str, generation: u64) -> Self {
        Self {
            account_id: account_id.to_owned(),
            generation,
            sync_wake: Notify::new(),
            operations_wake: Notify::new(),
            manual_sync_requested: AtomicBool::new(false),
            pending_operations_requested: AtomicBool::new(true),
            stopped: AtomicBool::new(false),
        }
    }
}

impl SyncObserver for RuntimeObserver<'_> {
    fn is_cancelled(&self) -> bool {
        !self
            .runtime
            .is_current_supervisor(&self.account_id, self.generation)
    }

    fn focus(&self) -> SyncFocus {
        self.runtime.focus_for(&self.account_id)
    }

    fn notify(&self, notice: SyncNotice) {
        if self.is_cancelled() {
            return;
        }
        match notice {
            SyncNotice::Folders {
                completed,
                total,
                mailbox_name,
                active_mailbox_names,
            } if self.report_progress => self.runtime.update_progress(
                &self.account_id,
                SyncPhase::Folders,
                completed,
                total,
                mailbox_name,
                active_mailbox_names,
                None,
            ),
            SyncNotice::Summaries {
                completed,
                total,
                mailbox_name,
                active_mailbox_names,
            } if self.report_progress => self.runtime.update_progress(
                &self.account_id,
                SyncPhase::Summaries,
                completed,
                total,
                Some(mailbox_name),
                active_mailbox_names,
                None,
            ),
            SyncNotice::Bodies {
                completed,
                total,
                mailbox_name,
                active_mailbox_names,
            } if self.report_progress => self.runtime.update_progress(
                &self.account_id,
                SyncPhase::Bodies,
                completed,
                total,
                Some(mailbox_name),
                active_mailbox_names,
                None,
            ),
            SyncNotice::Folders { .. }
            | SyncNotice::Summaries { .. }
            | SyncNotice::Bodies { .. } => {}
            SyncNotice::MailboxChanged {
                mailbox_id,
                revision,
            } => {
                if let Err(error) = self.runtime.app.emit_to(
                    "main",
                    "mailbox-metadata-changed",
                    MailboxChangedEvent {
                        account_id: self.account_id.clone(),
                        mailbox_id: mailbox_id.clone(),
                        revision,
                    },
                ) {
                    tracing::warn!(
                        account_id = %self.account_id,
                        %mailbox_id,
                        error_type = std::any::type_name_of_val(&error),
                        "mailbox metadata event failed"
                    );
                }
            }
            SyncNotice::MailboxReconciled {
                mailbox_id,
                revision,
                changed,
            } => {
                self.arrival_batcher.flush();
                if let Err(error) = self.runtime.app.emit_to(
                    "main",
                    "mailbox-reconciled",
                    MailboxReconciledEvent {
                        account_id: self.account_id.clone(),
                        mailbox_id: mailbox_id.clone(),
                        revision,
                        changed,
                    },
                ) {
                    tracing::warn!(
                        account_id = %self.account_id,
                        %mailbox_id,
                        error_type = std::any::type_name_of_val(&error),
                        "mailbox reconciled event failed"
                    );
                }
            }
            SyncNotice::MessageArrived { mailbox_id, item } => {
                let focused = self
                    .runtime
                    .is_focused_view(&self.account_id, &item)
                    .then_some(item);
                self.arrival_batcher.push(mailbox_id, focused);
            }
            SyncNotice::ContactsChanged => {
                self.contacts_changed.store(true, Ordering::Release);
            }
            SyncNotice::NewMessageCandidate {
                mailbox_id,
                message_id,
                sender_name,
                sender_email,
                subject,
                default_enabled,
            } => {
                if let Ok(mut candidates) = self.candidates.lock() {
                    candidates.push(PendingNewMailCandidate {
                        candidate: NewMailCandidate {
                            account_id: self.account_id.clone(),
                            mailbox_id,
                            message_id,
                            sender_name,
                            sender_email,
                            subject,
                        },
                        default_enabled,
                    });
                }
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SupervisorWake {
    Requested,
    Periodic,
}

pub(super) async fn wait_for_supervisor(
    supervisor: &AccountSupervisor,
    interval: &SyncInterval,
) -> SupervisorWake {
    match interval.minutes() {
        Some(minutes) => tokio::select! {
            _ = supervisor.sync_wake.notified() => SupervisorWake::Requested,
            _ = tokio::time::sleep(Duration::from_secs(minutes * 60)) => SupervisorWake::Periodic,
        },
        None => {
            supervisor.sync_wake.notified().await;
            SupervisorWake::Requested
        }
    }
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MailboxChangedEvent {
    pub(super) account_id: String,
    pub(super) mailbox_id: String,
    pub(super) revision: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MailboxReconciledEvent {
    pub(super) account_id: String,
    pub(super) mailbox_id: String,
    pub(super) revision: u64,
    pub(super) changed: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct DirtyMailboxCount {
    pub(super) mailbox_id: String,
    pub(super) count: u32,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MessagesArrivedBatchEvent {
    pub(super) account_id: String,
    pub(super) items: Vec<MessageListItem>,
    pub(super) dirty_mailboxes: Vec<DirtyMailboxCount>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ContactsChangedEvent {
    pub(super) account_id: String,
    pub(super) revision: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct SyncFailedEvent {
    pub(super) account_id: String,
    pub(super) code: String,
    pub(super) retryable: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MessageContentChangedEvent {
    pub(super) account_id: String,
    pub(super) message_id: String,
    pub(super) revision: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct MessageBodyProgressEvent {
    pub(super) account_id: String,
    pub(super) message_id: String,
    pub(super) stage: &'static str,
    pub(super) progress: u8,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct AttachmentDownloadStartedEvent {
    pub(super) account_id: String,
    pub(super) attachment_id: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct PendingOperationChangedEvent {
    pub(super) account_id: String,
    pub(super) operation_id: String,
    pub(super) status: String,
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use tokio::time::{timeout, Duration};

    use super::{wait_for_supervisor, AccountSupervisor, SupervisorWake, SyncInterval};

    #[tokio::test]
    async fn keeps_sync_and_pending_operation_wakes_independent() {
        let supervisor = AccountSupervisor::new("account", 1);
        assert!(supervisor
            .pending_operations_requested
            .swap(false, Ordering::AcqRel));

        supervisor.operations_wake.notify_one();
        timeout(
            Duration::from_millis(30),
            supervisor.operations_wake.notified(),
        )
        .await
        .expect("pending-operation wake");
        assert!(
            timeout(
                Duration::from_millis(30),
                wait_for_supervisor(&supervisor, &SyncInterval::Manual),
            )
            .await
            .is_err(),
            "an operation request must not wake the sync loop"
        );

        supervisor.sync_wake.notify_one();
        let wake = timeout(
            Duration::from_millis(30),
            wait_for_supervisor(&supervisor, &SyncInterval::Manual),
        )
        .await
        .expect("sync wake");
        assert!(wake == SupervisorWake::Requested);
    }
}
