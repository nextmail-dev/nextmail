use std::{
    collections::{HashMap, HashSet, VecDeque},
    future::Future,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Mutex as StdMutex,
    },
    time::{Duration, Instant},
};

use async_imap::{
    types::{Flag, NameAttribute},
    Session,
};
use futures_util::{stream::FuturesUnordered, StreamExt, TryStreamExt};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    sync::Notify,
};

use super::{
    connection::is_imap_throttle_error,
    encoding::{mailbox_leaf_display_name, mailbox_role},
    fetch_bodystructures, fetch_preview_samples, format_uid_set, is_message_unavailable_error,
    map_imap_err, message_list_item_from_remote,
    parse::{message_flag_state, parse_message_in_background, MessageParseInput},
    pending_body_locations, precreate_folder_tree, reconcile_flags, session, BodystructureMode,
    FetchedMessageSummary, FolderDescriptor, FETCH_BATCH_SIZE, SELECTIVE_FETCH_UNSUPPORTED,
};
use crate::core::{
    CommandError, CommandResult, ImapAccountConfig, MailSyncSink, MailboxRole, RemoteMailbox,
    RemoteMessageState, StoredMailbox, StoredMailboxSyncState, SyncFocus, SyncNotice, SyncObserver,
};

use super::session_budget::{SessionBudgetRegistry, SessionPermit};

const MAX_TASK_RETRIES: u8 = 3;
const THROTTLE_RETRY_BACKOFF: Duration = Duration::from_millis(350);
const MAX_ACTIVE_MAILBOX_NAMES: usize = 3;

pub(super) struct SchedulerOutcome<T>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug,
{
    pub(super) reusable_sessions: Vec<(SessionPermit, Session<T>)>,
    pub(super) bodystructure_disabled: bool,
}

#[derive(Clone, Debug)]
struct FolderWorkState {
    descriptor: FolderDescriptor,
    stored_id: Option<String>,
    stored_state: Option<StoredMailboxSyncState>,
    mailbox: Option<StoredMailbox>,
    uid_validity: u32,
    highest_modseq: Option<u64>,
    previous_modseq: Option<u64>,
    can_use_changedsince: bool,
    remote_uids: HashSet<u32>,
    highest_uid: u32,
    remaining_header_batches: usize,
    reconcile_enqueued: bool,
    body_message_ids: HashMap<u32, String>,
}

enum ScheduledTask {
    OpenFolder { folder_id: usize },
    HeaderBatch { folder_id: usize, uids: Vec<u32> },
    Reconcile { folder_id: usize },
    BodyFetch { folder_id: usize, uid: u32 },
}

struct QueueInner {
    folders: Vec<FolderWorkState>,
    open_queue: Vec<usize>,
    header_batches: HashMap<usize, VecDeque<Vec<u32>>>,
    reconcile_queue: Vec<usize>,
    body_batches: HashMap<usize, VecDeque<u32>>,
    in_flight: usize,
    active_by_worker: HashMap<usize, String>,
    retry_counts: HashMap<(usize, u32), u8>,
    fatal_error: Option<CommandError>,
    completed_folders: u64,
    total_folders: u64,
    completed_summaries: u64,
    total_summaries: u64,
    completed_bodies: u64,
    total_bodies: u64,
    opened_folders_count: usize,
    throttle_events: u64,
    peak_workers: usize,
    first_arrival_ms: Option<u128>,
}

impl QueueInner {
    fn has_pending_work(&self) -> bool {
        !self.open_queue.is_empty()
            || self.header_batches.values().any(|q| !q.is_empty())
            || !self.reconcile_queue.is_empty()
            || self.body_batches.values().any(|q| !q.is_empty())
    }

    fn pending_work_units(&self) -> usize {
        self.open_queue.len()
            + self
                .header_batches
                .values()
                .map(VecDeque::len)
                .sum::<usize>()
            + self.reconcile_queue.len()
            + self.body_batches.values().map(VecDeque::len).sum::<usize>()
    }

    fn is_finished(&self) -> bool {
        !self.has_pending_work() && self.in_flight == 0
    }

    fn active_mailbox_names(&self) -> Vec<String> {
        let mut names = Vec::with_capacity(MAX_ACTIVE_MAILBOX_NAMES);
        for name in self.active_by_worker.values() {
            if !names.contains(name) {
                names.push(name.clone());
                if names.len() >= MAX_ACTIVE_MAILBOX_NAMES {
                    break;
                }
            }
        }
        names
    }

    fn folder_priority(&self, folder_id: usize, focus: &SyncFocus) -> u8 {
        let folder = &self.folders[folder_id];
        match focus {
            SyncFocus::Mailbox(focused_id)
                if folder
                    .stored_id
                    .as_deref()
                    .is_some_and(|id| id == focused_id)
                    || folder
                        .mailbox
                        .as_ref()
                        .is_some_and(|mb| mb.id == *focused_id) =>
            {
                return 0;
            }
            SyncFocus::Unread => {
                if folder.descriptor.role == MailboxRole::Inbox {
                    return 0;
                }
                if folder
                    .stored_state
                    .as_ref()
                    .is_some_and(|state| state.unread_count > 0)
                {
                    return 1;
                }
            }
            SyncFocus::Starred if folder.descriptor.role == MailboxRole::Inbox => {
                return 0;
            }
            _ => {}
        }
        match folder.descriptor.role {
            MailboxRole::Inbox => 1,
            MailboxRole::Sent | MailboxRole::Drafts => 2,
            MailboxRole::Archive => 3,
            MailboxRole::Other => 4,
            MailboxRole::Trash | MailboxRole::Junk => 5,
        }
    }

