//! Guided/Pro mode and Practice/Real money (SAFETY.md §9.1 and N-8; IPC.md
//! `commands/mode.rs`; UI_SPEC §10.11).
//!
//! - Held in memory behind a `Mutex` and persisted in SQLite `kv` key `mode_state`
//!   (OQ-6, decided: persisted). Pro mode is always Real money.
//! - First run (no row): a brand-new install is Guided + Practice (D-N6). An **existing
//!   install** (user decision L4, 2026-12-10) — any `audit_log` row already present
//!   (every 0.1.x install that ever connected a key has a `key_connected` row, migrated by
//!   0003) — starts in Pro + Real with Pro already unlocked (`proUnlockedAt` = now) and a
//!   `mode_change` audit row "first run: existing install". The decision is persisted at
//!   once, so rows written later by a new install can't flip it on the next start. An
//!   unreadable row is treated as a brand-new install (the restrictive state).
//! - Guided → Pro ([`ModeService::set_pro`]): the **first** unlock needs an accepted plan
//!   and a passed Pro check (`kv` `pro_check_passed_at`), checked here in Rust; once Pro has
//!   been unlocked (`proUnlockedAt` set) only the dialog is needed (user decision
//!   2026-12-10: switch freely). Either way the native "Turn on Pro mode?" dialog, which
//!   names the selected account, must be confirmed. Pro → Guided is one click. Guided
//!   Practice → Real raises the native "Use real money?" dialog; Real → Practice needs
//!   none. Both dialogs re-check after the confirm button that the account they named is
//!   still the selected one.
//! - Every change: live trading is forced off (S-3 force-off path), every preview and
//!   replace token is dropped (`preview-invalidated {reason:'mode_changed'}`), the new
//!   state is persisted, an `audit_log` row (`mode_change`) is written, then
//!   `mode-changed` is emitted, then plan health is recomputed for the new money and
//!   `plan-health` emitted ([`ModeService::set_after_change`]; bounded by
//!   [`HOOK_TIMEOUT`], so a slow network read never holds the mode commands). The safety
//!   side effects run first, so even a failed save leaves live trading off and no token
//!   usable.
//! - The practice-money gate ([`MoneyGate`], SAFETY.md N-9) follows the committed money:
//!   set on load, closed before anything else when switching to Practice, opened only
//!   after a switch to Real is saved. While closed, the safety gate refuses every real
//!   preview, submit, replace, instruction and live-trading turn-on.
//! - Every committed change bumps `epoch` (IPC.md `ModeState.epoch`), so the UI can drop
//!   an older `mode_get` reply that arrives after a newer state.
//! - This service is the single source of truth for the current money: plan health
//!   (`guided/health.rs`) reads [`ModeService::current`], never `kv` `mode_state`.
//! - Asking for a change that is already in effect changes nothing (no dialog, no side
//!   effects) and returns the current state.
//! - Only these commands change the mode: no coach output, tool or event can (N-8).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::db::{self, AuditAction, Db};
use crate::error::AppError;
use crate::safety::audit;
use crate::safety::dialog::ConfirmDialog;
use crate::safety::live::{DialogCopy, LiveTrading, SelectedAccount, account_label};
use crate::safety::money::MoneyGate;
use crate::safety::preview::{InvalidationReason, PreviewStore};
use crate::safety::replace::ReplaceStore;

/// `kv` key of the persisted state (DB_SCHEMA.md 0003).
pub const MODE_STATE_KEY: &str = "mode_state";
/// `kv` key set when the Pro mode check is passed (RFC 3339).
pub const PRO_CHECK_PASSED_KEY: &str = "pro_check_passed_at";

/// N-8 messages (SAFETY.md §9.2, exact).
pub const PLAN_NOT_ACCEPTED_MESSAGE: &str = "Accept your plan first.";
pub const CHECK_NOT_PASSED_MESSAGE: &str = "Pass the Pro mode check first.";
/// `mode_set_money` in Pro mode (IPC.md, exact).
pub const PRACTICE_GUIDED_ONLY_MESSAGE: &str = "Practice is only available in Guided mode.";
/// A second dialog-raising mode request while the first dialog is still open.
pub const ALREADY_ASKING_MESSAGE: &str = "The mode confirmation is already open.";
/// The mode changed (another request) while a mode dialog was open.
pub const CHANGED_WHILE_ASKING_MESSAGE: &str =
    "Your mode changed while the confirmation was open. Try again.";
/// The selected account changed while a mode dialog (which names it) was open.
pub const ACCOUNT_CHANGED_WHILE_ASKING_MESSAGE: &str =
    "The account changed while you were confirming. Your mode didn't change. Try again.";
/// Audit summary of the grandfathered first run (L4).
pub const EXISTING_INSTALL_SUMMARY: &str = "first run: existing install \u{2192} pro/real";

/// Longest wait for the after-change hook (plan health reads the portfolio over the
/// network) before the mode command returns anyway; the hook's result is then dropped
/// and the UI refetches plan health on `mode-changed`.
pub const HOOK_TIMEOUT: Duration = Duration::from_secs(3);

/// The selected account "now", for the re-check after the "Use real money?" dialog.
pub type CurrentAccount<'a> = &'a (dyn Fn() -> Option<i64> + Send + Sync);

/// UI_SPEC §10.11 "Turn on Pro mode".
pub const PRO_TITLE: &str = "Turn on Pro mode?";
/// Before the account sentence ([`pro_dialog_copy`]).
pub const PRO_MESSAGE_START: &str = "Pro mode shows every order type and turns off Guided \
    limits: no checks against your plan, short selling and options allowed where your \
    account permits.";
/// After the account sentence.
pub const PRO_MESSAGE_END: &str =
    "Live trading will be turned off. You can go back to Guided mode with one click.";
pub const PRO_SAFE_LABEL: &str = "Stay in Guided";
pub const PRO_CONFIRM_LABEL: &str = "Turn on Pro mode";

/// UI_SPEC §10.11 "Use real money".
pub const REAL_TITLE: &str = "Use real money?";
pub const REAL_SAFE_LABEL: &str = "Keep practising";
pub const REAL_CONFIRM_LABEL: &str = "Use real money";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Guided,
    Pro,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Money {
    Practice,
    Real,
}

impl Mode {
    fn as_str(self) -> &'static str {
        match self {
            Mode::Guided => "guided",
            Mode::Pro => "pro",
        }
    }
}

impl Money {
    fn as_str(self) -> &'static str {
        match self {
            Money::Practice => "practice",
            Money::Real => "real",
        }
    }
}

/// Why `mode_set_pro` would be refused right now (IPC.md `ModeState.proBlockers`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProBlocker {
    PlanNotAccepted,
    CheckNotPassed,
}

impl ProBlocker {
    fn message(self) -> &'static str {
        match self {
            ProBlocker::PlanNotAccepted => PLAN_NOT_ACCEPTED_MESSAGE,
            ProBlocker::CheckNotPassed => CHECK_NOT_PASSED_MESSAGE,
        }
    }
}

/// IPC.md `ModeState`; also the `mode-changed` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModeState {
    pub mode: Mode,
    /// Always `real` when `mode` is `pro`.
    pub money: Money,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pro_unlocked_at: Option<DateTime<Utc>>,
    pub can_turn_on_pro: bool,
    pub pro_blockers: Vec<ProBlocker>,
    /// Bumped by every committed change in this app run (starts at 0). The UI ignores a
    /// reply whose `epoch` is older than the state it already shows.
    pub epoch: u64,
}

/// What `kv` `mode_state` holds (DB_SCHEMA.md 0003):
/// `{"mode":"guided","money":"practice","lastGuidedMoney":"practice","proUnlockedAt":null}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Persisted {
    pub mode: Mode,
    pub money: Money,
    /// Money to return to on Pro → Guided.
    pub last_guided_money: Money,
    pub pro_unlocked_at: Option<DateTime<Utc>>,
}

impl Persisted {
    /// First run of an existing install (L4): Pro + Real, Pro already unlocked.
    fn existing_install(now: DateTime<Utc>) -> Self {
        Self {
            mode: Mode::Pro,
            money: Money::Real,
            // Going to Guided later starts with practice money (the restrictive default);
            // "Use real money?" is one dialog away.
            last_guided_money: Money::Practice,
            pro_unlocked_at: Some(now),
        }
    }
}

