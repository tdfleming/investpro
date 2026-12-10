//! Guided/Pro mode and Practice/Real money (SAFETY.md §9.1 and N-8; IPC.md
//! `commands/mode.rs`; UI_SPEC §10.11).
//!
//! - Held in memory behind a `Mutex` and persisted in SQLite `kv` key `mode_state`
//!   (OQ-6, decided: persisted). First run (no row, or an unreadable one) is Guided +
//!   Practice (D-N6). Pro mode is always Real money.
//! - Guided → Pro ([`ModeService::set_pro`]) needs an accepted plan and a passed Pro check
//!   (`kv` `pro_check_passed_at`), checked here in Rust, then the native "Turn on Pro mode?"
//!   dialog confirmed. Pro → Guided is one click. Guided Practice → Real raises the native
//!   "Use real money?" dialog; Real → Practice needs none.
//! - Every change: live trading is forced off (S-3 force-off path), every preview and
//!   replace token is dropped (`preview-invalidated {reason:'mode_changed'}`), the new
//!   state is persisted, an `audit_log` row (`mode_change`) is written, then
//!   `mode-changed` is emitted, then plan health is recomputed for the new money and
//!   `plan-health` emitted ([`ModeService::set_after_change`]). The safety side effects
//!   run first, so even a failed save leaves live trading off and no token usable.
//! - This service is the single source of truth for the current money: plan health
//!   (`guided/health.rs`) reads [`ModeService::current`], never `kv` `mode_state`.
//! - Asking for a change that is already in effect changes nothing (no dialog, no side
//!   effects) and returns the current state.
//! - Only these commands change the mode: no coach output, tool or event can (N-8).

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::db::{self, AuditAction, Db};
use crate::error::AppError;
use crate::safety::audit;
use crate::safety::dialog::ConfirmDialog;
use crate::safety::live::{DialogCopy, LiveTrading, SelectedAccount, account_label};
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

/// UI_SPEC §10.11 "Turn on Pro mode".
pub const PRO_TITLE: &str = "Turn on Pro mode?";
pub const PRO_MESSAGE: &str = "Pro mode shows every order type and turns off Guided limits: \
    no checks against your plan, short selling and options allowed where your account \
    permits. Live trading will be turned off. You can go back to Guided mode with one click.";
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

impl Default for Persisted {
    /// First run: Guided + Practice (D-N6).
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

/// Exact copy of the "Turn on Pro mode" dialog (UI_SPEC §10.11).
pub fn pro_dialog_copy() -> DialogCopy {
    DialogCopy {
        title: PRO_TITLE.to_string(),
        message: PRO_MESSAGE.to_string(),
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
    /// runtime). No row → first run (Guided + Practice).
    pub fn load(
        db: Arc<Db>,
        live: Arc<LiveTrading>,
        previews: Arc<PreviewStore>,
        replaces: Arc<ReplaceStore>,
        emit: ModeEmitter,
    ) -> Result<Self, AppError> {
        let state = db::kv_get(&db, MODE_STATE_KEY)?
            .map(|raw| Persisted::from_json(&raw))
            .unwrap_or_default();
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
        })
    }