    fn next_task(
        &mut self,
        worker_id: usize,
        selected_folder: Option<usize>,
        focus: &SyncFocus,
        active_worker_count: usize,
    ) -> Option<ScheduledTask> {
        // 1. If the worker already has a selected folder with pending header
        //    batches and nothing of strictly higher priority is waiting, stay
        //    on this folder to avoid an extra SELECT round-trip.
        if let Some(current) = selected_folder {
            let current_has_headers = self
                .header_batches
                .get(&current)
                .is_some_and(|q| !q.is_empty());
            if current_has_headers {
                let current_prio = self.folder_priority(current, focus);
                let higher_open = self
                    .open_queue
                    .iter()
                    .any(|&fid| self.folder_priority(fid, focus) < current_prio);
                let higher_header = self.header_batches.iter().any(|(&fid, q)| {
                    !q.is_empty() && self.folder_priority(fid, focus) < current_prio
                });
                if !higher_open && !higher_header {
                    if let Some(uids) = self
                        .header_batches
                        .get_mut(&current)
                        .and_then(VecDeque::pop_front)
                    {
                        self.mark_in_flight(worker_id, current);
                        return Some(ScheduledTask::HeaderBatch {
                            folder_id: current,
                            uids,
                        });
                    }
                }
            }
        }

        // 2. Fan out across multiple folders early so concurrent sessions work
        //    on distinct folders rather than serializing behind one folder.
        let desired_parallel_folders = active_worker_count.max(2);
        let active_header_folders = self
            .header_batches
            .values()
            .filter(|q| !q.is_empty())
            .count();
        let best_open = self
            .open_queue
            .iter()
            .enumerate()
            .min_by_key(|(_, &fid)| (self.folder_priority(fid, focus), fid))
            .map(|(idx, &fid)| (idx, fid, self.folder_priority(fid, focus)));
        let best_header = self
            .header_batches
            .iter()
            .filter(|(_, q)| !q.is_empty())
            .min_by_key(|(&fid, _)| {
                (
                    self.folder_priority(fid, focus),
                    usize::from(selected_folder != Some(fid)),
                    fid,
                )
            })
            .map(|(&fid, _)| (fid, self.folder_priority(fid, focus)));

        let should_open = match (best_open, best_header) {
            (Some((_, _, open_prio)), Some((_, header_prio))) => {
                open_prio < header_prio || active_header_folders < desired_parallel_folders
            }
            (Some(_), None) => true,
            (None, _) => false,
        };

        if should_open {
            if let Some((idx, fid, _)) = best_open {
                self.open_queue.remove(idx);
                self.opened_folders_count += 1;
                self.mark_in_flight(worker_id, fid);
                return Some(ScheduledTask::OpenFolder { folder_id: fid });
            }
        }

        // 3. Header batches by priority (preferring already-selected folder on tie).
        if let Some((fid, _)) = best_header {
            if let Some(uids) = self
                .header_batches
                .get_mut(&fid)
                .and_then(VecDeque::pop_front)
            {
                self.mark_in_flight(worker_id, fid);
                return Some(ScheduledTask::HeaderBatch {
                    folder_id: fid,
                    uids,
                });
            }
        }

        // 4. Reconcile completed folders.
        if !self.reconcile_queue.is_empty() {
            let best = self
                .reconcile_queue
                .iter()
                .enumerate()
                .min_by_key(|(_, &fid)| {
                    (
                        self.folder_priority(fid, focus),
                        usize::from(selected_folder != Some(fid)),
                        fid,
                    )
                })
                .map(|(idx, &fid)| (idx, fid));
            if let Some((idx, fid)) = best {
                self.reconcile_queue.remove(idx);
                self.mark_in_flight(worker_id, fid);
                return Some(ScheduledTask::Reconcile { folder_id: fid });
            }
        }

        // 5. Optional body prefetch always runs after header/reconcile work.
        let best_body = self
            .body_batches
            .iter()
            .filter(|(_, q)| !q.is_empty())
            .min_by_key(|(&fid, _)| {
                (
                    self.folder_priority(fid, focus),
                    usize::from(selected_folder != Some(fid)),
                    fid,
                )
            })
            .map(|(&fid, _)| fid);
        if let Some(fid) = best_body {
            if let Some(uid) = self
                .body_batches
                .get_mut(&fid)
                .and_then(VecDeque::pop_front)
            {
                self.mark_in_flight(worker_id, fid);
                return Some(ScheduledTask::BodyFetch {
                    folder_id: fid,
                    uid,
                });
            }
        }

        None
    }

    fn mark_in_flight(&mut self, worker_id: usize, folder_id: usize) {
        self.in_flight += 1;
        self.active_by_worker.insert(
            worker_id,
            self.folders[folder_id].descriptor.progress_name.clone(),
        );
    }

    fn finish_in_flight(&mut self, worker_id: usize) {
        self.in_flight = self.in_flight.saturating_sub(1);
        self.active_by_worker.remove(&worker_id);
    }
}

struct SchedulerState {
    inner: StdMutex<QueueInner>,
    work_notify: Notify,
    scale_notify: Notify,
    bodystructure_disabled: AtomicBool,
    condstore: bool,
    download_full_messages: bool,
    active_workers: AtomicU64,
    started_at: Instant,
}

impl SchedulerState {
    fn has_backlog(&self) -> bool {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.pending_work_units() > 0
    }

    fn is_finished(&self) -> bool {
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.is_finished()
    }

    fn should_stop(&self, observer: &(dyn SyncObserver + Send + Sync)) -> bool {
        if observer.is_cancelled() {
            return true;
        }
        let inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.fatal_error.is_some()
    }

    fn set_fatal(&self, error: CommandError) {
        let mut inner = self
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.fatal_error.is_none() {
            inner.fatal_error = Some(error);
        }
        drop(inner);
        self.work_notify.notify_waiters();
        self.scale_notify.notify_waiters();
    }

    fn take_fatal(&self) -> Option<CommandError> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .fatal_error
            .clone()
    }
}

/// Descending UID batching with slow-start sizing (`5 -> 10 -> 20`) so the
/// newest messages stream into the UI immediately while keeping throughput high.
pub(super) fn build_descending_batches(mut uids: Vec<u32>) -> VecDeque<Vec<u32>> {
    uids.sort_unstable_by(|a, b| b.cmp(a));
    let mut batches = VecDeque::new();
    let mut offset = 0;
    let mut step = 0usize;
    while offset < uids.len() {
        let size = match step {
            0 => 5,
            1 => 10,
            _ => FETCH_BATCH_SIZE,
        };
        let end = (offset + size).min(uids.len());
        batches.push_back(uids[offset..end].to_vec());
        offset = end;
        step += 1;
    }
    batches
}

fn is_retryable_throttle_command_error(error: &CommandError) -> bool {
    matches!(
        error.code.as_str(),
        "sync.imap_rate_limited"
            | "sync.imap_connection_failed"
            | "sync.message_fetch_failed"
            | "sync.mailbox_open_failed"
            | "sync.mailbox_search_failed"
            | "sync.flags_fetch_failed"
    ) && error.retryable
}

fn status_matches_stored(
    status: &async_imap::types::Mailbox,
    stored: &StoredMailboxSyncState,
    condstore: bool,
) -> bool {
    if stored.last_synced_at.is_none() || stored.uid_validity == 0 {
        return false;
    }
    if status.uid_validity != Some(stored.uid_validity) {
        return false;
    }
    if status.uid_next != Some(stored.uid_next) {
        return false;
    }
    if status.exists != stored.total_count {
        return false;
    }
    if status.unseen != Some(stored.unread_count) {
        return false;
    }
    if stored.total_count > 0 && stored.last_uid.saturating_add(1) < stored.uid_next {
        return false;
    }
    if condstore {
        return status.highest_modseq.is_some() && status.highest_modseq == stored.highest_modseq;
    }
    true
}