impl Default for Persisted {
    /// First run of a brand-new install: Guided + Practice (D-N6).
    fn default() -> Self {
        Self {
            mode: Mode::Guided,
            money: Money::Practice,
            last_guided_money: Money::Practice,
            pro_unlocked_at: None,
        }
    }
}

impl Persisted {
    /// Reads the stored JSON. Anything unreadable falls back to the first-run state (the
    /// most restrictive one); Pro is always Real.
    fn from_json(raw: &str) -> Self {
        match serde_json::from_str::<Persisted>(raw) {
            Ok(mut p) => {
                if p.mode == Mode::Pro {
                    p.money = Money::Real;
                }
                p
            }
            Err(e) => {
                tracing::warn!(error = %e, "unreadable mode_state; starting in Guided + Practice");
                Self::default()
            }
        }
    }

    fn label(&self) -> String {
        format!("{}/{}", self.mode.as_str(), self.money.as_str())
    }
}

/// Emits `mode-changed`. Must not call back into [`ModeService`].
pub type ModeEmitter = Arc<dyn Fn(&ModeState) + Send + Sync>;

/// Runs after every committed change, after `mode-changed`: recomputes plan health and
/// emits `plan-health` (IPC.md). It may read [`ModeService::current`] but must not change
/// the mode (a commit is still in progress while it runs).
pub type ModeChangedHook =
    Arc<dyn Fn(ModeState) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send + Sync>;

/// Exact copy of the "Turn on Pro mode" dialog (UI_SPEC §10.11; the account sentence is
/// user decision L5, 2026-12-10).
pub fn pro_dialog_copy(account: SelectedAccount) -> DialogCopy {
    DialogCopy {
        title: PRO_TITLE.to_string(),
        message: format!(
            "{PRO_MESSAGE_START} Pro mode uses real money in account {}. {PRO_MESSAGE_END}",
            account_label(account)
        ),
        safe_label: PRO_SAFE_LABEL.to_string(),
        confirm_label: PRO_CONFIRM_LABEL.to_string(),
    }
}

/// Exact copy of the "Use real money" dialog (UI_SPEC §10.11).
pub fn real_money_dialog_copy(account: SelectedAccount) -> DialogCopy {
    DialogCopy {
        title: REAL_TITLE.to_string(),
        message: format!(
            "Trades will go to ClearStreet and use real money from account {}. Guided limits \
             still apply and every order needs its own confirmation.",
            account_label(account)
        ),
        safe_label: REAL_SAFE_LABEL.to_string(),
        confirm_label: REAL_CONFIRM_LABEL.to_string(),
    }
}

struct Inner {
    state: Persisted,
    /// Bumped by every change; a dialog flow refuses to commit if it moved meanwhile.
    epoch: u64,
    /// A mode dialog is open.
    asking: bool,
}

/// The mode state, shared through `AppState`.
pub struct ModeService {
    inner: Mutex<Inner>,
    /// Serialises commits (held across the save, never across a dialog).
    changing: tokio::sync::Mutex<()>,
    db: Arc<Db>,
    live: Arc<LiveTrading>,
    previews: Arc<PreviewStore>,
    replaces: Arc<ReplaceStore>,
    emit: ModeEmitter,
    /// Set once at startup (plan health is built after the mode service, because it
    /// reads the current money from it).
    after_change: OnceLock<ModeChangedHook>,
    /// Drops every paper preview token (the paper engine is built after this service).
    drop_paper_tokens: OnceLock<Arc<dyn Fn() + Send + Sync>>,
    /// Bound on the after-change hook ([`HOOK_TIMEOUT`]; shorter in tests).
    hook_timeout: Duration,
}

/// Clears `asking` when the dialog flow ends, however it ends.
struct AskingGuard<'a>(&'a ModeService);

impl Drop for AskingGuard<'_> {
    fn drop(&mut self) {
        self.0.lock().asking = false;
    }
}

impl ModeService {
    /// Loads the persisted state (blocking SQLite read: call at startup, off the async
    /// runtime). No row → first run: Guided + Practice for a brand-new install, Pro + Real
    /// (unlocked) for an existing one (any `audit_log` row); the decision is saved at once
    /// (a failed save is logged and decided again at the next start).
    pub fn load(
        db: Arc<Db>,
        live: Arc<LiveTrading>,
        previews: Arc<PreviewStore>,
        replaces: Arc<ReplaceStore>,
        emit: ModeEmitter,
    ) -> Result<Self, AppError> {
        // One gate for both halves of the safety gate, or the money check could be
        // skipped on one of them.
        if !Arc::ptr_eq(live.money_gate(), previews.money_gate()) {
            return Err(AppError::bug(
                "live trading and the preview store must share one money gate",
            ));
        }
        let state = match db::kv_get(&db, MODE_STATE_KEY)? {
            Some(raw) => Persisted::from_json(&raw),
            None => Self::first_run(&db, Utc::now())?,
        };
        live.money_gate().set(state.money);
        live.money_gate().set_mode(state.mode);
        Ok(Self {
            inner: Mutex::new(Inner {
                state,
                epoch: 0,
                asking: false,
            }),
            changing: tokio::sync::Mutex::new(()),
            db,
            live,
            previews,
            replaces,
            emit,
            after_change: OnceLock::new(),
            drop_paper_tokens: OnceLock::new(),
            hook_timeout: HOOK_TIMEOUT,
        })
    }

    /// No `mode_state` row yet (L4). "Existing install" = the database already has an
    /// `audit_log` row: every 0.1.x install that connected a key wrote `key_connected`
    /// (rows survive migration 0003), and no mode-aware build writes one before this runs
    /// at startup. The result is persisted right away, so a brand-new install that
    /// connects a key later isn't mistaken for an existing one at the next start.
    fn first_run(db: &Db, now: DateTime<Utc>) -> Result<Persisted, AppError> {
        let existing = db::has_audit_rows(db)?;
        let state = if existing {
            Persisted::existing_install(now)
        } else {
            Persisted::default()
        };
        let saved = serde_json::to_string(&state)
            .map_err(AppError::from)
            .and_then(|json| db::kv_set(db, MODE_STATE_KEY, &json));
        if let Err(e) = saved {
            tracing::warn!(error = %e.message, "couldn't save the first-run mode state");
        }
        if existing {
            tracing::info!("first run of an existing install: Pro mode, already unlocked");
            let entry = audit::entry(
                AuditAction::ModeChange,
                None,
                None,
                vec![],
                EXISTING_INSTALL_SUMMARY.to_string(),
            );
            let res =
                db::audit(db, &entry).and_then(|id| db::audit_outcome(db, id, "ok", None, None));
            if let Err(e) = res {
                tracing::error!(error = %e.message, "couldn't write the first-run audit row");
            }
        }
        Ok(state)
    }

    /// A shorter hook bound, for tests.
    #[cfg(test)]
    fn with_hook_timeout(mut self, timeout: Duration) -> Self {
        self.hook_timeout = timeout;
        self
    }

    fn money_gate(&self) -> &MoneyGate {
        self.live.money_gate()
    }

    /// Installs the after-change hook (plan health). Only the first call takes effect.
    pub fn set_after_change(&self, hook: ModeChangedHook) {
        if self.after_change.set(hook).is_err() {
            tracing::warn!("mode after-change hook already set; ignored");
        }
    }

    /// Installs the paper-token drop run with every change (N2-02, SAFETY.md §9.1). Only
    /// the first call takes effect.
    pub fn set_paper_token_drop(&self, drop: Arc<dyn Fn() + Send + Sync>) {
        if self.drop_paper_tokens.set(drop).is_err() {
            tracing::warn!("paper token drop already set; ignored");
        }
    }

    /// A few plain fields: recover from poisoning rather than wedge the mode.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Current mode and money (for the N-rules, N3).
    pub fn current(&self) -> (Mode, Money) {
        let s = self.lock().state;
        (s.mode, s.money)
    }

    /// Current money and change epoch: a caller that captures this before awaiting and
    /// compares after knows whether the mode changed in between (paper preview, L1).
    pub fn money_and_epoch(&self) -> (Money, u64) {
        let inner = self.lock();
        (inner.state.money, inner.epoch)
    }

    fn snapshot(&self) -> (Persisted, u64) {
        let inner = self.lock();
        (inner.state, inner.epoch)
    }

