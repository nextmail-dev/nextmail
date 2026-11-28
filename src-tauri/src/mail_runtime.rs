mod content;
mod operations;
mod progress_emission;
mod runtime_support;

use progress_emission::ProgressEmission;
use runtime_support::*;

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, RwLock,
    },
    time::Duration,
};

use crate::core::{
    AccountManagementDetail, AccountRemovalImpact, AccountRuntimeState, AccountRuntimeSummary,
    AddressPresentation, CommandError, CommandResult, ContactDetail, ContactDraft,
    ContactGroupDetail, ContactGroupDraft, ContactGroupSummary, ContactListPage,
    ContactSuggestions, ContactSummary, ImapAccountConfig, ImapSyncProvider, MailSyncSink,
    MailboxRole, MailboxSummary, MessageAddress, MessageDetail, MessageListItem, MessageListPage,
    NewMailCandidate, NotificationDisplayMode, NotificationNavigationTarget, PendingOperationKind,
    RemoteOperation, RemoteOperationKind, SyncFocus, SyncInterval, SyncPhase, SyncProgress,
};
use crate::storage::{MailRepository, MailRepositoryProvider, PendingOperationWork};
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::OnceCell;

use crate::adapters::AttachmentOpener;
use crate::application::AppService;
use crate::notification_runtime::NotificationRuntime;

const UNREAD_VIRTUAL_MAILBOX_ID: &str = "__nextmail_unread__";
const STARRED_VIRTUAL_MAILBOX_ID: &str = "__nextmail_starred__";

pub struct MailRuntime {
    app: AppHandle,
    service: Arc<AppService>,
    repository: OnceCell<Arc<MailRepository>>,
    recovery: OnceCell<()>,
    progress: RwLock<HashMap<String, SyncProgress>>,
    progress_emissions: Mutex<HashMap<String, ProgressEmission>>,
    runtime_states: RwLock<HashMap<String, AccountRuntimeSummary>>,
    supervisors: RwLock<HashMap<String, Arc<AccountSupervisor>>>,
    active_focus: RwLock<Option<(String, SyncFocus)>>,
    provider: Arc<dyn ImapSyncProvider>,
    repository_provider: Arc<dyn MailRepositoryProvider>,
    attachment_opener: Arc<dyn AttachmentOpener>,
    notifications: Arc<NotificationRuntime>,
    next_generation: AtomicU64,
    contact_revision: AtomicU64,
    contact_backfills: Mutex<HashSet<String>>,
    started: AtomicBool,
}

impl MailRuntime {
    pub fn new(
        app: AppHandle,
        service: Arc<AppService>,
        provider: Arc<dyn ImapSyncProvider>,
        repository_provider: Arc<dyn MailRepositoryProvider>,
        attachment_opener: Arc<dyn AttachmentOpener>,
        notifications: Arc<NotificationRuntime>,
    ) -> Self {
        Self {
            app,
            service,
            repository: OnceCell::new(),
            recovery: OnceCell::new(),
            progress: RwLock::new(HashMap::new()),
            progress_emissions: Mutex::new(HashMap::new()),
            runtime_states: RwLock::new(HashMap::new()),
            supervisors: RwLock::new(HashMap::new()),
            active_focus: RwLock::new(None),
            provider,
            repository_provider,
            attachment_opener,
            notifications,
            next_generation: AtomicU64::new(1),
            contact_revision: AtomicU64::new(1),
            contact_backfills: Mutex::new(HashSet::new()),
            started: AtomicBool::new(false),
        }
    }

    pub fn set_sync_focus(&self, account_id: &str, mailbox_id: Option<&str>) {
        let focus = match mailbox_id.map(str::trim).filter(|value| !value.is_empty()) {
            None => SyncFocus::None,
            Some(UNREAD_VIRTUAL_MAILBOX_ID) => SyncFocus::Unread,
            Some(STARRED_VIRTUAL_MAILBOX_ID) => SyncFocus::Starred,
            Some(id) => SyncFocus::Mailbox(id.to_owned()),
        };
        if let Ok(mut guard) = self.active_focus.write() {
            *guard = if account_id.trim().is_empty() {
                None
            } else {
                Some((account_id.to_owned(), focus))
            };
        }
    }

    pub(super) fn focus_for(&self, account_id: &str) -> SyncFocus {
        self.active_focus
            .read()
            .ok()
            .and_then(|guard| {
                guard
                    .as_ref()
                    .filter(|(focused_account, _)| focused_account == account_id)
                    .map(|(_, focus)| focus.clone())
            })
            .unwrap_or(SyncFocus::None)
    }

    pub(super) fn is_focused_view(&self, account_id: &str, item: &MessageListItem) -> bool {
        match self.focus_for(account_id) {
            SyncFocus::Mailbox(mailbox_id) => item.mailbox_id == mailbox_id,
            SyncFocus::Unread => item.unread,
            SyncFocus::Starred => item.flagged,
            SyncFocus::None => false,
        }
    }