#[allow(clippy::too_many_arguments)]
pub(super) async fn run_account_sync<T, F, Fut>(
    mut initial_sessions: Vec<(SessionPermit, Session<T>)>,
    connect: F,
    budget: &SessionBudgetRegistry,
    account: &ImapAccountConfig,
    sink: &(dyn MailSyncSink + Send + Sync),
    observer: &(dyn SyncObserver + Send + Sync),
    initial_bodystructure_mode: BodystructureMode,
) -> CommandResult<SchedulerOutcome<T>>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
    F: Fn() -> Fut + Send + Sync,
    Fut: Future<Output = CommandResult<Session<T>>> + Send,
{
    let started_at = Instant::now();
    if observer.is_cancelled() {
        return Err(CommandError::new("account.runtime_stopped"));
    }

    // Ensure we have at least one live session for LIST / CAPABILITY / STATUS.
    if initial_sessions.is_empty() {
        let permit = budget.acquire_primary_sync(&account.account_id).await?;
        let session = connect().await?;
        initial_sessions.push((permit, session));
    }

    let (primary_permit, mut primary_session) = initial_sessions.remove(0);

    let folders = primary_session
        .list(Some(""), Some("*"))
        .await
        .map_err(map_imap_err("sync.folder_list_failed", true))?
        .try_collect::<Vec<_>>()
        .await
        .map_err(map_imap_err("sync.folder_list_failed", true))?;
    let capabilities = primary_session
        .capabilities()
        .await
        .map_err(map_imap_err("sync.imap_capability_failed", true))?;
    let condstore = capabilities.has_str("CONDSTORE");

    let descriptors = folders
        .into_iter()
        .map(|folder| {
            let name = folder.name().to_owned();
            let display_name = super::encoding::decode_modified_utf7(&name);
            let delimiter = folder.delimiter().map(str::to_owned);
            FolderDescriptor {
                role: mailbox_role(&display_name, folder.attributes()),
                selectable: !folder.attributes().contains(&NameAttribute::NoSelect),
                progress_name: mailbox_leaf_display_name(&display_name, delimiter.as_deref())
                    .to_owned(),
                delimiter,
                name,
                display_name,
            }
        })
        .collect::<Vec<_>>();

    precreate_folder_tree(sink, &account.account_slot_id, &descriptors, observer).await?;

    let stored_states: HashMap<String, StoredMailboxSyncState> = sink
        .list_mailbox_sync_states(&account.account_slot_id)
        .await?
        .into_iter()
        .map(|state| (state.remote_name.clone(), state))
        .collect();

    let total_folders = descriptors.len() as u64;
    let mut completed_folders = 0u64;
    let mut folder_states = Vec::new();
    let mut open_queue = Vec::new();
    let status_query = if condstore {
        "(UIDVALIDITY UIDNEXT MESSAGES UNSEEN HIGHESTMODSEQ)"
    } else {
        "(UIDVALIDITY UIDNEXT MESSAGES UNSEEN)"
    };

    for descriptor in descriptors {
        if observer.is_cancelled() {
            return Err(CommandError::new("account.runtime_stopped"));
        }
        if !descriptor.selectable {
            let mailbox = sink
                .upsert_mailbox(
                    &account.account_slot_id,
                    &RemoteMailbox {
                        name: descriptor.name,
                        display_name: descriptor.display_name,
                        delimiter: descriptor.delimiter,
                        role: descriptor.role,
                        selectable: false,
                        uid_validity: 0,
                        uid_next: 0,
                        total_count: 0,
                        unread_count: 0,
                        highest_modseq: None,
                    },
                )
                .await?;
            observer.notify(SyncNotice::MailboxChanged {
                mailbox_id: mailbox.id,
                revision: 0,
            });
            completed_folders += 1;
            continue;
        }

        let stored = stored_states.get(&descriptor.name).cloned();
        let mut skipped = false;
        if let Some(ref stored_state) = stored {
            if stored_state.last_synced_at.is_some() && stored_state.uid_validity != 0 {
                if let Ok(status) = primary_session.status(&descriptor.name, status_query).await {
                    if status_matches_stored(&status, stored_state, condstore) {
                        let pending_bodies = if account.download_full_messages {
                            !sink
                                .pending_body_locations(&stored_state.id, None)
                                .await?
                                .is_empty()
                        } else {
                            false
                        };
                        if !pending_bodies {
                            skipped = true;
                            completed_folders += 1;
                        }
                    }
                }
            }
        }

        if skipped {
            continue;
        }

        let folder_id = folder_states.len();
        folder_states.push(FolderWorkState {
            descriptor,
            stored_id: stored.as_ref().map(|s| s.id.clone()),
            previous_modseq: stored.as_ref().and_then(|s| s.highest_modseq),
            stored_state: stored,
            mailbox: None,
            uid_validity: 0,
            highest_modseq: None,
            can_use_changedsince: false,
            remote_uids: HashSet::new(),
            highest_uid: 0,
            remaining_header_batches: 0,
            reconcile_enqueued: false,
            body_message_ids: HashMap::new(),
        });
        open_queue.push(folder_id);
    }

    observer.notify(SyncNotice::Folders {
        completed: completed_folders,
        total: total_folders,
        mailbox_name: folder_states
            .first()
            .map(|f| f.descriptor.progress_name.clone()),
        active_mailbox_names: Vec::new(),
    });

    if open_queue.is_empty() {
        observer.notify(SyncNotice::Folders {
            completed: total_folders,
            total: total_folders,
            mailbox_name: None,
            active_mailbox_names: Vec::new(),
        });
        let mut reusable = vec![(primary_permit, primary_session)];
        reusable.extend(initial_sessions);
        return Ok(SchedulerOutcome {
            reusable_sessions: reusable,
            bodystructure_disabled: initial_bodystructure_mode == BodystructureMode::Disabled,
        });
    }

    let state = SchedulerState {
        inner: StdMutex::new(QueueInner {
            folders: folder_states,
            open_queue,
            header_batches: HashMap::new(),
            reconcile_queue: Vec::new(),
            body_batches: HashMap::new(),
            in_flight: 0,
            active_by_worker: HashMap::new(),
            retry_counts: HashMap::new(),
            fatal_error: None,
            completed_folders,
            total_folders,
            completed_summaries: 0,
            total_summaries: 0,
            completed_bodies: 0,
            total_bodies: 0,
            opened_folders_count: 0,
            throttle_events: 0,
            peak_workers: 0,
            first_arrival_ms: None,
        }),
        work_notify: Notify::new(),
        scale_notify: Notify::new(),
        bodystructure_disabled: AtomicBool::new(
            initial_bodystructure_mode == BodystructureMode::Disabled,
        ),
        condstore,
        download_full_messages: account.download_full_messages,
        active_workers: AtomicU64::new(0),
        started_at,
    };

    let mut workers = FuturesUnordered::new();
    let mut next_worker_id = 0usize;
    let mut reusable_sessions = Vec::new();

    // Seed with the primary session and any pre-checked-out idle sessions.
    let mut seed_sessions = Vec::with_capacity(1 + initial_sessions.len());
    seed_sessions.push((primary_permit, primary_session));
    seed_sessions.extend(initial_sessions);
    for (permit, sess) in seed_sessions {
        let worker_id = next_worker_id;
        next_worker_id += 1;
        workers.push(run_worker(
            worker_id,
            permit,
            Some(sess),
            &connect,
            budget,
            account,
            sink,
            observer,
            &state,
        ));
    }

    loop {
        while state.has_backlog() && !state.should_stop(observer) {
            if let Some(permit) = budget.try_acquire_sync(&account.account_id) {
                let worker_id = next_worker_id;
                next_worker_id += 1;
                workers.push(run_worker(
                    worker_id, permit, None, &connect, budget, account, sink, observer, &state,
                ));
            } else {
                break;
            }
        }

        if workers.is_empty() {
            if state.should_stop(observer) || state.is_finished() {
                break;
            }
            // All previous workers exited (e.g. after throttle or poison) while
            // retryable tasks remain. Back off briefly and acquire a primary slot.
            tokio::time::sleep(THROTTLE_RETRY_BACKOFF).await;
            if state.should_stop(observer) {
                break;
            }
            let permit = budget.acquire_primary_sync(&account.account_id).await?;
            let worker_id = next_worker_id;
            next_worker_id += 1;
            workers.push(run_worker(
                worker_id, permit, None, &connect, budget, account, sink, observer, &state,
            ));
            continue;
        }

        tokio::select! {
            Some(outcome) = workers.next() => {
                if let Some(reusable) = outcome {
                    reusable_sessions.push(reusable);
                }
            }
            _ = state.scale_notify.notified() => {}
        }
    }

    if let Some(error) = state.take_fatal() {
        return Err(error);
    }
    if observer.is_cancelled() {
        return Err(CommandError::new("account.runtime_stopped"));
    }

    observer.notify(SyncNotice::Folders {
        completed: total_folders,
        total: total_folders,
        mailbox_name: None,
        active_mailbox_names: Vec::new(),
    });

    {
        let inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let elapsed_ms = started_at.elapsed().as_millis();
        let (_, _, final_limit) = budget.snapshot(&account.account_id);
        tracing::info!(
            account_id = %account.account_id,
            elapsed_ms,
            first_arrival_ms = ?inner.first_arrival_ms,
            folders_total = inner.total_folders,
            folders_opened = inner.opened_folders_count,
            summaries_synced = inner.completed_summaries,
            bodies_synced = inner.completed_bodies,
            peak_workers = inner.peak_workers,
            final_session_limit = final_limit,
            throttle_events = inner.throttle_events,
            "concurrent account sync completed"
        );
    }

    Ok(SchedulerOutcome {
        reusable_sessions,
        bodystructure_disabled: state.bodystructure_disabled.load(Ordering::Acquire),
    })
}