    /// What stands between the current state and `mode_set_pro`. Only the first unlock
    /// has blockers: once Pro has been unlocked (`proUnlockedAt`), none (user decision
    /// 2026-12-10, switch freely).
    async fn blockers(&self) -> Result<Vec<ProBlocker>, AppError> {
        if self.snapshot().0.pro_unlocked_at.is_some() {
            return Ok(vec![]);
        }
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let mut blockers = vec![];
            if db::get_current_plans(&db)?.accepted.is_none() {
                blockers.push(ProBlocker::PlanNotAccepted);
            }
            if db::kv_get(&db, PRO_CHECK_PASSED_KEY)?.is_none() {
                blockers.push(ProBlocker::CheckNotPassed);
            }
            Ok(blockers)
        })
        .await
        .map_err(AppError::from)?
    }

    fn state_of(p: Persisted, epoch: u64, blockers: Vec<ProBlocker>) -> ModeState {
        ModeState {
            mode: p.mode,
            money: p.money,
            pro_unlocked_at: p.pro_unlocked_at,
            can_turn_on_pro: blockers.is_empty(),
            pro_blockers: blockers,
            epoch,
        }
    }

    /// `mode_get`.
    pub async fn state(&self) -> Result<ModeState, AppError> {
        let blockers = self.blockers().await?;
        let (p, epoch) = self.snapshot();
        Ok(Self::state_of(p, epoch, blockers))
    }

    fn start_asking(&self) -> Result<(AskingGuard<'_>, u64), AppError> {
        let mut inner = self.lock();
        if inner.asking {
            return Err(AppError::blocked(ALREADY_ASKING_MESSAGE));
        }
        inner.asking = true;
        Ok((AskingGuard(self), inner.epoch))
    }

    /// Raises the dialog off the async runtime; on the safe button audits
    /// `dialog_declined` and returns `cancelled_by_user`.
    async fn ask(
        &self,
        dialog: Arc<dyn ConfirmDialog>,
        copy: DialogCopy,
        account_id: Option<i64>,
    ) -> Result<(), AppError> {
        let summary = format!("{} {}", copy.title, copy.safe_label);
        let confirmed = tokio::task::spawn_blocking(move || {
            dialog.confirm(
                &copy.title,
                &copy.message,
                &copy.safe_label,
                &copy.confirm_label,
            )
        })
        .await
        .map_err(AppError::from)?;
        if confirmed {
            return Ok(());
        }
        let entry = audit::entry(
            AuditAction::DialogDeclined,
            account_id,
            None,
            vec![],
            summary,
        );
        audit::record(&self.db, entry, "declined", None).await;
        Err(AppError::cancelled_by_user())
    }

    /// Applies `next` (caller holds `changing`): practice gate closed (if going to
    /// Practice), live trading off, tokens dropped, saved, committed (gate set to the new
    /// money), audited, `mode-changed` emitted — in that order (SAFETY.md §9.1) — then the
    /// after-change hook (plan health recomputed, `plan-health` emitted). The hook runs
    /// under `changing`, so `plan-health` events follow mode changes in order, but at most
    /// for [`HOOK_TIMEOUT`]: a slow portfolio read can't hold the mode commands.
    async fn commit(
        &self,
        next: Persisted,
        account_id: Option<i64>,
    ) -> Result<ModeState, AppError> {
        let before = self.snapshot().0;
        // Safety side effects first: they are safe whatever happens next.
        if next.money == Money::Practice {
            self.money_gate().set(Money::Practice);
        }
        // N3-02: Guided (the N-rules) before the tokens are dropped, Pro only once saved,
        // so a preview that starts during the change never skips the N-rules.
        if next.mode == Mode::Guided {
            self.money_gate().set_mode(Mode::Guided);
        }
        self.live.force_off("mode changed");
        self.previews
            .invalidate_all(InvalidationReason::ModeChanged);
        self.replaces.clear();
        if let Some(drop) = self.drop_paper_tokens.get() {
            drop();
        }
        // The coach's conversations and running answers are dropped by the `mode-changed`
        // emitter (lib.rs); from the new epoch on no older answer is used (coach/chat.rs).
        // Coach proposals are dropped here too once they exist (N4-09; SAFETY.md §9.1).

        let json = serde_json::to_string(&next)?;
        let db = self.db.clone();
        let saved = tokio::task::spawn_blocking(move || db::kv_set(&db, MODE_STATE_KEY, &json))
            .await
            .map_err(AppError::from)
            .and_then(|r| r);
        if let Err(e) = saved {
            // Nothing changed: the gate follows the state still in effect (live trading
            // stays off and the tokens stay dropped).
            self.money_gate().set(before.money);
            self.money_gate().set_mode(before.mode);
            return Err(e);
        }
        let epoch = {
            let mut inner = self.lock();
            inner.state = next;
            inner.epoch = inner.epoch.wrapping_add(1);
            inner.epoch
        };
        self.money_gate().set(next.money);
        self.money_gate().set_mode(next.mode);
        let summary = format!("{} \u{2192} {}", before.label(), next.label());
        tracing::info!(%summary, "mode changed");
        let entry = audit::entry(AuditAction::ModeChange, account_id, None, vec![], summary);
        audit::record(&self.db, entry, "ok", None).await;

        // The change is committed: a failed blockers read must not hide it. Assume both
        // blockers (the restrictive answer; the UI re-reads `mode_get` later).
        let blockers = match self.blockers().await {
            Ok(b) => b,
            Err(e) => {
                tracing::warn!(kind = ?e.kind, error = %e.message, "couldn't read the Pro mode blockers after a mode change");
                vec![ProBlocker::PlanNotAccepted, ProBlocker::CheckNotPassed]
            }
        };
        let state = Self::state_of(next, epoch, blockers);
        (self.emit)(&state);
        if let Some(hook) = self.after_change.get()
            && tokio::time::timeout(self.hook_timeout, hook(state.clone()))
                .await
                .is_err()
        {
            tracing::warn!(
                timeout_ms = u64::try_from(self.hook_timeout.as_millis()).unwrap_or(u64::MAX),
                "plan health after a mode change took too long; skipped"
            );
        }
        Ok(state)
    }

    /// `mode_set_pro` (N-8). The first unlock needs the blockers cleared; after that only
    /// the dialog. The dialog names `account` (the selected account; `not_connected`
    /// without one), which must still be selected after the confirm button.
    pub async fn set_pro(
        &self,
        dialog: Arc<dyn ConfirmDialog>,
        account: Option<SelectedAccount>,
        current_account: CurrentAccount<'_>,
    ) -> Result<ModeState, AppError> {
        if self.current().0 == Mode::Pro {
            return self.state().await;
        }
        if let Some(b) = self.blockers().await?.first() {
            return Err(AppError::blocked(b.message()));
        }
        let account = account.ok_or_else(AppError::not_connected)?;
        let account_id = Some(account.id);
        let (_asking, epoch) = self.start_asking()?;
        self.ask(dialog, pro_dialog_copy(account), account_id)
            .await?;

        let _changing = self.changing.lock().await;
        let (current, now_epoch) = self.snapshot();
        if now_epoch != epoch || current.mode != Mode::Guided {
            return Err(AppError::blocked(CHANGED_WHILE_ASKING_MESSAGE));
        }
        if current_account() != account_id {
            return Err(AppError::blocked(ACCOUNT_CHANGED_WHILE_ASKING_MESSAGE));
        }
        // Re-check after the dialog: nothing may have been undone meanwhile.
        if let Some(b) = self.blockers().await?.first() {
            return Err(AppError::blocked(b.message()));
        }
        let next = Persisted {
            mode: Mode::Pro,
            money: Money::Real,
            last_guided_money: current.money,
            pro_unlocked_at: Some(Utc::now()),
        };
        self.commit(next, account_id).await
    }

    /// `mode_set_guided`: no dialog; money returns to the last Guided money.
    pub async fn set_guided(&self, account_id: Option<i64>) -> Result<ModeState, AppError> {
        let changing = self.changing.lock().await;
        let current = self.snapshot().0;
        if current.mode == Mode::Guided {
            drop(changing);
            return self.state().await;
        }
        let next = Persisted {
            mode: Mode::Guided,
            money: current.last_guided_money,
            ..current
        };
        self.commit(next, account_id).await
    }

    /// `mode_set_money`: Guided only. `real` raises the "Use real money?" dialog (needs a
    /// selected account, which it names, and that account must still be the selected one
    /// after the confirm button: `current_account`); `practice` needs none.
    pub async fn set_money(
        &self,
        money: Money,
        dialog: Arc<dyn ConfirmDialog>,
        account: Option<SelectedAccount>,
        current_account: CurrentAccount<'_>,
    ) -> Result<ModeState, AppError> {
        let account_id = account.map(|a| a.id);
        let current = self.snapshot().0;
        if current.mode == Mode::Pro {
            return Err(AppError::blocked(PRACTICE_GUIDED_ONLY_MESSAGE));
        }
        if current.money == money {
            return self.state().await;
        }
        let asking = match money {
            Money::Practice => None,
            Money::Real => {
                let account = account.ok_or_else(AppError::not_connected)?;
                let (guard, epoch) = self.start_asking()?;
                self.ask(dialog, real_money_dialog_copy(account), account_id)
                    .await?;
                Some((guard, epoch))
            }
        };

        let changing = self.changing.lock().await;
        let (current, now_epoch) = self.snapshot();
        if let Some((_, epoch)) = &asking
            && *epoch != now_epoch
        {
            return Err(AppError::blocked(CHANGED_WHILE_ASKING_MESSAGE));
        }
        // The dialog named an account: real money only if it is still the selected one.
        if money == Money::Real && current_account() != account_id {
            return Err(AppError::blocked(ACCOUNT_CHANGED_WHILE_ASKING_MESSAGE));
        }
        if current.mode == Mode::Pro {
            return Err(AppError::blocked(PRACTICE_GUIDED_ONLY_MESSAGE));
        }
        if current.money == money {
            drop(changing);
            return self.state().await;
        }
        let next = Persisted {
            money,
            last_guided_money: money,
            ..current
        };
        self.commit(next, account_id).await
    }
}