    pub fn start(self: &Arc<Self>) {
        if self.app.state::<crate::state::AppState>().demo.active() {
            return;
        }
        self.started.store(true, Ordering::Release);
        self.reconcile_accounts();
    }

    pub fn reconcile_accounts(self: &Arc<Self>) {
        let Ok(accounts) = self.service.list_account_summaries() else {
            return;
        };
        let configured = accounts
            .iter()
            .map(|account| account.id.clone())
            .collect::<std::collections::HashSet<_>>();
        let existing = self
            .supervisors
            .read()
            .map(|values| values.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        for account_id in existing {
            if !configured.contains(&account_id) {
                self.stop_account(&account_id, AccountRuntimeState::Stopped);
            }
        }
        if let Ok(mut emissions) = self.progress_emissions.lock() {
            emissions.retain(|id, _| configured.contains(id));
        }
        if !self.started.load(Ordering::Acquire) {
            return;
        }
        for account in accounts {
            self.ensure_supervisor(&account.id);
        }
    }

    pub fn stop_for_demo(&self) {
        self.started.store(false, Ordering::Release);
        let ids = self
            .supervisors
            .read()
            .map(|values| values.keys().cloned().collect::<Vec<_>>())
            .unwrap_or_default();
        for id in ids {
            self.stop_account(&id, AccountRuntimeState::Stopped);
        }
    }

    pub fn restart_account(self: &Arc<Self>, account_id: &str) {
        self.stop_account(account_id, AccountRuntimeState::Stopped);
        if self.started.load(Ordering::Acquire) {
            self.ensure_supervisor(account_id);
        }
    }

    pub fn begin_remove_account(&self, account_id: &str) {
        self.stop_account(account_id, AccountRuntimeState::Removing);
    }

    pub fn request_pending_operations(&self, account_id: &str) {
        if let Some(supervisor) = self.supervisor(account_id) {
            supervisor
                .pending_operations_requested
                .store(true, Ordering::Release);
            supervisor.operations_wake.notify_one();
        }
    }

    pub fn request_pending_operations_by_slot(&self, account_slot_id: &str) {
        if let Ok(account) = self.service.account_record_for_slot(account_slot_id) {
            self.request_pending_operations(&account.id);
        }
    }

    fn notify_sync_schedule_changed(&self, account_id: &str) {
        if let Some(supervisor) = self.supervisor(account_id) {
            supervisor.sync_wake.notify_one();
        }
    }

    pub fn report_account_error_by_slot(&self, account_slot_id: &str, error: &CommandError) {
        if let Ok(account) = self.service.account_record_for_slot(account_slot_id) {
            self.handle_runtime_error(&account.id, error, Duration::from_secs(5));
            if is_authentication_error(&error.code) {
                if let Some(supervisor) = self.supervisor(&account.id) {
                    supervisor.sync_wake.notify_one();
                    supervisor.operations_wake.notify_one();
                }
            }
        }
    }

    pub fn ensure_account_writable(&self, account_id: &str) -> CommandResult<()> {
        self.service.account_record(account_id)?;
        if self.runtime_state_is(account_id, AccountRuntimeState::Removing) {
            return Err(CommandError::new("account.removing"));
        }
        Ok(())
    }

    pub fn list_account_runtime_summaries(&self) -> Vec<AccountRuntimeSummary> {
        let accounts = self.service.list_account_summaries().unwrap_or_default();
        let states = self.runtime_states.read().ok();
        accounts
            .into_iter()
            .map(|account| {
                states
                    .as_ref()
                    .and_then(|values| values.get(&account.id).cloned())
                    .unwrap_or_else(|| AccountRuntimeSummary::stopped(account.id))
            })
            .collect()
    }

    pub async fn get_account_removal_impact(
        &self,
        account_id: &str,
    ) -> CommandResult<AccountRemovalImpact> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .account_removal_impact(&account.data_slot_id)
            .await
    }

    fn ensure_supervisor(self: &Arc<Self>, account_id: &str) {
        if self.app.state::<crate::state::AppState>().demo.active() {
            return;
        }
        if self.supervisor(account_id).is_some() {
            return;
        }
        if self.service.account_record(account_id).is_err() {
            return;
        }
        let generation = self.next_generation.fetch_add(1, Ordering::AcqRel);
        let supervisor = Arc::new(AccountSupervisor::new(account_id, generation));
        let inserted = self.supervisors.write().ok().is_some_and(|mut values| {
            if values.contains_key(account_id) {
                false
            } else {
                values.insert(account_id.to_owned(), Arc::clone(&supervisor));
                true
            }
        });
        if !inserted {
            return;
        }
        self.start_contact_backfill(account_id);
        self.update_runtime_state(account_id, AccountRuntimeState::Starting, None, None);
        self.update_progress(
            account_id,
            SyncPhase::Connecting,
            0,
            0,
            None,
            Vec::new(),
            None,
        );
        let runtime = Arc::clone(self);
        let sync_supervisor = Arc::clone(&supervisor);
        tauri::async_runtime::spawn(async move {
            runtime.supervisor_loop(sync_supervisor).await;
        });
        let runtime = Arc::clone(self);
        tauri::async_runtime::spawn(async move {
            runtime.pending_operations_loop(supervisor).await;
        });
    }