#[allow(clippy::too_many_arguments)]
async fn run_worker<T, F, Fut>(
    worker_id: usize,
    permit: SessionPermit,
    initial_session: Option<Session<T>>,
    connect: &F,
    budget: &SessionBudgetRegistry,
    account: &ImapAccountConfig,
    sink: &(dyn MailSyncSink + Send + Sync),
    observer: &(dyn SyncObserver + Send + Sync),
    state: &SchedulerState,
) -> Option<(SessionPermit, Session<T>)>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
    F: Fn() -> Fut + Send + Sync,
    Fut: Future<Output = CommandResult<Session<T>>> + Send,
{
    let active_now = state.active_workers.fetch_add(1, Ordering::AcqRel) + 1;
    {
        let mut inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.peak_workers = inner.peak_workers.max(active_now as usize);
    }

    struct WorkerCounterGuard<'a>(&'a AtomicU64);
    impl Drop for WorkerCounterGuard<'_> {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::AcqRel);
        }
    }
    let _counter_guard = WorkerCounterGuard(&state.active_workers);

    let mut session = match initial_session {
        Some(sess) => sess,
        None => match connect().await {
            Ok(sess) => sess,
            Err(error) => {
                if is_retryable_throttle_command_error(&error) {
                    let ceiling = budget.record_throttle(&account.account_id);
                    let _ = sink
                        .save_imap_session_ceiling(&account.account_slot_id, ceiling)
                        .await;
                    let mut inner = state
                        .inner
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    inner.throttle_events += 1;
                    // Only fail the whole sync if no other worker is alive to carry on.
                    if state.active_workers.load(Ordering::Acquire) <= 1 && !inner.is_finished() {
                        drop(inner);
                        // Let the driver retry via primary slot unless auth failed.
                    }
                } else {
                    state.set_fatal(error);
                }
                return None;
            }
        },
    };

    let mut selected_folder: Option<usize> = None;

    loop {
        if state.should_stop(observer) {
            return None;
        }
        // Honor interactive priority or shrunk limit at batch boundaries.
        // Drop the permit immediately (return None) so waiting interactive
        // requests acquire the freed slot right away.
        if budget.should_yield_sync_worker(&account.account_id)
            && state.active_workers.load(Ordering::Acquire) > 1
        {
            return None;
        }

        let task = {
            let notified = state.work_notify.notified();
            let focus = observer.focus();
            let active_count = state.active_workers.load(Ordering::Acquire) as usize;
            let next = {
                let mut inner = state
                    .inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if inner.fatal_error.is_some() || observer.is_cancelled() {
                    return None;
                }
                if let Some(task) =
                    inner.next_task(worker_id, selected_folder, &focus, active_count)
                {
                    Some(task)
                } else if inner.is_finished() {
                    return Some((permit, session));
                } else {
                    None
                }
            };
            match next {
                Some(task) => task,
                None => {
                    notified.await;
                    continue;
                }
            }
        };

        let task_result = match task {
            ScheduledTask::OpenFolder { folder_id } => {
                execute_open_folder(
                    &mut session,
                    &mut selected_folder,
                    folder_id,
                    account,
                    sink,
                    observer,
                    state,
                )
                .await
            }
            ScheduledTask::HeaderBatch { folder_id, uids } => {
                execute_header_batch(
                    &mut session,
                    &mut selected_folder,
                    folder_id,
                    uids,
                    account,
                    sink,
                    observer,
                    state,
                )
                .await
            }
            ScheduledTask::Reconcile { folder_id } => {
                execute_reconcile(
                    &mut session,
                    &mut selected_folder,
                    folder_id,
                    account,
                    sink,
                    observer,
                    state,
                )
                .await
            }
            ScheduledTask::BodyFetch { folder_id, uid } => {
                execute_body_fetch(
                    &mut session,
                    &mut selected_folder,
                    folder_id,
                    uid,
                    account,
                    sink,
                    observer,
                    state,
                )
                .await
            }
        };

        {
            let mut inner = state
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.finish_in_flight(worker_id);
        }
        state.work_notify.notify_waiters();

        match task_result {
            Ok(WorkerStepOutcome::Continue) => {
                let has_backlog = state.has_backlog();
                let scaled = budget.record_success(&account.account_id, has_backlog);
                if scaled || has_backlog {
                    state.scale_notify.notify_one();
                }
            }
            Ok(WorkerStepOutcome::DropSessionAfterBodystructurePoison) => {
                // Only this poisoned session is dropped; other workers keep
                // running in degraded mode and the driver spawns a clean
                // replacement if backlog remains.
                state.scale_notify.notify_one();
                return None;
            }
            Err(TaskFailure::ThrottleRequeued) => {
                let ceiling = budget.record_throttle(&account.account_id);
                let _ = sink
                    .save_imap_session_ceiling(&account.account_slot_id, ceiling)
                    .await;
                {
                    let mut inner = state
                        .inner
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    inner.throttle_events += 1;
                }
                state.work_notify.notify_waiters();
                state.scale_notify.notify_one();
                return None;
            }
            Err(TaskFailure::Fatal(error)) => {
                state.set_fatal(error);
                return None;
            }
        }
    }
}

