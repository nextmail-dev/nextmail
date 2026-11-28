use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use tokio::sync::{Notify, OwnedSemaphorePermit, Semaphore, TryAcquireError};

use crate::core::{CommandError, CommandResult};

pub(super) const MIN_ACCOUNT_SESSIONS: usize = 2;
pub(super) const DEFAULT_INITIAL_SESSIONS: usize = 3;
pub(super) const DEFAULT_SOFT_MAX_SESSIONS: usize = 8;
pub(super) const HARD_MAX_SESSIONS: usize = 12;
pub(super) const GLOBAL_SESSION_LIMIT: usize = 24;
pub(super) const RESERVED_INTERACTIVE_SESSIONS: usize = 1;
pub(super) const SCALE_UP_INTERVAL: Duration = Duration::from_secs(2);
pub(super) const THROTTLE_COOLDOWN: Duration = Duration::from_secs(60);

/// Pure state machine governing per-account adaptive IMAP concurrency.
#[derive(Clone, Debug)]
pub(super) struct AdaptiveAccountState {
    pub(super) current_limit: usize,
    pub(super) max_limit: usize,
    pub(super) learned_ceiling: Option<usize>,
    pub(super) cooldown_until: Option<Instant>,
    pub(super) last_scale_up: Option<Instant>,
    pub(super) consecutive_successes: u32,
}

impl AdaptiveAccountState {
    pub(super) fn new(provider_hint: Option<u8>, persisted_ceiling: Option<u8>) -> Self {
        let mut max_limit = provider_hint
            .map(usize::from)
            .unwrap_or(DEFAULT_SOFT_MAX_SESSIONS)
            .clamp(MIN_ACCOUNT_SESSIONS, HARD_MAX_SESSIONS);
        let (current_limit, learned_ceiling) = match persisted_ceiling {
            Some(ceiling) => {
                let safe_ceiling = usize::from(ceiling).clamp(MIN_ACCOUNT_SESSIONS, max_limit);
                max_limit = max_limit.min(safe_ceiling);
                let start = safe_ceiling.saturating_sub(1).max(MIN_ACCOUNT_SESSIONS);
                (start, Some(safe_ceiling))
            }
            None => (DEFAULT_INITIAL_SESSIONS.min(max_limit), None),
        };
        Self {
            current_limit,
            max_limit,
            learned_ceiling,
            cooldown_until: None,
            last_scale_up: None,
            consecutive_successes: 0,
        }
    }

    /// Reconciles freshly loaded provider hint / persisted ceiling without
    /// expanding above an already-learned tighter runtime ceiling.
    pub(super) fn apply_hints(&mut self, provider_hint: Option<u8>, persisted_ceiling: Option<u8>) {
        let hinted_max = provider_hint
            .map(usize::from)
            .unwrap_or(DEFAULT_SOFT_MAX_SESSIONS)
            .clamp(MIN_ACCOUNT_SESSIONS, HARD_MAX_SESSIONS);
        self.max_limit = self.max_limit.min(hinted_max).max(MIN_ACCOUNT_SESSIONS);
        if let Some(ceiling) = persisted_ceiling {
            let safe = usize::from(ceiling).clamp(MIN_ACCOUNT_SESSIONS, self.max_limit);
            self.max_limit = self.max_limit.min(safe).max(MIN_ACCOUNT_SESSIONS);
            self.learned_ceiling = Some(
                self.learned_ceiling
                    .map_or(safe, |existing| existing.min(safe)),
            );
        }
        self.current_limit = self
            .current_limit
            .clamp(MIN_ACCOUNT_SESSIONS, self.max_limit);
    }

    /// Target number of concurrent sync workers allowed right now. Always
    /// reserves at least `RESERVED_INTERACTIVE_SESSIONS` slot(s) for on-demand
    /// body/attachment fetches and pending operations, and yields additional
    /// sync capacity when interactive requests are waiting.
    pub(super) fn sync_worker_target(&self, interactive_waiters: usize) -> usize {
        let reserve = RESERVED_INTERACTIVE_SESSIONS + interactive_waiters.min(2);
        self.current_limit.saturating_sub(reserve).max(1)
    }

    /// Records a healthy batch/operation completion and performs slow-start
    /// scale-up (+1) when backlog exists, outside cooldown, and past the
    /// scale-up interval.
    pub(super) fn on_success(&mut self, now: Instant, has_backlog: bool) -> bool {
        self.consecutive_successes = self.consecutive_successes.saturating_add(1);
        if !has_backlog || self.current_limit >= self.max_limit {
            return false;
        }
        if self.cooldown_until.is_some_and(|until| now < until) {
            return false;
        }
        if self
            .last_scale_up
            .is_some_and(|last| now.duration_since(last) < SCALE_UP_INTERVAL)
        {
            return false;
        }
        if self.consecutive_successes < 2 {
            return false;
        }
        self.current_limit += 1;
        self.last_scale_up = Some(now);
        self.consecutive_successes = 0;
        true
    }