    fn stop_account(&self, account_id: &str, state: AccountRuntimeState) {
        let supervisor = self
            .supervisors
            .write()
            .ok()
            .and_then(|mut values| values.remove(account_id));
        if let Some(supervisor) = supervisor {
            supervisor.stopped.store(true, Ordering::Release);
            supervisor.sync_wake.notify_waiters();
            supervisor.operations_wake.notify_waiters();
        }
        self.update_runtime_state(account_id, state, None, None);
    }

    fn start_contact_backfill(self: &Arc<Self>, account_id: &str) {
        let should_start = self
            .contact_backfills
            .lock()
            .ok()
            .is_some_and(|mut running| running.insert(account_id.to_owned()));
        if !should_start {
            return;
        }
        let runtime = Arc::clone(self);
        let account_id = account_id.to_owned();
        tauri::async_runtime::spawn(async move {
            if let Err(error) = runtime.run_contact_backfill(&account_id).await {
                tracing::warn!(
                    %account_id,
                    code = %error.code,
                    "contact backfill failed"
                );
            }
            if let Ok(mut running) = runtime.contact_backfills.lock() {
                running.remove(&account_id);
            }
        });
    }

    async fn run_contact_backfill(&self, account_id: &str) -> CommandResult<()> {
        let account = self.service.account_record(account_id)?;
        let contacts = self.repository().await?.contacts();
        let mut changes_pending = false;
        let mut batches_since_event = 0u8;
        loop {
            let batch = contacts.backfill_next_batch(&account.data_slot_id).await?;
            changes_pending |= batch.changed;
            batches_since_event = batches_since_event.saturating_add(1);
            if changes_pending && (batch.complete || batches_since_event >= 10) {
                self.emit_contacts_changed(account_id);
                changes_pending = false;
                batches_since_event = 0;
            }
            if batch.complete {
                tracing::info!(%account_id, "contact backfill completed");
                return Ok(());
            }
            if batch.processed == 0 {
                return Ok(());
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    pub(crate) fn emit_contacts_changed(&self, account_id: &str) {
        let revision = self.contact_revision.fetch_add(1, Ordering::AcqRel);
        if let Err(error) = self.app.emit(
            "contacts-changed",
            ContactsChangedEvent {
                account_id: account_id.to_owned(),
                revision,
            },
        ) {
            tracing::warn!(%account_id, error_type = std::any::type_name_of_val(&error), "contacts changed event failed");
        }
    }

    fn supervisor(&self, account_id: &str) -> Option<Arc<AccountSupervisor>> {
        self.supervisors
            .read()
            .ok()
            .and_then(|values| values.get(account_id).cloned())
    }

    fn is_current_supervisor(&self, account_id: &str, generation: u64) -> bool {
        self.supervisor(account_id)
            .is_some_and(|supervisor| supervisor.generation == generation)
    }

    async fn supervisor_loop(self: &Arc<Self>, supervisor: Arc<AccountSupervisor>) {
        let mut startup_sync_attempted = false;
        while !supervisor.stopped.load(Ordering::Acquire) {
            let account_id = supervisor.account_id.clone();
            if self.service.account_record(&account_id).is_err() {
                break;
            }
            if self.runtime_state_is(&account_id, AccountRuntimeState::ReauthRequired) {
                supervisor.sync_wake.notified().await;
                continue;
            }

            if !startup_sync_attempted {
                if let Err(error) = self
                    .run_sync(&account_id, supervisor.generation, true)
                    .await
                {
                    tracing::warn!(
                        %account_id,
                        code = %error.code,
                        "startup sync ended with an error"
                    );
                }
                if supervisor.stopped.load(Ordering::Acquire)
                    || !self.is_current_supervisor(&account_id, supervisor.generation)
                {
                    break;
                }
                startup_sync_attempted = true;
                supervisor
                    .manual_sync_requested
                    .store(false, Ordering::Release);
                self.request_pending_operations(&account_id);
                continue;
            }

            let interval = match self.sync_interval(&account_id).await {
                Ok(interval) => interval,
                Err(error) => {
                    self.handle_runtime_error(&account_id, &error, Duration::from_secs(0));
                    supervisor.sync_wake.notified().await;
                    continue;
                }
            };
            let wake = wait_for_supervisor(&supervisor, &interval).await;

            if supervisor.stopped.load(Ordering::Acquire) {
                break;
            }

            let manual = supervisor
                .manual_sync_requested
                .swap(false, Ordering::AcqRel);
            let should_sync = manual || wake == SupervisorWake::Periodic;
            if should_sync {
                if let Err(error) = self
                    .run_sync(&account_id, supervisor.generation, manual)
                    .await
                {
                    tracing::warn!(
                        %account_id,
                        code = %error.code,
                        manual,
                        "scheduled sync ended with an error"
                    );
                }
                if supervisor.stopped.load(Ordering::Acquire)
                    || !self.is_current_supervisor(&account_id, supervisor.generation)
                {
                    break;
                }
                self.request_pending_operations(&account_id);
            }
        }
        if self.is_current_supervisor(&supervisor.account_id, supervisor.generation) {
            self.stop_account(&supervisor.account_id, AccountRuntimeState::Stopped);
        }
    }

    async fn pending_operations_loop(self: &Arc<Self>, supervisor: Arc<AccountSupervisor>) {
        while !supervisor.stopped.load(Ordering::Acquire) {
            let account_id = supervisor.account_id.clone();
            if self.service.account_record(&account_id).is_err() {
                break;
            }
            if self.runtime_state_is(&account_id, AccountRuntimeState::ReauthRequired) {
                supervisor.operations_wake.notified().await;
                continue;
            }
            if !supervisor
                .pending_operations_requested
                .swap(false, Ordering::AcqRel)
            {
                supervisor.operations_wake.notified().await;
                continue;
            }
            let Ok(repository) = self.repository().await else {
                continue;
            };
            if let Err(error) = self
                .recovery
                .get_or_try_init(|| async {
                    repository.operations().recover_pending_operations().await
                })
                .await
            {
                tracing::warn!(
                    %account_id,
                    code = %error.code,
                    "pending operation recovery failed"
                );
            }
            if let Err(error) = self
                .drain_pending_operations(&account_id, supervisor.generation)
                .await
            {
                tracing::warn!(
                    %account_id,
                    code = %error.code,
                    "pending operation drain failed"
                );
            }
        }
    }

    pub async fn list_mailboxes(&self, account_id: &str) -> CommandResult<Vec<MailboxSummary>> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .read()
            .list_mailboxes(account_id, &account.data_slot_id)
            .await
    }

    pub async fn list_messages(
        &self,
        account_id: &str,
        mailbox_id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> CommandResult<MessageListPage> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .read()
            .list_messages(&account.data_slot_id, mailbox_id, cursor, limit)
            .await
    }

    pub async fn list_unread_messages(
        &self,
        account_id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> CommandResult<MessageListPage> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .read()
            .list_unread_messages(&account.data_slot_id, cursor, limit)
            .await
    }

    pub async fn list_starred_messages(
        &self,
        account_id: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> CommandResult<MessageListPage> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .read()
            .list_starred_messages(&account.data_slot_id, cursor, limit)
            .await
    }

    pub async fn search_messages(
        &self,
        account_id: &str,
        mailbox_id: Option<&str>,
        query: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> CommandResult<MessageListPage> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .read()
            .search_messages(&account.data_slot_id, mailbox_id, query, cursor, limit)
            .await
    }

    pub async fn get_message_detail(
        &self,
        account_id: &str,
        message_id: &str,
        mailbox_id: Option<&str>,
    ) -> CommandResult<MessageDetail> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .read()
            .get_message_detail(&account.data_slot_id, message_id, mailbox_id)
            .await
    }

    pub async fn list_contacts(
        &self,
        account_id: &str,
        query: &str,
        cursor: Option<&str>,
        limit: u32,
    ) -> CommandResult<ContactListPage> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .contacts()
            .list_contacts(&account.data_slot_id, query, cursor, limit)
            .await
    }