enum WorkerStepOutcome {
    Continue,
    DropSessionAfterBodystructurePoison,
}

enum TaskFailure {
    ThrottleRequeued,
    Fatal(CommandError),
}

async fn ensure_folder_selected<T>(
    session: &mut Session<T>,
    selected_folder: &mut Option<usize>,
    folder_id: usize,
    folder_name: &str,
    condstore: bool,
) -> CommandResult<Option<async_imap::types::Mailbox>>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    if *selected_folder == Some(folder_id) {
        return Ok(None);
    }
    let mailbox = select_mailbox(session, folder_name, condstore).await?;
    *selected_folder = Some(folder_id);
    Ok(Some(mailbox))
}

async fn select_mailbox<T>(
    session: &mut Session<T>,
    folder_name: &str,
    condstore: bool,
) -> CommandResult<async_imap::types::Mailbox>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let result = if condstore {
        session.select_condstore(folder_name).await
    } else {
        session.examine(folder_name).await
    };
    result.map_err(|error| classify_imap_op_error("sync.mailbox_open_failed", &error))
}

#[track_caller]
fn classify_imap_op_error(code: &'static str, error: &async_imap::error::Error) -> CommandError {
    if is_imap_throttle_error(error) {
        crate::diagnostics::command_error("sync.imap_rate_limited", true, error)
    } else {
        crate::diagnostics::command_error(code, true, error)
    }
}

fn try_requeue_task(
    state: &SchedulerState,
    retry_key: (usize, u32),
    requeue: impl FnOnce(&mut QueueInner),
    error: CommandError,
) -> TaskFailure {
    if !is_retryable_throttle_command_error(&error) {
        return TaskFailure::Fatal(error);
    }
    let mut inner = state
        .inner
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let attempts = inner.retry_counts.entry(retry_key).or_insert(0);
    if *attempts >= MAX_TASK_RETRIES {
        return TaskFailure::Fatal(error);
    }
    *attempts += 1;
    requeue(&mut inner);
    TaskFailure::ThrottleRequeued
}

async fn execute_open_folder<T>(
    session: &mut Session<T>,
    selected_folder: &mut Option<usize>,
    folder_id: usize,
    account: &ImapAccountConfig,
    sink: &(dyn MailSyncSink + Send + Sync),
    observer: &(dyn SyncObserver + Send + Sync),
    state: &SchedulerState,
) -> Result<WorkerStepOutcome, TaskFailure>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let (descriptor, prev_state) = {
        let inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let folder = &inner.folders[folder_id];
        (
            FolderDescriptor {
                name: folder.descriptor.name.clone(),
                display_name: folder.descriptor.display_name.clone(),
                progress_name: folder.descriptor.progress_name.clone(),
                delimiter: folder.descriptor.delimiter.clone(),
                role: folder.descriptor.role.clone(),
                selectable: folder.descriptor.selectable,
            },
            folder.stored_state.clone(),
        )
    };

    let selected = match select_mailbox(session, &descriptor.name, state.condstore).await {
        Ok(mb) => mb,
        Err(error) => {
            return Err(try_requeue_task(
                state,
                (folder_id, 0),
                |inner| inner.open_queue.push(folder_id),
                error,
            ));
        }
    };
    *selected_folder = Some(folder_id);

    let uid_validity = selected.uid_validity.unwrap_or_default();
    if uid_validity == 0 {
        return Err(TaskFailure::Fatal(CommandError::new(
            "sync.uid_not_supported",
        )));
    }

    let (unseen_count, remote_uids) = if selected.exists == 0 {
        (0u32, HashSet::new())
    } else {
        let unseen = match session.uid_search("UNSEEN").await {
            Ok(set) => set,
            Err(error) => {
                let err = classify_imap_op_error("sync.mailbox_search_failed", &error);
                return Err(try_requeue_task(
                    state,
                    (folder_id, 0),
                    |inner| inner.open_queue.push(folder_id),
                    err,
                ));
            }
        };
        let all = match session.uid_search("ALL").await {
            Ok(set) => set,
            Err(error) => {
                let err = classify_imap_op_error("sync.mailbox_search_failed", &error);
                return Err(try_requeue_task(
                    state,
                    (folder_id, 0),
                    |inner| inner.open_queue.push(folder_id),
                    err,
                ));
            }
        };
        (unseen.len() as u32, all)
    };

    let highest_modseq = selected.highest_modseq;
    let mailbox = sink
        .upsert_mailbox(
            &account.account_slot_id,
            &RemoteMailbox {
                name: descriptor.name,
                display_name: descriptor.display_name,
                delimiter: descriptor.delimiter,
                role: descriptor.role,
                selectable: true,
                uid_validity,
                uid_next: selected.uid_next.unwrap_or_default(),
                total_count: selected.exists,
                unread_count: unseen_count,
                highest_modseq,
            },
        )
        .await
        .map_err(TaskFailure::Fatal)?;

    observer.notify(SyncNotice::MailboxChanged {
        mailbox_id: mailbox.id.clone(),
        revision: 0,
    });

    let stored_uids: HashSet<u32> = sink
        .stored_uids(&mailbox.id, uid_validity)
        .await
        .map_err(TaskFailure::Fatal)?
        .into_iter()
        .collect();

    let missing_uids: Vec<u32> = remote_uids
        .iter()
        .copied()
        .filter(|uid| !stored_uids.contains(uid))
        .collect();

    let any_expunged = stored_uids.iter().any(|uid| !remote_uids.contains(uid));
    let can_use_changedsince = state.condstore
        && !any_expunged
        && prev_state.as_ref().is_some_and(|prev| {
            prev.uid_validity == uid_validity
                && prev.last_synced_at.is_some()
                && prev.highest_modseq.is_some_and(|m| m > 0)
        });

    let batches = build_descending_batches(missing_uids);
    let missing_count = batches.iter().map(Vec::len).sum::<usize>() as u64;
    let batch_count = batches.len();

    {
        let mut inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let folder = &mut inner.folders[folder_id];
        folder.stored_id = Some(mailbox.id.clone());
        folder.highest_uid = mailbox.last_uid;
        folder.mailbox = Some(mailbox);
        folder.uid_validity = uid_validity;
        folder.highest_modseq = highest_modseq;
        folder.can_use_changedsince = can_use_changedsince;
        folder.remote_uids = remote_uids;
        folder.remaining_header_batches = batch_count;

        if batch_count == 0 {
            folder.reconcile_enqueued = true;
            inner.reconcile_queue.push(folder_id);
        } else {
            inner.total_summaries += missing_count;
            inner.header_batches.insert(folder_id, batches);
        }
    }

    state.work_notify.notify_waiters();
    Ok(WorkerStepOutcome::Continue)
}