    /// Shrinks concurrency upon server rate-limiting or connection reset,
    /// enters a 60s cooldown, and returns the learned ceiling to persist.
    pub(super) fn on_throttle(&mut self, now: Instant, observed_active: usize) -> u8 {
        let base = observed_active.max(self.current_limit);
        let multiplied = (base * 3) / 4;
        let shrunk = multiplied
            .min(self.current_limit.saturating_sub(1))
            .max(MIN_ACCOUNT_SESSIONS);
        self.current_limit = shrunk;
        self.max_limit = self.max_limit.min(shrunk).max(MIN_ACCOUNT_SESSIONS);
        self.learned_ceiling = Some(shrunk);
        self.cooldown_until = Some(now + THROTTLE_COOLDOWN);
        self.consecutive_successes = 0;
        shrunk as u8
    }
}

struct AccountBudgetInner {
    active_total: usize,
    active_sync: usize,
    interactive_waiters: usize,
    state: AdaptiveAccountState,
}

struct AccountBudget {
    inner: Mutex<AccountBudgetInner>,
    notify: Notify,
}

impl AccountBudget {
    fn new(provider_hint: Option<u8>, persisted_ceiling: Option<u8>) -> Self {
        Self {
            inner: Mutex::new(AccountBudgetInner {
                active_total: 0,
                active_sync: 0,
                interactive_waiters: 0,
                state: AdaptiveAccountState::new(provider_hint, persisted_ceiling),
            }),
            notify: Notify::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PermitKind {
    Sync,
    Interactive,
}

/// RAII lease covering both the per-account dynamic budget and the global
/// cross-account IMAP session cap. Dropping the permit always releases both
/// slots and wakes waiting callers.
pub(super) struct SessionPermit {
    account: Arc<AccountBudget>,
    kind: PermitKind,
    _global: OwnedSemaphorePermit,
}

impl Drop for SessionPermit {
    fn drop(&mut self) {
        let mut inner = self
            .account
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.active_total = inner.active_total.saturating_sub(1);
        if self.kind == PermitKind::Sync {
            inner.active_sync = inner.active_sync.saturating_sub(1);
        }
        drop(inner);
        self.account.notify.notify_waiters();
    }
}

struct InteractiveWaiterGuard {
    account: Arc<AccountBudget>,
}

impl Drop for InteractiveWaiterGuard {
    fn drop(&mut self) {
        let mut inner = self
            .account
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        inner.interactive_waiters = inner.interactive_waiters.saturating_sub(1);
        drop(inner);
        self.account.notify.notify_waiters();
    }
}

/// Coordinates per-account adaptive IMAP concurrency and a global ceiling
/// across all accounts.
pub(super) struct SessionBudgetRegistry {
    global: Arc<Semaphore>,
    accounts: Mutex<HashMap<String, Arc<AccountBudget>>>,
}

impl Default for SessionBudgetRegistry {
    fn default() -> Self {
        Self::with_global_limit(GLOBAL_SESSION_LIMIT)
    }
}

impl SessionBudgetRegistry {
    pub(super) fn with_global_limit(global_limit: usize) -> Self {
        Self {
            global: Arc::new(Semaphore::new(global_limit.max(MIN_ACCOUNT_SESSIONS))),
            accounts: Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn configure_account(
        &self,
        account_id: &str,
        provider_hint: Option<u8>,
        persisted_ceiling: Option<u8>,
    ) {
        let mut accounts = self
            .accounts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match accounts.get(account_id) {
            Some(existing) => {
                let mut inner = existing
                    .inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                inner.state.apply_hints(provider_hint, persisted_ceiling);
            }
            None => {
                accounts.insert(
                    account_id.to_owned(),
                    Arc::new(AccountBudget::new(provider_hint, persisted_ceiling)),
                );
            }
        }
    }

    /// Acquires an interactive session slot (body/attachment/pending op).
    /// Signals sync workers to yield at their next batch boundary whenever
    /// capacity is tight.
    pub(super) async fn acquire_interactive(
        &self,
        account_id: &str,
    ) -> CommandResult<SessionPermit> {
        let account = self.account(account_id);
        {
            let mut inner = account
                .inner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            inner.interactive_waiters += 1;
        }
        let _waiter_guard = InteractiveWaiterGuard {
            account: Arc::clone(&account),
        };

        let global_permit = match Arc::clone(&self.global).try_acquire_owned() {
            Ok(permit) => permit,
            Err(TryAcquireError::NoPermits) => {
                tracing::debug!(%account_id, "waiting for global IMAP session slot");
                Arc::clone(&self.global)
                    .acquire_owned()
                    .await
                    .map_err(|error| {
                        crate::diagnostics::command_error(
                            "account.network_unavailable",
                            true,
                            &error,
                        )
                    })?
            }
            Err(TryAcquireError::Closed) => {
                return Err(CommandError::retryable("account.network_unavailable"));
            }
        };

        loop {
            let notified = account.notify.notified();
            {
                let mut inner = account
                    .inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if inner.active_total < inner.state.current_limit {
                    inner.active_total += 1;
                    return Ok(SessionPermit {
                        account: Arc::clone(&account),
                        kind: PermitKind::Interactive,
                        _global: global_permit,
                    });
                }
            }
            notified.await;
        }
    }

    /// Acquires the primary sync permit for an account, waiting if needed until
    /// at least one sync slot is free.
    pub(super) async fn acquire_primary_sync(
        &self,
        account_id: &str,
    ) -> CommandResult<SessionPermit> {
        let account = self.account(account_id);
        let global_permit = Arc::clone(&self.global)
            .acquire_owned()
            .await
            .map_err(|error| {
                crate::diagnostics::command_error("account.network_unavailable", true, &error)
            })?;

        loop {
            let notified = account.notify.notified();
            {
                let mut inner = account
                    .inner
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                let sync_target = inner.state.sync_worker_target(inner.interactive_waiters);
                if inner.active_total < inner.state.current_limit && inner.active_sync < sync_target
                {
                    inner.active_total += 1;
                    inner.active_sync += 1;
                    return Ok(SessionPermit {
                        account: Arc::clone(&account),
                        kind: PermitKind::Sync,
                        _global: global_permit,
                    });
                }
            }
            notified.await;
        }
    }

    /// Non-blocking attempt to expand the sync worker pool by one slot.
    pub(super) fn try_acquire_sync(&self, account_id: &str) -> Option<SessionPermit> {
        let account = self.account(account_id);
        let global_permit = Arc::clone(&self.global).try_acquire_owned().ok()?;
        let mut inner = account
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let sync_target = inner.state.sync_worker_target(inner.interactive_waiters);
        if inner.active_total < inner.state.current_limit && inner.active_sync < sync_target {
            inner.active_total += 1;
            inner.active_sync += 1;
            Some(SessionPermit {
                account: Arc::clone(&account),
                kind: PermitKind::Sync,
                _global: global_permit,
            })
        } else {
            drop(global_permit);
            None
        }
    }

    /// Returns true when a sync worker should exit at a batch boundary to honor
    /// a shrunk limit or yield capacity to waiting interactive operations.
    pub(super) fn should_yield_sync_worker(&self, account_id: &str) -> bool {
        let account = self.account(account_id);
        let inner = account
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let target = inner.state.sync_worker_target(inner.interactive_waiters);
        inner.active_sync > target || inner.active_total > inner.state.current_limit
    }

    pub(super) fn record_success(&self, account_id: &str, has_backlog: bool) -> bool {
        let account = self.account(account_id);
        let mut inner = account
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let scaled = inner.state.on_success(Instant::now(), has_backlog);
        if scaled {
            let new_limit = inner.state.current_limit;
            tracing::info!(
                %account_id,
                current_limit = new_limit,
                "scaled up adaptive IMAP session limit"
            );
            drop(inner);
            account.notify.notify_waiters();
        }
        scaled
    }

    pub(super) fn record_throttle(&self, account_id: &str) -> u8 {
        let account = self.account(account_id);
        let mut inner = account
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let observed = inner.active_total;
        let shrunk = inner.state.on_throttle(Instant::now(), observed);
        tracing::warn!(
            %account_id,
            observed_active = observed,
            new_ceiling = shrunk,
            "shrunk adaptive IMAP session limit after throttle or reset"
        );
        drop(inner);
        account.notify.notify_waiters();
        shrunk
    }

    pub(super) fn snapshot(&self, account_id: &str) -> (usize, usize, usize) {
        let account = self.account(account_id);
        let inner = account
            .inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (
            inner.active_total,
            inner.active_sync,
            inner.state.current_limit,
        )
    }

    fn account(&self, account_id: &str) -> Arc<AccountBudget> {
        let mut accounts = self
            .accounts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Arc::clone(
            accounts
                .entry(account_id.to_owned())
                .or_insert_with(|| Arc::new(AccountBudget::new(None, None))),
        )
    }
}

#[cfg(test)]
mod tests {
    use std::{
        sync::Arc,
        time::{Duration, Instant},
    };

    use super::{
        AdaptiveAccountState, SessionBudgetRegistry, DEFAULT_INITIAL_SESSIONS,
        DEFAULT_SOFT_MAX_SESSIONS, HARD_MAX_SESSIONS, MIN_ACCOUNT_SESSIONS, SCALE_UP_INTERVAL,
        THROTTLE_COOLDOWN,
    };

    #[test]
    fn adaptive_state_scales_up_slowly_and_shrinks_with_cooldown() {
        let start = Instant::now();
        let mut state = AdaptiveAccountState::new(None, None);
        assert_eq!(state.current_limit, DEFAULT_INITIAL_SESSIONS);
        assert_eq!(state.max_limit, DEFAULT_SOFT_MAX_SESSIONS);

        // First success does not immediately scale up.
        assert!(!state.on_success(start, true));
        assert_eq!(state.current_limit, DEFAULT_INITIAL_SESSIONS);
        // Second consecutive success with backlog scales up by +1.
        assert!(state.on_success(start, true));
        assert_eq!(state.current_limit, DEFAULT_INITIAL_SESSIONS + 1);
        // Within SCALE_UP_INTERVAL it will not scale up again.
        assert!(!state.on_success(start + Duration::from_millis(500), true));
        assert!(!state.on_success(start + Duration::from_millis(600), true));
        assert_eq!(state.current_limit, DEFAULT_INITIAL_SESSIONS + 1);
        // After interval it scales up again.
        let later = start + SCALE_UP_INTERVAL + Duration::from_millis(10);
        assert!(state.on_success(later, true));
        assert_eq!(state.current_limit, DEFAULT_INITIAL_SESSIONS + 2);

        // Throttle shrinks by ~0.75 and starts cooldown.
        let shrunk = state.on_throttle(later, 5);
        assert_eq!(shrunk, 3);
        assert_eq!(state.current_limit, 3);
        assert_eq!(state.max_limit, 3);
        assert_eq!(state.learned_ceiling, Some(3));

        // During cooldown and above learned ceiling, never scales up.
        assert!(!state.on_success(later + Duration::from_secs(10), true));
        assert!(!state.on_success(later + THROTTLE_COOLDOWN + Duration::from_secs(5), true));
        assert_eq!(state.current_limit, 3);
    }

    #[test]
    fn persisted_ceiling_starts_one_below_ceiling_and_respects_bounds() {
        let state = AdaptiveAccountState::new(Some(8), Some(6));
        assert_eq!(state.current_limit, 5);
        assert_eq!(state.max_limit, 6);

        let floor = AdaptiveAccountState::new(Some(2), Some(2));
        assert_eq!(floor.current_limit, MIN_ACCOUNT_SESSIONS);
        assert_eq!(floor.max_limit, MIN_ACCOUNT_SESSIONS);

        let clamped = AdaptiveAccountState::new(Some(99), None);
        assert_eq!(clamped.max_limit, HARD_MAX_SESSIONS);
    }

    #[tokio::test]
    async fn reserves_interactive_slot_and_signals_sync_worker_yield() {
        let registry = Arc::new(SessionBudgetRegistry::default());
        registry.configure_account("account", Some(4), None);
        // Initial limit is 3 -> sync worker target is 2, reserving 1 interactive slot.
        let p1 = registry.acquire_primary_sync("account").await.unwrap();
        let p2 = registry
            .try_acquire_sync("account")
            .expect("second sync slot");
        assert!(
            registry.try_acquire_sync("account").is_none(),
            "third sync slot must stay reserved for interactive work"
        );

        // First interactive request succeeds immediately without waiting.
        let interactive1 = registry.acquire_interactive("account").await.unwrap();
        assert_eq!(registry.snapshot("account"), (3, 2, 3));

        // Second concurrent interactive request waits AND asks sync workers to yield.
        let reg_clone = Arc::clone(&registry);
        let waiter = tokio::spawn(async move { reg_clone.acquire_interactive("account").await });
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert!(
            registry.should_yield_sync_worker("account"),
            "sync worker must yield when interactive request is waiting"
        );
        drop(p2);
        let interactive2 = tokio::time::timeout(Duration::from_millis(200), waiter)
            .await
            .expect("interactive request unblocked")
            .unwrap()
            .unwrap();
        assert_eq!(registry.snapshot("account"), (3, 1, 3));

        drop(interactive1);
        drop(interactive2);
        drop(p1);
        assert_eq!(registry.snapshot("account"), (0, 0, 3));
    }

    #[tokio::test]
    async fn enforces_global_cap_across_multiple_accounts() {
        let registry = SessionBudgetRegistry::with_global_limit(3);
        let a1 = registry.acquire_primary_sync("a").await.unwrap();
        let b1 = registry.acquire_primary_sync("b").await.unwrap();
        let c1 = registry.acquire_primary_sync("c").await.unwrap();
        assert!(registry.try_acquire_sync("d").is_none());
        drop(c1);
        let d1 = registry.try_acquire_sync("d").expect("slot freed globally");
        drop((a1, b1, d1));
    }
}