    pub async fn list_contact_suggestions(
        &self,
        account_id: &str,
        query: &str,
        limit: u32,
    ) -> CommandResult<ContactSuggestions> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .contacts()
            .list_suggestions(&account.data_slot_id, query, limit)
            .await
    }

    pub async fn resolve_contact_addresses(
        &self,
        account_id: &str,
        addresses: &[MessageAddress],
    ) -> CommandResult<Vec<AddressPresentation>> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .contacts()
            .resolve_addresses(&account.data_slot_id, addresses)
            .await
    }

    pub async fn get_contact_detail(
        &self,
        account_id: &str,
        contact_id: &str,
    ) -> CommandResult<ContactDetail> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .contacts()
            .get_contact_detail(&account.data_slot_id, contact_id, 20)
            .await
    }

    pub async fn list_contact_groups(
        &self,
        account_id: &str,
    ) -> CommandResult<Vec<ContactGroupSummary>> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .contacts()
            .list_contact_groups(&account.data_slot_id)
            .await
    }

    pub async fn get_contact_group(
        &self,
        account_id: &str,
        group_id: &str,
    ) -> CommandResult<ContactGroupDetail> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .contacts()
            .get_contact_group(&account.data_slot_id, group_id)
            .await
    }

    pub async fn save_contact_group(
        &self,
        account_id: &str,
        group_id: Option<&str>,
        draft: &ContactGroupDraft,
        expected_revision: Option<u64>,
    ) -> CommandResult<ContactGroupDetail> {
        let account = self.service.account_record(account_id)?;
        let group = self
            .repository()
            .await?
            .contacts()
            .save_contact_group(&account.data_slot_id, group_id, draft, expected_revision)
            .await?;
        self.emit_contacts_changed(account_id);
        Ok(group)
    }

    pub async fn delete_contact_group(
        &self,
        account_id: &str,
        group_id: &str,
        expected_revision: u64,
    ) -> CommandResult<()> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .contacts()
            .delete_contact_group(&account.data_slot_id, group_id, expected_revision)
            .await?;
        self.emit_contacts_changed(account_id);
        Ok(())
    }

    pub async fn get_contact_summary(
        &self,
        account_id: &str,
        contact_id: &str,
    ) -> CommandResult<ContactSummary> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .contacts()
            .get_contact_summary(&account.data_slot_id, contact_id)
            .await
    }

    pub async fn create_contact(
        &self,
        account_id: &str,
        draft: &ContactDraft,
    ) -> CommandResult<ContactSummary> {
        let account = self.service.account_record(account_id)?;
        let contact = self
            .repository()
            .await?
            .contacts()
            .create_contact(&account.data_slot_id, draft)
            .await?;
        self.emit_contacts_changed(account_id);
        Ok(contact)
    }

    pub async fn update_contact_name(
        &self,
        account_id: &str,
        contact_id: &str,
        name: &str,
        expected_revision: u64,
    ) -> CommandResult<ContactSummary> {
        let account = self.service.account_record(account_id)?;
        let contact = self
            .repository()
            .await?
            .contacts()
            .update_contact_name(&account.data_slot_id, contact_id, name, expected_revision)
            .await?;
        self.emit_contacts_changed(account_id);
        Ok(contact)
    }

    pub async fn delete_contacts(
        &self,
        account_id: &str,
        contact_ids: &[String],
    ) -> CommandResult<()> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .contacts()
            .delete_contacts(&account.data_slot_id, contact_ids)
            .await?;
        self.emit_contacts_changed(account_id);
        Ok(())
    }

    pub async fn resolve_notification_target(
        &self,
        candidate: &NewMailCandidate,
    ) -> Option<NotificationNavigationTarget> {
        let mailboxes = self.list_mailboxes(&candidate.account_id).await.ok()?;
        let requested = mailboxes
            .iter()
            .find(|mailbox| mailbox.id == candidate.mailbox_id && mailbox.selectable);
        let mailbox = requested
            .or_else(|| {
                mailboxes
                    .iter()
                    .find(|mailbox| mailbox.role == MailboxRole::Inbox && mailbox.selectable)
            })
            .or_else(|| mailboxes.iter().find(|mailbox| mailbox.selectable))?;
        let message_id = if requested.is_some()
            && self
                .get_message_detail(
                    &candidate.account_id,
                    &candidate.message_id,
                    Some(&candidate.mailbox_id),
                )
                .await
                .is_ok()
        {
            Some(candidate.message_id.clone())
        } else {
            None
        };
        Some(NotificationNavigationTarget {
            account_id: candidate.account_id.clone(),
            mailbox_id: mailbox.id.clone(),
            message_id,
        })
    }

    pub fn get_sync_progress(&self, account_id: &str) -> SyncProgress {
        self.progress
            .read()
            .ok()
            .and_then(|values| values.get(account_id).cloned())
            .unwrap_or_else(|| SyncProgress::idle(account_id))
    }

    pub async fn get_account_management_detail(
        &self,
        account_id: &str,
    ) -> CommandResult<AccountManagementDetail> {
        let account = self.service.account_record(account_id)?;
        let sync_interval = self
            .repository()
            .await?
            .read()
            .get_sync_interval(&account.data_slot_id)
            .await?;
        let download_full_messages = self
            .repository()
            .await?
            .read()
            .get_download_full_messages(&account.data_slot_id)
            .await?;
        Ok(AccountManagementDetail {
            id: account.id,
            email: account.email,
            display_name: account.display_name,
            incoming_host: account.incoming.host,
            incoming_port: account.incoming.port,
            security: account.incoming.security,
            sync_interval,
            download_full_messages,
        })
    }

    pub async fn set_account_sync_interval(
        self: &Arc<Self>,
        account_id: &str,
        sync_interval: SyncInterval,
    ) -> CommandResult<SyncInterval> {
        self.ensure_account_writable(account_id)?;
        let account = self.service.account_record(account_id)?;
        let updated = self
            .repository()
            .await?
            .read()
            .set_sync_interval(&account.data_slot_id, sync_interval)
            .await?;
        self.notify_sync_schedule_changed(account_id);
        Ok(updated)
    }

    pub async fn set_account_download_full_messages(
        &self,
        account_id: &str,
        enabled: bool,
    ) -> CommandResult<bool> {
        self.ensure_account_writable(account_id)?;
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .read()
            .set_download_full_messages(&account.data_slot_id, enabled)
            .await
    }

    pub fn sync_now(&self, account_id: &str) -> CommandResult<()> {
        self.ensure_account_writable(account_id)?;
        if self.runtime_state_is(account_id, AccountRuntimeState::Syncing) {
            return Err(CommandError::new("sync.already_running"));
        }
        let supervisor = self
            .supervisor(account_id)
            .ok_or_else(|| CommandError::new("account.runtime_stopped"))?;
        supervisor
            .manual_sync_requested
            .store(true, Ordering::Release);
        self.update_progress(
            account_id,
            SyncPhase::Connecting,
            0,
            0,
            None,
            Vec::new(),
            None,
        );
        supervisor.sync_wake.notify_one();
        Ok(())
    }

    async fn imap_config(&self, account_id: &str) -> CommandResult<ImapAccountConfig> {
        let account = self.service.account_record(account_id)?;
        let download_full_messages = self
            .repository()
            .await?
            .read()
            .get_download_full_messages(&account.data_slot_id)
            .await?;
        let password = self
            .service
            .account_password(&account.credential_ref)
            .await?;
        Ok(ImapAccountConfig {
            account_id: account.id,
            account_slot_id: account.data_slot_id,
            download_full_messages,
            host: account.incoming.host,
            port: account.incoming.port,
            security: account.incoming.security,
            username: account.incoming.username,
            password,
        })
    }

    async fn sync_interval(&self, account_id: &str) -> CommandResult<SyncInterval> {
        let account = self.service.account_record(account_id)?;
        self.repository()
            .await?
            .read()
            .get_sync_interval(&account.data_slot_id)
            .await
    }

    pub(crate) async fn repository(&self) -> CommandResult<&Arc<MailRepository>> {
        self.repository
            .get_or_try_init(|| async {
                let data_dir = self.service.configured_data_dir()?;
                self.repository_provider.open(&data_dir).await.map(Arc::new)
            })
            .await
    }

    async fn run_sync(
        &self,
        account_id: &str,
        generation: u64,
        report_progress: bool,
    ) -> CommandResult<()> {
        if !self.is_current_supervisor(account_id, generation) {
            return Err(CommandError::new("account.runtime_stopped"));
        }
        let account = self.service.account_record(account_id)?;
        let repository = Arc::clone(self.repository().await?);
        let notification_baseline_ready = repository
            .read()
            .notification_baseline_ready(&account.data_slot_id)
            .await?;
        tracing::info!(%account_id, report_progress, "sync started");
        self.update_runtime_state(account_id, AccountRuntimeState::Syncing, None, None);
        if report_progress {
            self.update_progress(
                account_id,
                SyncPhase::Connecting,
                0,
                0,
                None,
                Vec::new(),
                None,
            );
        }
        let observer = RuntimeObserver {
            runtime: self,
            account_id: account_id.to_owned(),
            generation,
            report_progress,
            candidates: Mutex::new(Vec::new()),
            contacts_changed: AtomicBool::new(false),
            arrival_batcher: ArrivalBatcher::new(self.app.clone(), account_id.to_owned()),
        };
        let sync_result = match self.imap_config(&account.id).await {
            Ok(config) => {
                let sink = repository.sync_sink();
                self.provider.synchronize(&config, &sink, &observer).await
            }
            Err(error) => Err(error),
        };
        observer.flush_arrivals();
        let result = match sync_result {
            Ok(()) => {
                repository
                    .sync_sink()
                    .complete_notification_baseline(&account.data_slot_id)
                    .await
            }
            Err(error) => Err(error),
        };
        if !self.is_current_supervisor(account_id, generation) {
            return Err(CommandError::new("account.runtime_stopped"));
        }
        match result {
            Ok(()) => {
                if observer.contacts_changed() {
                    self.emit_contacts_changed(account_id);
                }
                if notification_baseline_ready {
                    self.emit_new_mail_candidates(account_id, observer.take_candidates());
                }
                if report_progress {
                    self.update_progress(
                        account_id,
                        SyncPhase::Complete,
                        1,
                        1,
                        None,
                        Vec::new(),
                        None,
                    );
                }
                self.update_runtime_state(account_id, AccountRuntimeState::Ready, None, None);
                tracing::info!(%account_id, "sync completed");
                Ok(())
            }
            Err(error) => {
                tracing::error!(%account_id, code = %error.code, retryable = error.retryable, "sync failed");
                if report_progress {
                    self.update_progress(
                        account_id,
                        SyncPhase::Failed,
                        0,
                        0,
                        None,
                        Vec::new(),
                        Some(error.code.clone()),
                    );
                }
                if let Err(event_error) = self.app.emit(
                    "sync-failed",
                    SyncFailedEvent {
                        account_id: account_id.to_owned(),
                        code: error.code.clone(),
                        retryable: error.retryable,
                    },
                ) {
                    tracing::warn!(%account_id, error_type = std::any::type_name_of_val(&event_error), "sync failed event emission failed");
                }
                if is_authentication_error(&error.code) {
                    self.update_runtime_state(
                        account_id,
                        AccountRuntimeState::ReauthRequired,
                        Some(error.code.clone()),
                        None,
                    );
                } else {
                    self.update_runtime_state(
                        account_id,
                        AccountRuntimeState::Offline,
                        Some(error.code.clone()),
                        None,
                    );
                }
                Err(error)
            }
        }
    }

    fn emit_new_mail_candidates(&self, account_id: &str, candidates: Vec<PendingNewMailCandidate>) {
        let Ok(preferences) = self.service.get_notification_preferences() else {
            return;
        };
        let candidates = eligible_new_mail_candidates(&preferences, account_id, candidates);
        let visible = limit_notification_batch(
            &preferences.display_mode,
            preferences.max_stacked,
            candidates.clone(),
        );
        for candidate in &visible {
            if let Err(error) = self.app.emit("new-mail-candidate", candidate) {
                tracing::warn!(
                    %account_id,
                    message_id = %candidate.message_id,
                    error_type = std::any::type_name_of_val(&error),
                    "new mail candidate event failed"
                );
            }
        }
        self.notifications.present_batch(
            if preferences.use_system_notifications {
                candidates
            } else {
                visible
            },
            &preferences,
        );
    }

    fn runtime_state_is(&self, account_id: &str, expected: AccountRuntimeState) -> bool {
        self.runtime_states
            .read()
            .ok()
            .and_then(|values| values.get(account_id).cloned())
            .is_some_and(|summary| summary.state == expected)
    }

    fn handle_runtime_error(&self, account_id: &str, error: &CommandError, delay: Duration) {
        if is_authentication_error(&error.code) {
            self.update_runtime_state(
                account_id,
                AccountRuntimeState::ReauthRequired,
                Some(error.code.clone()),
                None,
            );
        } else {
            self.update_runtime_state(
                account_id,
                if error.retryable {
                    AccountRuntimeState::Retrying
                } else {
                    AccountRuntimeState::Offline
                },
                Some(error.code.clone()),
                error
                    .retryable
                    .then(|| unix_timestamp() + delay.as_secs() as i64),
            );
        }
    }

    fn update_runtime_state(
        &self,
        account_id: &str,
        state: AccountRuntimeState,
        error_code: Option<String>,
        retry_at: Option<i64>,
    ) {
        let summary = if let Ok(mut values) = self.runtime_states.write() {
            let revision = values
                .get(account_id)
                .map_or(1, |current| current.revision.saturating_add(1));
            let summary = AccountRuntimeSummary {
                account_id: account_id.to_owned(),
                state,
                error_code,
                retry_at,
                revision,
            };
            values.insert(account_id.to_owned(), summary.clone());
            summary
        } else {
            return;
        };
        if let Err(error) = self.app.emit("account-runtime-status-changed", summary) {
            tracing::warn!(%account_id, error_type = std::any::type_name_of_val(&error), "account runtime event failed");
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn update_progress(
        &self,
        account_id: &str,
        phase: SyncPhase,
        completed: u64,
        total: u64,
        current_mailbox_name: Option<String>,
        active_mailbox_names: Vec<String>,
        error_code: Option<String>,
    ) {
        let primary_mailbox = active_mailbox_names
            .first()
            .cloned()
            .or(current_mailbox_name);
        let progress = if let Ok(mut values) = self.progress.write() {
            let revision = values
                .get(account_id)
                .map_or(1, |current| current.revision.saturating_add(1));
            let progress = SyncProgress {
                account_id: account_id.to_owned(),
                phase,
                completed,
                total,
                current_mailbox_name: primary_mailbox,
                active_mailbox_names,
                error_code,
                revision,
            };
            values.insert(account_id.to_owned(), progress.clone());
            progress
        } else {
            return;
        };
        let emit = self.progress_emissions.lock().is_ok_and(|mut emissions| {
            emissions
                .entry(account_id.to_owned())
                .or_default()
                .should_emit(&progress, std::time::Instant::now())
        });
        if !emit {
            return;
        }
        if let Err(error) = self.app.emit_to("main", "sync-progress", progress) {
            tracing::warn!(%account_id, error_type = std::any::type_name_of_val(&error), "sync progress event failed");
        }
    }
}

fn limit_notification_batch(
    display_mode: &NotificationDisplayMode,
    max_stacked: u8,
    candidates: Vec<NewMailCandidate>,
) -> Vec<NewMailCandidate> {
    let limit = if *display_mode == NotificationDisplayMode::Replace {
        1
    } else {
        usize::from(max_stacked).max(1)
    };
    let skip = candidates.len().saturating_sub(limit);
    candidates.into_iter().skip(skip).collect()
}

fn required_destination(work: &PendingOperationWork) -> CommandResult<&str> {
    work.destination_mailbox_name
        .as_deref()
        .ok_or_else(|| CommandError::new("operation.destination_required"))
}

fn required_payload<'a>(
    work: &'a PendingOperationWork,
    key: &str,
    error_code: &str,
) -> CommandResult<&'a str> {
    work.payload
        .get(key)
        .and_then(|value| value.as_str())
        .ok_or_else(|| CommandError::new(error_code))
}