#[allow(clippy::too_many_arguments)]
async fn execute_header_batch<T>(
    session: &mut Session<T>,
    selected_folder: &mut Option<usize>,
    folder_id: usize,
    uids: Vec<u32>,
    account: &ImapAccountConfig,
    sink: &(dyn MailSyncSink + Send + Sync),
    observer: &(dyn SyncObserver + Send + Sync),
    state: &SchedulerState,
) -> Result<WorkerStepOutcome, TaskFailure>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let first_uid = uids.first().copied().unwrap_or_default();
    let (folder_name, progress_name, mailbox, uid_validity, default_notification_enabled) = {
        let inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let folder = &inner.folders[folder_id];
        (
            folder.descriptor.name.clone(),
            folder.descriptor.progress_name.clone(),
            folder
                .mailbox
                .clone()
                .expect("folder must be opened before header batches"),
            folder.uid_validity,
            folder.descriptor.role == MailboxRole::Inbox,
        )
    };

    if let Err(error) = ensure_folder_selected(
        session,
        selected_folder,
        folder_id,
        &folder_name,
        state.condstore,
    )
    .await
    {
        return Err(try_requeue_task(
            state,
            (folder_id, first_uid),
            |inner| {
                inner
                    .header_batches
                    .entry(folder_id)
                    .or_default()
                    .push_front(uids);
            },
            error,
        ));
    }

    let query = if state.condstore {
        "(UID FLAGS MODSEQ INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER])"
    } else {
        "(UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER])"
    };
    let mut summaries = match session.uid_fetch(format_uid_set(&uids), query).await {
        Ok(stream) => stream,
        Err(error) => {
            let err = classify_imap_op_error("sync.message_fetch_failed", &error);
            return Err(try_requeue_task(
                state,
                (folder_id, first_uid),
                |inner| {
                    inner
                        .header_batches
                        .entry(folder_id)
                        .or_default()
                        .push_front(uids);
                },
                err,
            ));
        }
    };

    let mut fetched_messages = Vec::with_capacity(uids.len());
    loop {
        match summaries.try_next().await {
            Ok(Some(summary)) => {
                let Some(uid) = summary.uid else {
                    continue;
                };
                let received_at = summary
                    .internal_date()
                    .map(|value| value.timestamp())
                    .unwrap_or_default();
                let (unread, flagged) = message_flag_state(summary.flags());
                let summary = FetchedMessageSummary {
                    uid,
                    received_at,
                    unread,
                    flagged,
                    header: summary.header().unwrap_or_default().to_vec(),
                    size: summary.size.unwrap_or_default() as u64,
                    modseq: summary.modseq,
                };
                let mut message = parse_message_in_background(MessageParseInput {
                    uid: summary.uid,
                    uid_validity,
                    size: summary.size,
                    received_at: summary.received_at,
                    unread: summary.unread,
                    flagged: summary.flagged,
                    header: summary.header,
                    raw: None,
                })
                .await
                .map_err(TaskFailure::Fatal)?;
                message.modseq = summary.modseq;
                fetched_messages.push(message);
            }
            Ok(None) => break,
            Err(error) => {
                drop(summaries);
                let err = classify_imap_op_error("sync.message_fetch_failed", &error);
                return Err(try_requeue_task(
                    state,
                    (folder_id, first_uid),
                    |inner| {
                        inner
                            .header_batches
                            .entry(folder_id)
                            .or_default()
                            .push_front(uids);
                    },
                    err,
                ));
            }
        }
    }
    drop(summaries);

    // `async-imap`'s `parse_fetches` stops on a tagged `NO`/`BAD` response
    // without surfacing it as a stream error, which manifests as an empty
    // result set for a non-empty UID batch that was just returned by SEARCH.
    // Requeue once or twice as a throttle/transient failure so we shrink
    // concurrency and retry on a fresh session; if the UIDs still come back
    // empty after retries (genuinely expunged mid-sync), continue cleanly.
    if fetched_messages.is_empty() && !uids.is_empty() {
        let mut inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let attempts = inner
            .retry_counts
            .entry((folder_id, first_uid))
            .or_insert(0);
        if *attempts < MAX_TASK_RETRIES {
            *attempts += 1;
            inner
                .header_batches
                .entry(folder_id)
                .or_default()
                .push_front(uids);
            return Err(TaskFailure::ThrottleRequeued);
        }
    }

    let mut session_poisoned = false;
    if !state.bodystructure_disabled.load(Ordering::Acquire) && !fetched_messages.is_empty() {
        match fetch_bodystructures(session, &uids).await {
            Ok(by_uid) => {
                let previews = match fetch_preview_samples(session, &by_uid).await {
                    Ok(previews) => previews,
                    Err(error) => {
                        tracing::warn!(
                            code = %error.code,
                            mailbox_name = %progress_name,
                            "preview section fetch failed; using stable fallback for this batch"
                        );
                        HashMap::new()
                    }
                };
                for message in &mut fetched_messages {
                    if let Some(structure) = by_uid.get(&message.uid) {
                        if !structure.attachments.is_empty() {
                            message.attachments = structure.attachments.clone();
                        }
                    }
                    if let Some(preview) = previews.get(&message.uid) {
                        message.preview = preview.clone();
                    }
                }
            }
            Err(error) => {
                tracing::warn!(
                    code = %error.code,
                    mailbox_name = %progress_name,
                    "bodystructure fetch failed; degrading account locally without restarting pool"
                );
                state.bodystructure_disabled.store(true, Ordering::Release);
                session_poisoned = true;
            }
        }
    }

    // Emit newest messages first inside each batch for smooth top-down arrival.
    fetched_messages.sort_unstable_by(|a, b| {
        b.received_at
            .cmp(&a.received_at)
            .then_with(|| b.uid.cmp(&a.uid))
    });

    // Single grouped write per batch (header + structure + preview together).
    let outcomes = sink
        .upsert_messages(&account.account_slot_id, &mailbox.id, &fetched_messages)
        .await
        .map_err(TaskFailure::Fatal)?;

    let mut batch_highest_uid = 0u32;
    let mut contacts_changed = false;
    for (message, outcome) in fetched_messages.iter().zip(outcomes.iter()) {
        batch_highest_uid = batch_highest_uid.max(message.uid);
        contacts_changed |= outcome.contacts_changed;
        if outcome.is_new_location {
            observer.notify(SyncNotice::MessageArrived {
                mailbox_id: mailbox.id.clone(),
                item: message_list_item_from_remote(
                    mailbox.id.clone(),
                    message,
                    outcome.message_id.clone(),
                ),
            });
            if message.unread && !mailbox.notification_baseline_required {
                let sender = message.from.first();
                observer.notify(SyncNotice::NewMessageCandidate {
                    mailbox_id: mailbox.id.clone(),
                    message_id: outcome.message_id.clone(),
                    sender_name: sender.and_then(|address| address.name.clone()),
                    sender_email: sender.map_or_else(String::new, |address| address.email.clone()),
                    subject: message.subject.clone(),
                    default_enabled: default_notification_enabled,
                });
            }
        }
    }
    if contacts_changed {
        observer.notify(SyncNotice::ContactsChanged);
    }

    let (completed, total, active_names) = {
        let mut inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if inner.first_arrival_ms.is_none() && !fetched_messages.is_empty() {
            inner.first_arrival_ms = Some(state.started_at.elapsed().as_millis());
        }
        inner.completed_summaries += fetched_messages.len() as u64;
        let folder = &mut inner.folders[folder_id];
        folder.highest_uid = folder.highest_uid.max(batch_highest_uid);
        folder.remaining_header_batches = folder.remaining_header_batches.saturating_sub(1);
        if folder.remaining_header_batches == 0 && !folder.reconcile_enqueued {
            folder.reconcile_enqueued = true;
            inner.reconcile_queue.push(folder_id);
        }
        (
            inner.completed_summaries,
            inner.total_summaries,
            inner.active_mailbox_names(),
        )
    };

    observer.notify(SyncNotice::Summaries {
        completed,
        total,
        mailbox_name: progress_name,
        active_mailbox_names: active_names,
    });

    if session_poisoned {
        Ok(WorkerStepOutcome::DropSessionAfterBodystructurePoison)
    } else {
        Ok(WorkerStepOutcome::Continue)
    }
}