// ---------------------------------------------------------------------------------------
// Pro mode check (static, `resources/pro_check.json`)
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProCheckOption {
    pub id: String,
    pub text: String,
}

/// One question as the UI sees it (no answer).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProCheckQuestion {
    pub id: String,
    pub text: String,
    pub options: Vec<ProCheckOption>,
}

/// `mode_pro_check_questions` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProCheckQuestions {
    pub questions: Vec<ProCheckQuestion>,
}

/// `mode_pro_check_submit` result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProCheckResult {
    pub passed: bool,
    /// Ids of the questions answered wrongly (or not at all), in question order.
    pub wrong: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct FileQuestion {
    id: String,
    text: String,
    options: Vec<ProCheckOption>,
    answer: String,
}

#[derive(Debug, Deserialize)]
struct ProCheckFile {
    questions: Vec<FileQuestion>,
}

const PRO_CHECK_JSON: &str = include_str!("../resources/pro_check.json");

static PRO_CHECK: LazyLock<Result<ProCheckFile, String>> =
    LazyLock::new(|| serde_json::from_str(PRO_CHECK_JSON).map_err(|e| e.to_string()));

fn pro_check() -> Result<&'static ProCheckFile, AppError> {
    PRO_CHECK
        .as_ref()
        .map_err(|e| AppError::bug(format_args!("bad pro_check.json: {e}")))
}

/// `mode_pro_check_questions`: the static set, without answers.
pub fn pro_check_questions() -> Result<ProCheckQuestions, AppError> {
    Ok(ProCheckQuestions {
        questions: pro_check()?
            .questions
            .iter()
            .map(|q| ProCheckQuestion {
                id: q.id.clone(),
                text: q.text.clone(),
                options: q.options.clone(),
            })
            .collect(),
    })
}

/// Grades the answers (question id → option id). Passing = every question right.
pub fn grade_pro_check(answers: &HashMap<String, String>) -> Result<ProCheckResult, AppError> {
    let wrong: Vec<String> = pro_check()?
        .questions
        .iter()
        .filter(|q| answers.get(&q.id) != Some(&q.answer))
        .map(|q| q.id.clone())
        .collect();
    Ok(ProCheckResult {
        passed: wrong.is_empty(),
        wrong,
    })
}