fn remote_operation(work: &PendingOperationWork) -> CommandResult<RemoteOperation> {
    let value = work
        .payload
        .get("value")
        .and_then(|value| value.as_bool())
        .unwrap_or(false);
    let kind = match work.kind {
        PendingOperationKind::SetRead => RemoteOperationKind::SetRead(value),
        PendingOperationKind::SetFlagged => RemoteOperationKind::SetFlagged(value),
        PendingOperationKind::Copy => RemoteOperationKind::Copy,
        PendingOperationKind::Move => RemoteOperationKind::Move,
        PendingOperationKind::Delete => RemoteOperationKind::Delete,
        PendingOperationKind::AppendSent | PendingOperationKind::AppendDraft => {
            return Err(CommandError::new("operation.kind_invalid"));
        }
    };
    Ok(RemoteOperation {
        kind,
        source_mailbox: work
            .source_mailbox_name
            .clone()
            .ok_or_else(|| CommandError::new("operation.source_required"))?,
        destination_mailbox: work.destination_mailbox_name.clone(),
        uid: work
            .uid
            .ok_or_else(|| CommandError::new("operation.uid_required"))?,
        uid_validity: work
            .uid_validity
            .ok_or_else(|| CommandError::new("operation.uid_required"))?,
        base_modseq: work.base_modseq,
    })
}