#[allow(clippy::too_many_arguments)]
async fn execute_reconcile<T>(
    session: &mut Session<T>,
    selected_folder: &mut Option<usize>,
    folder_id: usize,
    _account: &ImapAccountConfig,
    sink: &(dyn MailSyncSink + Send + Sync),
    observer: &(dyn SyncObserver + Send + Sync),
    state: &SchedulerState,
) -> Result<WorkerStepOutcome, TaskFailure>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let (
        folder_name,
        progress_name,
        mailbox,
        uid_validity,
        highest_modseq,
        previous_modseq,
        can_use_changedsince,
        remote_uids,
        highest_uid,
    ) = {
        let inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let folder = &inner.folders[folder_id];
        (
            folder.descriptor.name.clone(),
            folder.descriptor.progress_name.clone(),
            folder
                .mailbox
                .clone()
                .expect("folder must be opened before reconcile"),
            folder.uid_validity,
            folder.highest_modseq,
            folder.previous_modseq,
            folder.can_use_changedsince,
            folder.remote_uids.clone(),
            folder.highest_uid,
        )
    };

    if let Err(error) = ensure_folder_selected(
        session,
        selected_folder,
        folder_id,
        &folder_name,
        state.condstore,
    )
    .await
    {
        return Err(try_requeue_task(
            state,
            (folder_id, u32::MAX),
            |inner| inner.reconcile_queue.push(folder_id),
            error,
        ));
    }

    let changed = if remote_uids.is_empty() {
        sink.reconcile_mailbox(&mailbox.id, uid_validity, highest_modseq, &[])
            .await
            .map_err(TaskFailure::Fatal)?
    } else if can_use_changedsince {
        let prev_modseq = previous_modseq.unwrap_or_default();
        if highest_modseq == Some(prev_modseq) && prev_modseq > 0 {
            sink.apply_flag_deltas(&mailbox.id, uid_validity, highest_modseq, &[])
                .await
                .map_err(TaskFailure::Fatal)?
        } else {
            let delta_query = format!("(UID FLAGS MODSEQ) (CHANGEDSINCE {prev_modseq})");
            match fetch_flag_states(session, &delta_query).await {
                Ok(states) => sink
                    .apply_flag_deltas(&mailbox.id, uid_validity, highest_modseq, &states)
                    .await
                    .map_err(TaskFailure::Fatal)?,
                Err(error) if is_imap_throttle_error(&error) => {
                    let err = classify_imap_op_error("sync.flags_fetch_failed", &error);
                    return Err(try_requeue_task(
                        state,
                        (folder_id, u32::MAX),
                        |inner| inner.reconcile_queue.push(folder_id),
                        err,
                    ));
                }
                Err(_) => {
                    // Server rejected CHANGEDSINCE despite advertising CONDSTORE;
                    // fall back cleanly to full flag reconciliation.
                    reconcile_flags(
                        session,
                        sink,
                        state.condstore,
                        uid_validity,
                        highest_modseq,
                        &mailbox,
                    )
                    .await
                    .map_err(|error| {
                        try_requeue_task(
                            state,
                            (folder_id, u32::MAX),
                            |inner| inner.reconcile_queue.push(folder_id),
                            error,
                        )
                    })?
                }
            }
        }
    } else {
        reconcile_flags(
            session,
            sink,
            state.condstore,
            uid_validity,
            highest_modseq,
            &mailbox,
        )
        .await
        .map_err(|error| {
            try_requeue_task(
                state,
                (folder_id, u32::MAX),
                |inner| inner.reconcile_queue.push(folder_id),
                error,
            )
        })?
    };

    sink.complete_mailbox(&mailbox.id, highest_uid)
        .await
        .map_err(TaskFailure::Fatal)?;

    observer.notify(SyncNotice::MailboxReconciled {
        mailbox_id: mailbox.id.clone(),
        revision: 0,
        changed,
    });

    if state.download_full_messages {
        let pending = pending_body_locations(
            sink.pending_body_locations(&mailbox.id, None)
                .await
                .map_err(TaskFailure::Fatal)?,
            uid_validity,
        );
        let locations: Vec<_> = pending
            .into_iter()
            .filter(|loc| remote_uids.contains(&loc.uid))
            .collect();
        if !locations.is_empty() {
            let mut inner = state
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let mut uids = VecDeque::with_capacity(locations.len());
            let mut message_ids = HashMap::with_capacity(locations.len());
            for loc in locations.into_iter().rev() {
                uids.push_back(loc.uid);
                message_ids.insert(loc.uid, loc.message_id);
            }
            inner.total_bodies += uids.len() as u64;
            inner.folders[folder_id].body_message_ids = message_ids;
            inner.body_batches.insert(folder_id, uids);
        }
    }

    let (completed_folders, total_folders, active_names) = {
        let mut inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.completed_folders += 1;
        (
            inner.completed_folders,
            inner.total_folders,
            inner.active_mailbox_names(),
        )
    };
    observer.notify(SyncNotice::Folders {
        completed: completed_folders,
        total: total_folders,
        mailbox_name: Some(progress_name),
        active_mailbox_names: active_names,
    });

    Ok(WorkerStepOutcome::Continue)
}