    /// Installs the after-change hook (plan health). Only the first call takes effect.
    pub fn set_after_change(&self, hook: ModeChangedHook) {
        if self.after_change.set(hook).is_err() {
            tracing::warn!("mode after-change hook already set; ignored");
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

    fn snapshot(&self) -> (Persisted, u64) {
        let inner = self.lock();
        (inner.state, inner.epoch)
    }

    async fn blockers(&self) -> Result<Vec<ProBlocker>, AppError> {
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

    fn state_of(p: Persisted, blockers: Vec<ProBlocker>) -> ModeState {
        ModeState {
            mode: p.mode,
            money: p.money,
            pro_unlocked_at: p.pro_unlocked_at,
            can_turn_on_pro: blockers.is_empty(),
            pro_blockers: blockers,
        }
    }

    /// `mode_get`.
    pub async fn state(&self) -> Result<ModeState, AppError> {
        let blockers = self.blockers().await?;
        Ok(Self::state_of(self.snapshot().0, blockers))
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

    /// Applies `next` (caller holds `changing`): live trading off, tokens dropped, saved,
    /// committed, audited, `mode-changed` emitted — in that order (SAFETY.md §9.1) — then
    /// the after-change hook (plan health recomputed, `plan-health` emitted). The hook
    /// runs under `changing`, so `plan-health` events follow mode changes in order.
    async fn commit(
        &self,
        next: Persisted,
        account_id: Option<i64>,
    ) -> Result<ModeState, AppError> {
        let before = self.snapshot().0;
        // Safety side effects first: they are safe whatever happens next.
        self.live.force_off("mode changed");
        self.previews
            .invalidate_all(InvalidationReason::ModeChanged);
        self.replaces.clear();
        // Paper preview tokens and coach proposals are dropped here too once they exist
        // (N2, N4; SAFETY.md §9.1).

        let json = serde_json::to_string(&next)?;
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || db::kv_set(&db, MODE_STATE_KEY, &json))
            .await
            .map_err(AppError::from)??;
        {
            let mut inner = self.lock();
            inner.state = next;
            inner.epoch = inner.epoch.wrapping_add(1);
        }
        let summary = format!("{} \u{2192} {}", before.label(), next.label());
        tracing::info!(%summary, "mode changed");
        let entry = audit::entry(AuditAction::ModeChange, account_id, None, vec![], summary);
        audit::record(&self.db, entry, "ok", None).await;

        let state = Self::state_of(next, self.blockers().await?);
        (self.emit)(&state);
        if let Some(hook) = self.after_change.get() {
            hook(state.clone()).await;
        }
        Ok(state)
    }

    /// `mode_set_pro` (N-8). `account_id` is only recorded in the audit rows.
    pub async fn set_pro(
        &self,
        dialog: Arc<dyn ConfirmDialog>,
        account_id: Option<i64>,
    ) -> Result<ModeState, AppError> {
        if self.current().0 == Mode::Pro {
            return self.state().await;
        }
        if let Some(b) = self.blockers().await?.first() {
            return Err(AppError::blocked(b.message()));
        }
        let (_asking, epoch) = self.start_asking()?;
        self.ask(dialog, pro_dialog_copy(), account_id).await?;

        let _changing = self.changing.lock().await;
        let (current, now_epoch) = self.snapshot();
        if now_epoch != epoch || current.mode != Mode::Guided {
            return Err(AppError::blocked(CHANGED_WHILE_ASKING_MESSAGE));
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
    /// selected account, which it names); `practice` needs none.
    pub async fn set_money(
        &self,
        money: Money,
        dialog: Arc<dyn ConfirmDialog>,
        account: Option<SelectedAccount>,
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
        let log = Arc::new(Log::default());
        let (l1, l2, l3, l4) = (log.clone(), log.clone(), log.clone(), log.clone());
        let live = Arc::new(LiveTrading::new(
            Arc::new(move |on| l1.push(format!("live-trading-changed:{on}"))),
            Arc::new(move |entry, _| l2.push(format!("audit:{}", entry.action.as_str()))),
        ));
        let invalidated = Arc::new(Mutex::new(vec![]));
        let inv = invalidated.clone();
        let previews = Arc::new(PreviewStore::new(Arc::new(
            move |e: &PreviewInvalidated| {
                l3.push(format!(
                    "preview-invalidated:{}",
                    serde_json::to_value(e.reason).expect("json")
                ));
                inv.lock().expect("lock").push(e.clone());
            },
        )));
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
            .expect("load"),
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

    fn accept_plan(db: &Db) {
        let draft = save_plan_draft(db, "{}", PlanSource::Template, Utc::now()).expect("draft");
        accept_plan_version(db, draft.version, Utc::now()).expect("accept");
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
        let err = h.mode.set_pro(d.clone(), None).await.expect_err("blocked");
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
        let err = h.mode.set_pro(d.clone(), None).await.expect_err("blocked");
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
            .set_pro(d.clone(), Some(MARGIN.id))
            .await
            .expect("pro");
        assert_eq!((s.mode, s.money), (Mode::Pro, Money::Real));
        assert!(s.pro_unlocked_at.is_some());
        assert!(s.can_turn_on_pro);
        assert_eq!(
            shown(&d),
            vec![(PRO_TITLE.to_string(), PRO_MESSAGE.to_string())]
        );
        assert_eq!(h.mode.current(), (Mode::Pro, Money::Real));
        assert_eq!(h.modes.lock().expect("lock").clone(), vec![s]);
        assert_eq!(
            mode_rows(&h.db),
            vec![("mode_change".to_string(), Some("ok".to_string()))]
        );
        // Already Pro: no second dialog, no side effects.
        let d = dialog([]);
        h.mode.set_pro(d.clone(), None).await.expect("still pro");
        assert!(shown(&d).is_empty());
        assert_eq!(h.modes.lock().expect("lock").len(), 1);
    }

    #[tokio::test]
    async fn n8_set_pro_safe_button_keeps_guided() {
        let h = unlockable();
        turn_on(&h.live).await;
        let token = h.previews.insert(MARGIN.id, vec![]).token.clone();
        let before = h.log.all();
        let d = dialog([false]);
        let err = h
            .mode
            .set_pro(d.clone(), Some(MARGIN.id))
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert_eq!(shown(&d).len(), 1);
        assert_eq!(h.mode.current(), (Mode::Guided, Money::Practice));
        // Nothing changed: no event, live trading and the token untouched.
        assert!(h.modes.lock().expect("lock").is_empty());
        assert_eq!(h.log.all(), before);
        assert!(h.live.is_on());
        assert_eq!(h.previews.len(), 1, "{token} kept");
        assert_eq!(
            mode_rows(&h.db),
            vec![("dialog_declined".to_string(), Some("declined".to_string()))]
        );
    }

    #[tokio::test]
    async fn n8_set_guided_needs_no_dialog() {
        let h = unlockable();
        // Guided Real → Pro → Guided returns to Real.
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN))
            .await
            .expect("real");
        h.mode.set_pro(dialog([true]), None).await.expect("pro");
        let s = h.mode.set_guided(None).await.expect("guided");
        assert_eq!((s.mode, s.money), (Mode::Guided, Money::Real));
        assert!(s.pro_unlocked_at.is_some(), "last unlock kept");

        // Guided Practice → Pro → Guided returns to Practice. No dialog is raised (the
        // service takes none).
        let h = unlockable();
        h.mode.set_pro(dialog([true]), None).await.expect("pro");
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
            .set_money(Money::Real, d.clone(), None)
            .await
            .expect_err("not connected");
        assert_eq!(err.kind, ErrorKind::NotConnected);
        assert!(shown(&d).is_empty());

        // Safe button: stays Practice.
        let d = dialog([false]);
        let err = h
            .mode
            .set_money(Money::Real, d.clone(), Some(MARGIN))
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert_eq!(h.mode.current().1, Money::Practice);
        assert!(h.modes.lock().expect("lock").is_empty());

        // Confirm: Real, exact copy.
        let d = dialog([true]);
        let s = h
            .mode
            .set_money(Money::Real, d.clone(), Some(MARGIN))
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
            .set_money(Money::Practice, d.clone(), None)
            .await
            .expect("practice");
        assert_eq!(s.money, Money::Practice);
        assert!(shown(&d).is_empty());

        // Pro mode: money can't be chosen.
        let h = unlockable();
        h.mode.set_pro(dialog([true]), None).await.expect("pro");
        for money in [Money::Practice, Money::Real] {
            let err = h
                .mode
                .set_money(money, dialog([true]), Some(MARGIN))
                .await
                .expect_err("pro");
            assert_eq!(err.kind, ErrorKind::Blocked);
            assert_eq!(err.message, "Practice is only available in Guided mode.");
        }
        assert_eq!(h.mode.current(), (Mode::Pro, Money::Real));
    }

    #[tokio::test]
    async fn n8_mode_change_turns_live_off_and_drops_tokens() {
        let h = unlockable();
        turn_on(&h.live).await;
        let batch = h.previews.insert(MARGIN.id, vec![]);
        let generation = h.previews.begin_preview().expect("generation");
        let start = h.log.all().len();

        let s = h
            .mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN))
            .await
            .expect("real");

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
                "mode-changed:Guided/Real".to_string(),
            ]
        );
        assert_eq!(
            mode_rows(&h.db),
            vec![("mode_change".to_string(), Some("ok".to_string()))]
        );
        assert_eq!(h.modes.lock().expect("lock").clone(), vec![s]);

        // Each further change does the same (live trading already off: no extra event).
        turn_on(&h.live).await;
        h.mode.set_pro(dialog([true]), None).await.expect("pro");
        assert!(!h.live.is_on());
        turn_on(&h.live).await;
        h.mode.set_guided(None).await.expect("guided");
        assert!(!h.live.is_on());
        assert_eq!(
            mode_rows(&h.db)
                .iter()
                .filter(|r| r.0 == "mode_change")
                .count(),
            3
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
        plan::accept(db, draft.version, Utc::now()).expect("accept");
    }

    #[tokio::test]
    async fn mode_change_recomputes_plan_health_after_mode_changed() {
        let h = harness();
        let api = with_plan_health(&h);
        turn_on(&h.live).await;
        let start = h.log.all().len();

        // No plan: Practice → Real gives `no_plan` for real money, after mode-changed and
        // after every N-8 safety side effect.
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN))
            .await
            .expect("real");
        assert_eq!(
            h.log.all()[start..].to_vec(),
            vec![
                "live-trading-changed:false".to_string(),
                "audit:live_off".to_string(),
                "mode-changed:Guided/Real".to_string(),
                "plan-health:\"real\"/\"no_plan\"".to_string(),
            ]
        );