fn is_authentication_error(code: &str) -> bool {
    matches!(
        code,
        "credential.read_failed"
            | "sync.imap_authentication_failed"
            | "account.imap_authentication_failed"
            | "account.smtp_authentication_failed"
            | "send.smtp_authentication_failed"
    )
}

fn unix_timestamp() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_explicit_authentication_failures_require_reauthentication() {
        assert!(is_authentication_error("credential.read_failed"));
        assert!(is_authentication_error("sync.imap_authentication_failed"));
        assert!(is_authentication_error("send.smtp_authentication_failed"));
        assert!(!is_authentication_error("account.imap_timeout"));
        assert!(!is_authentication_error("account.imap_tls_failed"));
        assert!(!is_authentication_error("send.smtp_temporary_failure"));
    }

    #[test]
    fn configured_sync_intervals_have_only_the_requested_schedules() {
        assert_eq!(SyncInterval::Manual.minutes(), None);
        assert_eq!(SyncInterval::Minutes1.minutes(), Some(1));
        assert_eq!(SyncInterval::Minutes5.minutes(), Some(5));
        assert_eq!(SyncInterval::Minutes10.minutes(), Some(10));
    }

    #[test]
    fn notification_candidates_respect_hierarchy_and_deduplicate() {
        let mut preferences = crate::core::NotificationPreferences::default();
        preferences
            .folders
            .push(crate::core::NotificationFolderSetting {
                account_id: "account".to_owned(),
                mailbox_id: "archive".to_owned(),
                enabled: true,
            });
        let candidate =
            |mailbox_id: &str, message_id: &str, default_enabled: bool| PendingNewMailCandidate {
                candidate: NewMailCandidate {
                    account_id: "account".to_owned(),
                    mailbox_id: mailbox_id.to_owned(),
                    message_id: message_id.to_owned(),
                    sender_name: Some("Sender".to_owned()),
                    sender_email: "sender@example.com".to_owned(),
                    subject: "Subject".to_owned(),
                },
                default_enabled,
            };
        let eligible = eligible_new_mail_candidates(
            &preferences,
            "account",
            vec![
                candidate("inbox", "one", true),
                candidate("inbox", "one", true),
                candidate("archive", "two", false),
                candidate("sent", "three", false),
            ],
        );
        assert_eq!(eligible.len(), 2);
        assert_eq!(eligible[0].message_id, "one");
        assert_eq!(eligible[1].message_id, "two");

        preferences
            .accounts
            .push(crate::core::NotificationAccountSetting {
                account_id: "account".to_owned(),
                enabled: false,
            });
        assert!(eligible_new_mail_candidates(
            &preferences,
            "account",
            vec![candidate("inbox", "four", true)],
        )
        .is_empty());
    }

    #[test]
    fn notification_batches_keep_only_the_newest_visible_candidates() {
        let candidate = |id: &str| NewMailCandidate {
            account_id: "account".to_owned(),
            mailbox_id: "inbox".to_owned(),
            message_id: id.to_owned(),
            sender_name: None,
            sender_email: "sender@example.com".to_owned(),
            subject: id.to_owned(),
        };
        let candidates = vec![
            candidate("one"),
            candidate("two"),
            candidate("three"),
            candidate("four"),
        ];
        let stacked =
            limit_notification_batch(&NotificationDisplayMode::Stacked, 2, candidates.clone());
        assert_eq!(
            stacked
                .iter()
                .map(|candidate| candidate.message_id.as_str())
                .collect::<Vec<_>>(),
            ["three", "four"]
        );
        let replace = limit_notification_batch(&NotificationDisplayMode::Replace, 10, candidates);
        assert_eq!(replace[0].message_id, "four");
    }
}