/// `mode_pro_check_submit`: grades and, on a pass, stores `kv` `pro_check_passed_at`.
/// Unlimited tries.
pub async fn pro_check_submit(
    db: &Arc<Db>,
    answers: HashMap<String, String>,
    now: DateTime<Utc>,
) -> Result<ProCheckResult, AppError> {
    let result = grade_pro_check(&answers)?;
    if result.passed {
        let db = db.clone();
        tokio::task::spawn_blocking(move || db::kv_set(&db, PRO_CHECK_PASSED_KEY, &db::ts(now)))
            .await
            .map_err(AppError::from)??;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{PlanSource, accept_plan_version, save_plan_draft};
    use crate::error::ErrorKind;
    use crate::safety::dialog::fake::FakeDialog;
    use crate::safety::live::LiveTrading;
    use crate::safety::live::test_support::{MARGIN, turn_on};
    use crate::safety::preview::PreviewInvalidated;

    const REAL_MESSAGE: &str = "Trades will go to ClearStreet and use real money from account \
        Margin \u{2022}\u{2022}\u{2022}\u{2022}9816. Guided limits still apply and every order \
        needs its own confirmation.";
    /// UI_SPEC §10.11 "Turn on Pro mode" for [`MARGIN`] (L5 account sentence).
    const PRO_DIALOG_MESSAGE: &str = "Pro mode shows every order type and turns off Guided \
        limits: no checks against your plan, short selling and options allowed where your \
        account permits. Pro mode uses real money in account Margin \
        \u{2022}\u{2022}\u{2022}\u{2022}9816. Live trading will be turned off. You can go \
        back to Guided mode with one click.";

    /// Everything the service emitted or audited through its collaborators, in order.
    #[derive(Default)]
    struct Log(Mutex<Vec<String>>);
    impl Log {
        fn push(&self, s: String) {
            self.0.lock().expect("lock").push(s);
        }
        fn all(&self) -> Vec<String> {
            self.0.lock().expect("lock").clone()
        }
    }

    struct H {
        db: Arc<Db>,
        live: Arc<LiveTrading>,
        previews: Arc<PreviewStore>,
        replaces: Arc<ReplaceStore>,
        mode: Arc<ModeService>,
        log: Arc<Log>,
        invalidated: Arc<Mutex<Vec<PreviewInvalidated>>>,
        modes: Arc<Mutex<Vec<ModeState>>>,
    }

    fn harness_with(db: Arc<Db>) -> H {
        harness_full(db, HOOK_TIMEOUT)
    }

    fn harness_full(db: Arc<Db>, hook_timeout: Duration) -> H {
        let log = Arc::new(Log::default());
        let (l1, l2, l3, l4) = (log.clone(), log.clone(), log.clone(), log.clone());
        // Closed until the service loads the persisted money (as in `lib.rs`).
        let gate = Arc::new(MoneyGate::closed());
        let live = Arc::new(LiveTrading::new(
            Arc::new(move |on| l1.push(format!("live-trading-changed:{on}"))),
            Arc::new(move |entry, _| l2.push(format!("audit:{}", entry.action.as_str()))),
            gate.clone(),
        ));
        let invalidated = Arc::new(Mutex::new(vec![]));
        let inv = invalidated.clone();
        let previews = Arc::new(PreviewStore::new(
            Arc::new(move |e: &PreviewInvalidated| {
                l3.push(format!(
                    "preview-invalidated:{}",
                    serde_json::to_value(e.reason).expect("json")
                ));
                inv.lock().expect("lock").push(e.clone());
            }),
            gate,
        ));
        let replaces = Arc::new(ReplaceStore::new());
        let modes = Arc::new(Mutex::new(vec![]));
        let m = modes.clone();
        let mode = Arc::new(
            ModeService::load(
                db.clone(),
                live.clone(),
                previews.clone(),
                replaces.clone(),
                Arc::new(move |s: &ModeState| {
                    l4.push(format!("mode-changed:{:?}/{:?}", s.mode, s.money));
                    m.lock().expect("lock").push(s.clone());
                }),
            )
            .expect("load")
            .with_hook_timeout(hook_timeout),
        );
        H {
            db,
            live,
            previews,
            replaces,
            mode,
            log,
            invalidated,
            modes,
        }
    }

    fn harness() -> H {
        harness_with(Arc::new(Db::open_in_memory().expect("db")))
    }

    /// The selected account "now" for `set_money`: the account the dialogs name.
    fn selected() -> Option<i64> {
        Some(MARGIN.id)
    }

    fn accept_plan(db: &Db) {
        let draft = save_plan_draft(db, "{}", PlanSource::Template, Utc::now()).expect("draft");
        accept_plan_version(db, draft.version, draft.created_at, Utc::now()).expect("accept");
    }

    fn pass_check(db: &Db) {
        db::kv_set(db, PRO_CHECK_PASSED_KEY, &db::ts(Utc::now())).expect("kv");
    }

    fn unlockable() -> H {
        let h = harness();
        accept_plan(&h.db);
        pass_check(&h.db);
        h
    }

    fn dialog(answers: impl IntoIterator<Item = bool>) -> Arc<FakeDialog> {
        Arc::new(FakeDialog::answers(answers))
    }

    fn shown(d: &FakeDialog) -> Vec<(String, String)> {
        d.shown.lock().expect("lock").clone()
    }

    fn mode_rows(db: &Db) -> Vec<(String, Option<String>)> {
        db::audit_rows(db)
    }

    #[tokio::test]
    async fn n8_first_run_is_guided_practice() {
        let h = harness();
        let s = h.mode.state().await.expect("state");
        assert_eq!((s.mode, s.money), (Mode::Guided, Money::Practice));
        assert!(!s.can_turn_on_pro);
        assert_eq!(
            s.pro_blockers,
            vec![ProBlocker::PlanNotAccepted, ProBlocker::CheckNotPassed]
        );
        assert_eq!(s.pro_unlocked_at, None);
        assert_eq!(
            serde_json::to_value(&s).expect("json"),
            serde_json::json!({
                "mode": "guided",
                "money": "practice",
                "canTurnOnPro": false,
                "proBlockers": ["plan_not_accepted", "check_not_passed"],
                "epoch": 0,
            })
        );
        // An unreadable stored state is treated as a first run too.
        let db = Arc::new(Db::open_in_memory().expect("db"));
        db::kv_set(&db, MODE_STATE_KEY, "{\"mode\":\"turbo\"}").expect("kv");
        let h = harness_with(db);
        assert_eq!(h.mode.current(), (Mode::Guided, Money::Practice));
    }

    #[tokio::test]
    async fn n8_set_pro_requires_accepted_plan() {
        let h = harness();
        pass_check(&h.db);
        let d = dialog([true]);
        let err = h
            .mode
            .set_pro(d.clone(), Some(MARGIN), &selected)
            .await
            .expect_err("blocked");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, "Accept your plan first.");
        assert!(shown(&d).is_empty(), "no dialog");
        assert_eq!(h.mode.current().0, Mode::Guided);
        assert!(h.modes.lock().expect("lock").is_empty());
    }

    #[tokio::test]
    async fn n8_set_pro_requires_knowledge_check() {
        let h = harness();
        accept_plan(&h.db);
        let d = dialog([true]);
        let err = h
            .mode
            .set_pro(d.clone(), Some(MARGIN), &selected)
            .await
            .expect_err("blocked");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, "Pass the Pro mode check first.");
        assert!(shown(&d).is_empty(), "no dialog");
        assert_eq!(h.mode.current().0, Mode::Guided);

        let s = h.mode.state().await.expect("state");
        assert_eq!(s.pro_blockers, vec![ProBlocker::CheckNotPassed]);
        // Passing the check unblocks it.
        let all_right: HashMap<String, String> = pro_check()
            .expect("file")
            .questions
            .iter()
            .map(|q| (q.id.clone(), q.answer.clone()))
            .collect();
        let res = pro_check_submit(&h.db, all_right, Utc::now())
            .await
            .expect("submit");
        assert!(res.passed);
        assert!(h.mode.state().await.expect("state").can_turn_on_pro);
    }

    #[tokio::test]
    async fn n8_set_pro_requires_dialog_confirm() {
        let h = unlockable();
        let d = dialog([true]);
        let s = h
            .mode
            .set_pro(d.clone(), Some(MARGIN), &selected)
            .await
            .expect("pro");
        assert_eq!((s.mode, s.money), (Mode::Pro, Money::Real));
        assert!(s.pro_unlocked_at.is_some());
        assert!(s.can_turn_on_pro);
        assert_eq!(
            shown(&d),
            vec![(PRO_TITLE.to_string(), PRO_DIALOG_MESSAGE.to_string())]
        );
        assert_eq!(h.mode.current(), (Mode::Pro, Money::Real));
        assert_eq!(h.modes.lock().expect("lock").clone(), vec![s]);
        assert_eq!(
            mode_rows(&h.db),
            vec![("mode_change".to_string(), Some("ok".to_string()))]
        );
        // Already Pro: no second dialog, no side effects.
        let d = dialog([]);
        h.mode
            .set_pro(d.clone(), Some(MARGIN), &selected)
            .await
            .expect("still pro");
        assert!(shown(&d).is_empty());
        assert_eq!(h.modes.lock().expect("lock").len(), 1);
    }

    #[tokio::test]
    async fn n8_set_pro_safe_button_keeps_guided() {
        let h = unlockable();
        // Guided Real, so live trading can be on (never with practice money, N-9).
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        turn_on(&h.live).await;
        let token = h.previews.insert(MARGIN.id, vec![]).token.clone();
        let before = h.log.all();
        let modes_before = h.modes.lock().expect("lock").len();
        let d = dialog([false]);
        let err = h
            .mode
            .set_pro(d.clone(), Some(MARGIN), &selected)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert_eq!(shown(&d).len(), 1);
        assert_eq!(h.mode.current(), (Mode::Guided, Money::Real));
        // Nothing changed: no event, live trading and the token untouched.
        assert_eq!(h.modes.lock().expect("lock").len(), modes_before);
        assert_eq!(h.log.all(), before);
        assert!(h.live.is_on());
        assert_eq!(h.previews.len(), 1, "{token} kept");
        assert_eq!(
            mode_rows(&h.db).last().cloned(),
            Some(("dialog_declined".to_string(), Some("declined".to_string())))
        );
    }

    #[tokio::test]
    async fn n8_set_guided_needs_no_dialog() {
        let h = unlockable();
        // Guided Real → Pro → Guided returns to Real.
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        h.mode
            .set_pro(dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("pro");
        let s = h.mode.set_guided(None).await.expect("guided");
        assert_eq!((s.mode, s.money), (Mode::Guided, Money::Real));
        assert!(s.pro_unlocked_at.is_some(), "last unlock kept");

        // Guided Practice → Pro → Guided returns to Practice. No dialog is raised (the
        // service takes none).
        let h = unlockable();
        h.mode
            .set_pro(dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("pro");
        let s = h.mode.set_guided(None).await.expect("guided");
        assert_eq!((s.mode, s.money), (Mode::Guided, Money::Practice));
        assert_eq!(h.modes.lock().expect("lock").len(), 2);
        // Already Guided: no-op.
        h.mode.set_guided(None).await.expect("no-op");
        assert_eq!(h.modes.lock().expect("lock").len(), 2);
    }

    #[tokio::test]
    async fn n8_money_real_requires_dialog() {
        let h = harness();
        // Needs a selected account (the dialog names it).
        let d = dialog([true]);
        let err = h
            .mode
            .set_money(Money::Real, d.clone(), None, &selected)
            .await
            .expect_err("not connected");
        assert_eq!(err.kind, ErrorKind::NotConnected);
        assert!(shown(&d).is_empty());

        // Safe button: stays Practice.
        let d = dialog([false]);
        let err = h
            .mode
            .set_money(Money::Real, d.clone(), Some(MARGIN), &selected)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert_eq!(h.mode.current().1, Money::Practice);
        assert!(h.modes.lock().expect("lock").is_empty());

        // Confirm: Real, exact copy.
        let d = dialog([true]);
        let s = h
            .mode
            .set_money(Money::Real, d.clone(), Some(MARGIN), &selected)
            .await
            .expect("real");
        assert_eq!((s.mode, s.money), (Mode::Guided, Money::Real));
        assert_eq!(
            shown(&d),
            vec![(REAL_TITLE.to_string(), REAL_MESSAGE.to_string())]
        );

        // Real → Practice: no dialog.
        let d = dialog([]);
        let s = h
            .mode
            .set_money(Money::Practice, d.clone(), None, &selected)
            .await
            .expect("practice");
        assert_eq!(s.money, Money::Practice);
        assert!(shown(&d).is_empty());

        // Pro mode: money can't be chosen.
        let h = unlockable();
        h.mode
            .set_pro(dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("pro");
        for money in [Money::Practice, Money::Real] {
            let err = h
                .mode
                .set_money(money, dialog([true]), Some(MARGIN), &selected)
                .await
                .expect_err("pro");
            assert_eq!(err.kind, ErrorKind::Blocked);
            assert_eq!(err.message, "Practice is only available in Guided mode.");
        }
        assert_eq!(h.mode.current(), (Mode::Pro, Money::Real));
    }

    #[tokio::test]
    async fn n8_mode_change_drops_paper_tokens() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let h = unlockable();
        let drops = Arc::new(AtomicUsize::new(0));
        let d = drops.clone();
        h.mode.set_paper_token_drop(Arc::new(move || {
            d.fetch_add(1, Ordering::SeqCst);
        }));
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        assert_eq!(drops.load(Ordering::SeqCst), 1);
        h.mode
            .set_money(Money::Practice, dialog([]), Some(MARGIN), &selected)
            .await
            .expect("practice");
        assert_eq!(drops.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn n8_mode_change_turns_live_off_and_drops_tokens() {
        let h = unlockable();
        // Guided Real first: live trading can't be on with practice money (N-9).
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        turn_on(&h.live).await;
        let batch = h.previews.insert(MARGIN.id, vec![]);
        let generation = h.previews.begin_preview().expect("generation");
        let start = h.log.all().len();
        let modes_before = h.modes.lock().expect("lock").len();

        let s = h
            .mode
            .set_pro(dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("pro");

        assert!(!h.live.is_on());
        assert!(h.previews.is_empty());
        assert!(h.replaces.is_empty());
        // A preview (or replace preview) in flight can't store its token afterwards.
        assert!(h.previews.require_current(generation).is_err());
        assert_eq!(
            h.invalidated.lock().expect("lock").clone(),
            vec![PreviewInvalidated {
                token: batch.token.clone(),
                reason: InvalidationReason::ModeChanged,
            }]
        );
        assert_eq!(
            serde_json::to_value(&h.invalidated.lock().expect("lock")[0]).expect("json"),
            serde_json::json!({ "token": batch.token, "reason": "mode_changed" })
        );
        // Order: live off (+ its audit row), tokens dropped, then mode-changed.
        assert_eq!(
            h.log.all()[start..].to_vec(),
            vec![
                "live-trading-changed:false".to_string(),
                "audit:live_off".to_string(),
                "preview-invalidated:\"mode_changed\"".to_string(),
                "mode-changed:Pro/Real".to_string(),
            ]
        );
        assert_eq!(
            mode_rows(&h.db),
            vec![("mode_change".to_string(), Some("ok".to_string())); 2]
        );
        assert_eq!(
            h.modes.lock().expect("lock")[modes_before..].to_vec(),
            vec![s]
        );

        // Each further change does the same (live trading already off: no extra event).
        turn_on(&h.live).await;
        h.mode.set_guided(None).await.expect("guided real");
        assert!(!h.live.is_on());
        turn_on(&h.live).await;
        h.mode
            .set_money(Money::Practice, dialog([]), None, &selected)
            .await
            .expect("practice");
        assert!(!h.live.is_on());
        assert_eq!(
            mode_rows(&h.db)
                .iter()
                .filter(|r| r.0 == "mode_change")
                .count(),
            4
        );
    }

    /// Wires plan health to the mode service the way `lib.rs` does: money read from
    /// [`ModeService::current`], recomputed and "emitted" by the after-change hook.
    fn with_plan_health(h: &H) -> Arc<crate::testing::fake_api::FakeApi> {
        use crate::guided::health::HealthService;
        let api = Arc::new(crate::testing::fake_api::FakeApi::new());
        let money_mode = Arc::downgrade(&h.mode);
        let health = Arc::new(HealthService::new(
            h.db.clone(),
            api.clone(),
            Arc::new(crate::learn::BroadFunds::new()),
            Arc::new(move || {
                money_mode
                    .upgrade()
                    .map_or(Money::Practice, |m| m.current().1)
            }),
            Arc::new(|| None),
            // No selected account: real money can't read a portfolio → `unknown`.
            Arc::new(|| None),
        ));
        let log = h.log.clone();
        h.mode.set_after_change(Arc::new(move |_state| {
            let (health, log) = (health.clone(), log.clone());
            Box::pin(async move {
                if let Some(p) = health.after_mode_change(Utc::now()).await {
                    let v = serde_json::to_value(&p).expect("json");
                    log.push(format!("plan-health:{}/{}", v["money"], v["status"]));
                }
            })
        }));
        api
    }

    fn accept_valid_plan(db: &Db) {
        use crate::guided::plan::{
            self, GuidedLimits, PlanInput, PlanInputSource, ReviewEvery, TargetMix,
        };
        let input = PlanInput {
            title: "My plan".into(),
            summary: String::new(),
            target_mix: TargetMix {
                core_pct: "60".into(),
                companies_pct: "30".into(),
                cash_pct: "10".into(),
            },
            limits: GuidedLimits::default(),
            review_every: ReviewEvery::Quarter,
            wont_do: vec![],
            source: PlanInputSource::User,
        };
        let draft = plan::save_draft(db, &input, Utc::now()).expect("draft");
        plan::accept(db, draft.version, &draft.created_at, Utc::now()).expect("accept");
    }

    #[tokio::test]
    async fn mode_change_recomputes_plan_health_after_mode_changed() {
        let h = harness();
        let api = with_plan_health(&h);
        let start = h.log.all().len();

        // No plan: Practice → Real gives `no_plan` for real money, after mode-changed and
        // after every N-8 safety side effect (live trading is off with practice money).
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        assert_eq!(
            h.log.all()[start..].to_vec(),
            vec![
                "mode-changed:Guided/Real".to_string(),
                "plan-health:\"real\"/\"no_plan\"".to_string(),
            ]
        );

        // With an accepted plan: Pro (real, portfolio unreadable → unknown), then back to
        // Guided Practice (no paper engine yet → unknown).
        accept_valid_plan(&h.db);
        pass_check(&h.db);
        h.mode
            .set_money(Money::Practice, dialog([]), None, &selected)
            .await
            .expect("practice");
        let start = h.log.all().len();
        h.mode
            .set_pro(dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("pro");
        h.mode.set_guided(None).await.expect("guided");
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        h.mode
            .set_money(Money::Practice, dialog([]), None, &selected)
            .await
            .expect("practice");
        let events: Vec<String> = h.log.all()[start..]
            .iter()
            .filter(|e| e.starts_with("mode-changed") || e.starts_with("plan-health"))
            .cloned()
            .collect();
        assert_eq!(
            events,
            [
                "mode-changed:Pro/Real",
                "plan-health:\"real\"/\"unknown\"",
                // set_guided returns to the last Guided money (practice).
                "mode-changed:Guided/Practice",
                "plan-health:\"practice\"/\"unknown\"",
                "mode-changed:Guided/Real",
                "plan-health:\"real\"/\"unknown\"",
                "mode-changed:Guided/Practice",
                "plan-health:\"practice\"/\"unknown\"",
            ]
            .map(String::from)
        );

        // A request already in effect changes nothing: no plan-health either.
        let before = h.log.all().len();
        h.mode
            .set_money(Money::Practice, dialog([]), None, &selected)
            .await
            .expect("no-op");
        assert_eq!(h.log.all().len(), before);
        // Read-only and no account selected: nothing was asked of ClearStreet.
        assert!(api.calls().is_empty());
    }

    #[tokio::test]
    async fn n8_mode_persists_across_restart() {
        let h = unlockable();
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        let s = h
            .mode
            .set_pro(dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("pro");
        let raw = db::kv_get(&h.db, MODE_STATE_KEY)
            .expect("kv")
            .expect("stored");
        let stored: serde_json::Value = serde_json::from_str(&raw).expect("json");
        assert_eq!(stored["mode"], "pro");
        assert_eq!(stored["money"], "real");
        assert_eq!(stored["lastGuidedMoney"], "real");
        assert!(stored["proUnlockedAt"].is_string());

        // "Restart": a new service (and live switch) over the same database.
        let h2 = harness_with(h.db.clone());
        let s2 = h2.mode.state().await.expect("state");
        // The epoch counts changes in one run; everything else survived.
        assert_eq!((s.epoch, s2.epoch), (2, 0));
        assert_eq!(ModeState { epoch: 0, ..s }, s2);
        assert!(!h2.live.is_on(), "live trading still starts off (S-3)");
        let back = h2.mode.set_guided(None).await.expect("guided");
        assert_eq!(back.money, Money::Real, "last Guided money survived");

        // The first-run default shape matches DB_SCHEMA.md.
        assert_eq!(
            serde_json::to_value(Persisted::default()).expect("json"),
            serde_json::json!({
                "mode": "guided", "money": "practice",
                "lastGuidedMoney": "practice", "proUnlockedAt": null
            })
        );
    }

    #[tokio::test]
    async fn mode_set_money_practice_to_practice_is_a_no_op() {
        let h = harness();
        let token = h.previews.insert(MARGIN.id, vec![]).token.clone();
        h.mode
            .set_money(Money::Practice, dialog([]), None, &selected)
            .await
            .expect("no-op");
        assert_eq!(h.previews.len(), 1, "{token} kept: no side effects");
        assert!(h.modes.lock().expect("lock").is_empty());
        assert!(mode_rows(&h.db).is_empty());
    }

    fn practice_blocked(r: Result<impl std::fmt::Debug, AppError>) {
        let err = r.expect_err("practice money blocks it");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, crate::safety::money::PRACTICE_MONEY_MESSAGE);
    }

    #[tokio::test]
    async fn n9_mode_service_drives_the_practice_gate() {
        use crate::safety::live::set_live_trading;
        // First run (Guided Practice): the safety gate refuses real previews, token use,
        // `require_on*` and turning live trading on (no dialog is even raised).
        let h = unlockable();
        h.live
            .observe_session(&crate::safety::live::test_support::connected(MARGIN.id));
        practice_blocked(h.previews.begin_preview());
        practice_blocked(h.live.require_on_for(MARGIN.id));
        let d = dialog([true]);
        practice_blocked(set_live_trading(&h.live, d.clone(), Some(MARGIN), true).await);
        assert!(shown(&d).is_empty());
        assert!(!h.live.is_on());

        // Guided Real opens it (Guided + Real is not blocked).
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        assert!(h.previews.begin_preview().is_ok());
        turn_on(&h.live).await;
        assert!(h.live.require_on_for(MARGIN.id).is_ok());
        // Pro stays open; back to Guided returns to Real (open).
        h.mode
            .set_pro(dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("pro");
        assert!(h.previews.begin_preview().is_ok());
        h.mode.set_guided(None).await.expect("guided");
        assert!(h.previews.begin_preview().is_ok());
        // Practice closes it again.
        h.mode
            .set_money(Money::Practice, dialog([]), None, &selected)
            .await
            .expect("practice");
        practice_blocked(h.previews.begin_preview());

        // A restart loads the gate from the persisted money.
        let h2 = harness_with(h.db.clone());
        practice_blocked(h2.previews.begin_preview());
        h2.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        let h3 = harness_with(h.db.clone());
        assert!(h3.previews.begin_preview().is_ok());
    }

    /// N3-02: the mode service drives the gate's mode (the N-rules read it there): Guided
    /// at first run, Pro after `mode_set_pro`, Guided again after `mode_set_guided`, and
    /// the persisted mode after a restart.
    #[tokio::test]
    async fn mode_service_drives_the_guided_gate() {
        let h = unlockable();
        let gate = h.previews.money_gate().clone();
        assert!(gate.is_guided(), "first run: Guided");
        h.mode
            .set_pro(dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("pro");
        assert!(!gate.is_guided());
        assert!(!h.live.money_gate().is_guided(), "one shared gate");
        let h2 = harness_with(h.db.clone());
        assert!(!h2.previews.money_gate().is_guided(), "restart keeps Pro");
        h.mode.set_guided(None).await.expect("guided");
        assert!(gate.is_guided());
        let h3 = harness_with(h.db.clone());
        assert!(h3.previews.money_gate().is_guided(), "restart keeps Guided");
    }

    #[tokio::test]
    async fn n9_load_refuses_two_different_gates() {
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let live = Arc::new(LiveTrading::new(
            Arc::new(|_| {}),
            Arc::new(|_, _| {}),
            Arc::new(MoneyGate::closed()),
        ));
        let previews = Arc::new(PreviewStore::new(
            Arc::new(|_| {}),
            Arc::new(MoneyGate::closed()),
        ));
        let res = ModeService::load(
            db,
            live,
            previews,
            Arc::new(ReplaceStore::new()),
            Arc::new(|_| {}),
        );
        assert!(res.is_err());
    }

    #[tokio::test]
    async fn n8_existing_install_starts_pro_unlocked() {
        // An install that used 0.1.x: audit rows, no `mode_state`.
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let entry = audit::entry(
            AuditAction::KeyConnected,
            Some(MARGIN.id),
            None,
            vec![],
            "key".into(),
        );
        db::audit(&db, &entry).expect("audit");
        let h = harness_with(db);
        assert_eq!(h.mode.current(), (Mode::Pro, Money::Real));
        let s = h.mode.state().await.expect("state");
        assert!(s.pro_unlocked_at.is_some());
        assert!(s.can_turn_on_pro);
        assert!(s.pro_blockers.is_empty());
        // Real money: the gate is open.
        assert!(h.previews.begin_preview().is_ok());
        // Persisted at once, with an audit row saying why.
        let raw = db::kv_get(&h.db, MODE_STATE_KEY)
            .expect("kv")
            .expect("stored");
        let stored: serde_json::Value = serde_json::from_str(&raw).expect("json");
        assert_eq!(stored["mode"], "pro");
        assert_eq!(stored["lastGuidedMoney"], "practice");
        assert_eq!(
            mode_rows(&h.db).last().cloned(),
            Some(("mode_change".to_string(), Some("ok".to_string())))
        );
        // Back to Guided (practice) and to Pro again: only the dialog, no plan or check.
        h.mode.set_guided(None).await.expect("guided");
        let d = dialog([true]);
        h.mode
            .set_pro(d.clone(), Some(MARGIN), &selected)
            .await
            .expect("pro");
        assert_eq!(shown(&d).len(), 1);
    }

    #[tokio::test]
    async fn n8_brand_new_install_stays_guided_practice_after_later_activity() {
        let h = harness();
        assert_eq!(h.mode.current(), (Mode::Guided, Money::Practice));
        // The first-run decision is saved right away...
        assert!(db::kv_get(&h.db, MODE_STATE_KEY).expect("kv").is_some());
        // ...so connecting a key later (an audit row) doesn't turn the next start into an
        // "existing install".
        let entry = audit::entry(AuditAction::KeyConnected, None, None, vec![], "k".into());
        db::audit(&h.db, &entry).expect("audit");
        let h2 = harness_with(h.db.clone());
        assert_eq!(h2.mode.current(), (Mode::Guided, Money::Practice));
        assert!(mode_rows(&h2.db).iter().all(|r| r.0 != "mode_change"));
    }

    #[tokio::test]
    async fn n8_set_pro_after_unlock_needs_only_dialog() {
        // Unlocked before (proUnlockedAt set), now Guided; no accepted plan, no check.
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let stored = Persisted {
            mode: Mode::Guided,
            money: Money::Practice,
            last_guided_money: Money::Practice,
            pro_unlocked_at: Some(Utc::now()),
        };
        db::kv_set(
            &db,
            MODE_STATE_KEY,
            &serde_json::to_string(&stored).expect("json"),
        )
        .expect("kv");
        let h = harness_with(db);
        let s = h.mode.state().await.expect("state");
        assert!(s.can_turn_on_pro);
        assert!(s.pro_blockers.is_empty());
        // The safe button still keeps Guided.
        let err = h
            .mode
            .set_pro(dialog([false]), Some(MARGIN), &selected)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        let d = dialog([true]);
        let s = h
            .mode
            .set_pro(d.clone(), Some(MARGIN), &selected)
            .await
            .expect("pro");
        assert_eq!((s.mode, s.money), (Mode::Pro, Money::Real));
        assert_eq!(
            shown(&d),
            vec![(PRO_TITLE.to_string(), PRO_DIALOG_MESSAGE.to_string())]
        );
    }

    #[tokio::test]
    async fn n8_set_pro_needs_a_selected_account() {
        let h = unlockable();
        let d = dialog([true]);
        let err = h
            .mode
            .set_pro(d.clone(), None, &selected)
            .await
            .expect_err("no account");
        assert_eq!(err.kind, ErrorKind::NotConnected);
        assert!(shown(&d).is_empty());
        assert_eq!(h.mode.current().0, Mode::Guided);
    }

    #[tokio::test]
    async fn mode_account_switch_during_a_mode_dialog_is_refused() {
        let h = unlockable();
        let other = || Some(22070);
        let err = h
            .mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &other)
            .await
            .expect_err("account changed");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, ACCOUNT_CHANGED_WHILE_ASKING_MESSAGE);
        assert_eq!(h.mode.current(), (Mode::Guided, Money::Practice));
        practice_blocked(h.previews.begin_preview());
        let err = h
            .mode
            .set_pro(dialog([true]), Some(MARGIN), &other)
            .await
            .expect_err("account changed");
        assert_eq!(err.message, ACCOUNT_CHANGED_WHILE_ASKING_MESSAGE);
        assert_eq!(h.mode.current().0, Mode::Guided);
        assert!(h.modes.lock().expect("lock").is_empty());
    }

    #[tokio::test]
    async fn mode_committed_change_survives_a_failed_blockers_read() {
        let h = harness();
        let ran = Arc::new(Mutex::new(0));
        let r = ran.clone();
        h.mode.set_after_change(Arc::new(move |_| {
            *r.lock().expect("lock") += 1;
            Box::pin(async {})
        }));
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        // The blockers can't be read any more (Real → Practice reads them only after the
        // commit).
        h.db.execute_batch_for_test("DROP TABLE plan_versions;")
            .expect("sql");
        let s = h
            .mode
            .set_money(Money::Practice, dialog([]), None, &selected)
            .await
            .expect("the change is reported");
        assert_eq!(s.money, Money::Practice);
        assert_eq!(
            s.pro_blockers,
            vec![ProBlocker::PlanNotAccepted, ProBlocker::CheckNotPassed]
        );
        assert!(!s.can_turn_on_pro);
        assert_eq!(h.modes.lock().expect("lock").last(), Some(&s));
        assert_eq!(*ran.lock().expect("lock"), 2, "hook ran for both changes");
    }

    #[tokio::test]
    async fn mode_slow_after_change_hook_does_not_hold_the_commands() {
        let h = harness_full(
            Arc::new(Db::open_in_memory().expect("db")),
            Duration::from_millis(50),
        );
        let log = h.log.clone();
        h.mode.set_after_change(Arc::new(move |_| {
            let log = log.clone();
            Box::pin(async move {
                // A portfolio read that never answers.
                std::future::pending::<()>().await;
                log.push("plan-health:late".into());
            })
        }));
        let started = std::time::Instant::now();
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        h.mode
            .set_money(Money::Practice, dialog([]), None, &selected)
            .await
            .expect("practice");
        assert!(started.elapsed() < Duration::from_secs(2));
        let all = h.log.all();
        assert_eq!(
            all.iter().filter(|e| e.starts_with("mode-changed")).count(),
            2
        );
        assert!(!all.iter().any(|e| e == "plan-health:late"), "dropped");
        assert_eq!(HOOK_TIMEOUT, Duration::from_secs(3));
    }

    #[tokio::test]
    async fn mode_epoch_increases_with_every_change() {
        let h = unlockable();
        assert_eq!(h.mode.state().await.expect("state").epoch, 0);
        let s1 = h
            .mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("real");
        let s2 = h
            .mode
            .set_pro(dialog([true]), Some(MARGIN), &selected)
            .await
            .expect("pro");
        assert_eq!((s1.epoch, s2.epoch), (1, 2));
        // A no-op doesn't bump it; `mode_get` reports the latest.
        h.mode
            .set_pro(dialog([]), Some(MARGIN), &selected)
            .await
            .expect("no-op");
        assert_eq!(h.mode.state().await.expect("state").epoch, 2);
        assert_eq!(
            serde_json::to_value(&s2).expect("json")["epoch"],
            serde_json::json!(2)
        );
    }

    /// Never answers until told to.
    struct Gate(Mutex<std::sync::mpsc::Receiver<bool>>);
    impl ConfirmDialog for Gate {
        fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
            self.0.lock().expect("lock").recv().unwrap_or(false)
        }
    }

    #[tokio::test]
    async fn mode_one_dialog_at_a_time_and_change_during_dialog_refused() {
        let h = Arc::new(unlockable());
        let (tx, rx) = std::sync::mpsc::channel();
        let first = {
            let h = h.clone();
            let gate: Arc<dyn ConfirmDialog> = Arc::new(Gate(Mutex::new(rx)));
            tokio::spawn(async move {
                h.mode
                    .set_money(Money::Real, gate, Some(MARGIN), &selected)
                    .await
            })
        };
        while !h.mode.lock().asking {
            tokio::task::yield_now().await;
        }
        let err = h
            .mode
            .set_pro(dialog([true]), Some(MARGIN), &selected)
            .await
            .expect_err("second dialog refused");
        assert_eq!(err.message, ALREADY_ASKING_MESSAGE);
        // Another change commits while the dialog is open (simulated by bumping the epoch,
        // as every commit does).
        h.mode.lock().epoch += 1;
        tx.send(true).expect("answer");
        let res = first.await.expect("join");
        let err = res.expect_err("changed meanwhile");
        assert_eq!(err.message, CHANGED_WHILE_ASKING_MESSAGE);
        assert_eq!(h.mode.current().1, Money::Practice);
        assert!(!h.mode.lock().asking, "guard cleared");
    }

    #[test]
    fn mode_dialog_copy_is_exact() {
        let pro = pro_dialog_copy(MARGIN);
        assert_eq!(pro.title, "Turn on Pro mode?");
        assert_eq!(pro.message, PRO_DIALOG_MESSAGE);
        // Unknown subtype: just the masked number.
        let other = pro_dialog_copy(SelectedAccount {
            id: 22070,
            subtype: None,
        });
        assert!(
            other
                .message
                .contains("real money in account \u{2022}\u{2022}\u{2022}\u{2022}2070. Live"),
            "{}",
            other.message
        );
        assert_eq!(pro.safe_label, "Stay in Guided");
        assert_eq!(pro.confirm_label, "Turn on Pro mode");
        let real = real_money_dialog_copy(MARGIN);
        assert_eq!(real.title, "Use real money?");
        assert_eq!(real.message, REAL_MESSAGE);
        assert_eq!(real.safe_label, "Keep practising");
        assert_eq!(real.confirm_label, "Use real money");
    }

    #[test]
    fn mode_pro_check_file_is_well_formed() {
        let file = pro_check().expect("parses");
        assert_eq!(file.questions.len(), 5, "UI_SPEC §10.11: five questions");
        let mut ids = std::collections::BTreeSet::new();
        for q in &file.questions {
            assert!(ids.insert(q.id.clone()), "duplicate id {}", q.id);
            assert!(q.options.len() >= 2, "{}", q.id);
            assert!(
                q.options.iter().any(|o| o.id == q.answer),
                "{}: answer is one of the options",
                q.id
            );
        }
        // The UI never sees the answers.
        let json = serde_json::to_string(&pro_check_questions().expect("questions")).expect("json");
        assert!(!json.contains("answer"), "{json}");
    }

    #[tokio::test]
    async fn mode_pro_check_submit_grades_and_stores_pass() {
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let res = pro_check_submit(&db, HashMap::new(), Utc::now())
            .await
            .expect("submit");
        assert!(!res.passed);
        assert_eq!(res.wrong.len(), 5);
        assert_eq!(db::kv_get(&db, PRO_CHECK_PASSED_KEY).expect("kv"), None);

        let mut answers: HashMap<String, String> = pro_check()
            .expect("file")
            .questions
            .iter()
            .map(|q| (q.id.clone(), q.answer.clone()))
            .collect();
        answers.insert("margin".into(), "c".into());
        let res = pro_check_submit(&db, answers.clone(), Utc::now())
            .await
            .expect("submit");
        assert_eq!(
            res,
            ProCheckResult {
                passed: false,
                wrong: vec!["margin".into()]
            }
        );
        assert_eq!(
            serde_json::to_value(&res).expect("json"),
            serde_json::json!({ "passed": false, "wrong": ["margin"] })
        );

        answers.insert("margin".into(), "a".into());
        let now = Utc::now();
        let res = pro_check_submit(&db, answers, now).await.expect("submit");
        assert!(res.passed);
        assert_eq!(
            db::kv_get(&db, PRO_CHECK_PASSED_KEY).expect("kv"),
            Some(db::ts(now))
        );
    }
}