        // With an accepted plan: Pro (real, portfolio unreadable → unknown), then back to
        // Guided Practice (no paper engine yet → unknown).
        accept_valid_plan(&h.db);
        pass_check(&h.db);
        h.mode
            .set_money(Money::Practice, dialog([]), None)
            .await
            .expect("practice");
        let start = h.log.all().len();
        h.mode.set_pro(dialog([true]), None).await.expect("pro");
        h.mode.set_guided(None).await.expect("guided");
        h.mode
            .set_money(Money::Real, dialog([true]), Some(MARGIN))
            .await
            .expect("real");
        h.mode
            .set_money(Money::Practice, dialog([]), None)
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
            .set_money(Money::Practice, dialog([]), None)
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
            .set_money(Money::Real, dialog([true]), Some(MARGIN))
            .await
            .expect("real");
        let s = h.mode.set_pro(dialog([true]), None).await.expect("pro");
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
        assert_eq!(s2, s);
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
        turn_on(&h.live).await;
        h.mode
            .set_money(Money::Practice, dialog([]), None)
            .await
            .expect("no-op");
        assert!(h.live.is_on());
        assert!(h.modes.lock().expect("lock").is_empty());
        assert!(mode_rows(&h.db).is_empty());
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
            tokio::spawn(async move { h.mode.set_money(Money::Real, gate, Some(MARGIN)).await })
        };
        while !h.mode.lock().asking {
            tokio::task::yield_now().await;
        }
        let err = h
            .mode
            .set_pro(dialog([true]), None)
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
        let pro = pro_dialog_copy();
        assert_eq!(pro.title, "Turn on Pro mode?");
        assert_eq!(
            pro.message,
            "Pro mode shows every order type and turns off Guided limits: no checks against \
             your plan, short selling and options allowed where your account permits. Live \
             trading will be turned off. You can go back to Guided mode with one click."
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