#[allow(clippy::too_many_arguments)]
async fn execute_body_fetch<T>(
    session: &mut Session<T>,
    selected_folder: &mut Option<usize>,
    folder_id: usize,
    uid: u32,
    account: &ImapAccountConfig,
    sink: &(dyn MailSyncSink + Send + Sync),
    observer: &(dyn SyncObserver + Send + Sync),
    state: &SchedulerState,
) -> Result<WorkerStepOutcome, TaskFailure>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let (folder_name, progress_name, mailbox_id, uid_validity, message_id) = {
        let inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let folder = &inner.folders[folder_id];
        (
            folder.descriptor.name.clone(),
            folder.descriptor.progress_name.clone(),
            folder.mailbox.as_ref().expect("opened mailbox").id.clone(),
            folder.uid_validity,
            folder.body_message_ids.get(&uid).cloned(),
        )
    };
    let Some(message_id) = message_id else {
        return Ok(WorkerStepOutcome::Continue);
    };

    if let Err(error) = ensure_folder_selected(
        session,
        selected_folder,
        folder_id,
        &folder_name,
        state.condstore,
    )
    .await
    {
        return Err(try_requeue_task(
            state,
            (folder_id, uid),
            |inner| {
                inner
                    .body_batches
                    .entry(folder_id)
                    .or_default()
                    .push_front(uid);
            },
            error,
        ));
    }

    if state.bodystructure_disabled.load(Ordering::Acquire) {
        match session::fetch_remote_messages(session, std::slice::from_ref(&uid), uid_validity)
            .await
        {
            Ok(messages) => {
                sink.upsert_messages(&account.account_slot_id, &mailbox_id, &messages)
                    .await
                    .map_err(TaskFailure::Fatal)?;
            }
            Err(error) if is_message_unavailable_error(&error.code) => {}
            Err(error) => {
                return Err(try_requeue_task(
                    state,
                    (folder_id, uid),
                    |inner| {
                        inner
                            .body_batches
                            .entry(folder_id)
                            .or_default()
                            .push_front(uid);
                    },
                    error,
                ));
            }
        }
    } else {
        match session::fetch_remote_message_body(session, uid).await {
            Ok(body) => {
                sink.replace_message_body(&account.account_slot_id, &message_id, &body)
                    .await
                    .map_err(TaskFailure::Fatal)?;
            }
            Err(error) if error.code == SELECTIVE_FETCH_UNSUPPORTED => {
                state.bodystructure_disabled.store(true, Ordering::Release);
                {
                    let mut inner = state
                        .inner
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    inner
                        .body_batches
                        .entry(folder_id)
                        .or_default()
                        .push_front(uid);
                }
                return Ok(WorkerStepOutcome::DropSessionAfterBodystructurePoison);
            }
            Err(error) if is_message_unavailable_error(&error.code) => {
                tracing::warn!(
                    uid,
                    mailbox_name = %progress_name,
                    code = %error.code,
                    "message no longer available on server, skipping body fetch"
                );
            }
            Err(error) => {
                return Err(try_requeue_task(
                    state,
                    (folder_id, uid),
                    |inner| {
                        inner
                            .body_batches
                            .entry(folder_id)
                            .or_default()
                            .push_front(uid);
                    },
                    error,
                ));
            }
        }
    }

    let (completed, total, active_names) = {
        let mut inner = state
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.completed_bodies += 1;
        (
            inner.completed_bodies,
            inner.total_bodies,
            inner.active_mailbox_names(),
        )
    };
    observer.notify(SyncNotice::Bodies {
        completed,
        total,
        mailbox_name: progress_name,
        active_mailbox_names: active_names,
    });
    Ok(WorkerStepOutcome::Continue)
}

async fn fetch_flag_states<T>(
    session: &mut Session<T>,
    query: &str,
) -> Result<Vec<RemoteMessageState>, async_imap::error::Error>
where
    T: AsyncRead + AsyncWrite + Unpin + std::fmt::Debug + Send,
{
    let items = session
        .uid_fetch("1:*", query)
        .await?
        .try_collect::<Vec<_>>()
        .await?;
    Ok(items
        .into_iter()
        .filter_map(|item| {
            let uid = item.uid?;
            let flags = item.flags().collect::<Vec<_>>();
            Some(RemoteMessageState {
                uid,
                unread: !flags.iter().any(|flag| matches!(flag, Flag::Seen)),
                flagged: flags.iter().any(|flag| matches!(flag, Flag::Flagged)),
                modseq: item.modseq,
            })
        })
        .collect())
}
