//! Live trading switch (SAFETY.md S-2, S-3, §7; IPC.md `commands/live.rs`).
//!
//! - Off at every start; held in memory only (an `AtomicBool`), never persisted (S-3).
//! - Turning it on needs the native "Turn on live trading?" dialog returning the confirm
//!   button ([`set_live_trading`]). The safe button, Escape, closing the dialog or any
//!   failure leaves it off.
//! - It is bound to the account that was selected when the user confirmed. Any session
//!   change away from that (401/expired, key removed, key file locked, account switch)
//!   forces it off ([`LiveTrading::observe_session`], called from
//!   `session::apply_state_effects`; [`LiveTrading::force_off`] from the 401 hook).
//! - Gated actions (P3-06 submit, option instructions) call [`LiveTrading::require_on_for`]
//!   (or [`LiveTrading::require_on`]) before raising their own dialog. Cancels don't (S-2).
//! - Practice money (N-9, [`MoneyGate`]): it can't be turned on, and every `require_on*`
//!   is `blocked` with the practice message, also in the prechecks right before a send.
//!
//! Every change emits `live-trading-changed {on}` through the emitter and writes an
//! `audit_log` row (`live_on`, `live_off`, `dialog_declined`) through the audit sink.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::Utc;
use serde::Serialize;

use crate::clearstreet::models::AccountSubtype;
use crate::db::{AuditAction, AuditEntry};
use crate::error::AppError;
use crate::safety::dialog::ConfirmDialog;
use crate::safety::money::MoneyGate;
use crate::session::SessionState;

/// Emits `live-trading-changed` with the new value. Must not call back into
/// [`LiveTrading`] (it runs while the switch's lock is held, which keeps events in order).
pub type LiveEmitter = Arc<dyn Fn(bool) + Send + Sync>;

/// Writes one `audit_log` row and its outcome (`"ok"` or `"declined"`). Must not block
/// (the app's sink hands the insert to `spawn_blocking`) and must not call back into
/// [`LiveTrading`].
pub type LiveAuditSink = Arc<dyn Fn(AuditEntry, &'static str) + Send + Sync>;

/// Payload of the `live-trading-changed` event: `{ on: boolean }` (IPC.md § Events).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LiveTradingChanged {
    pub on: bool,
}

/// UI_SPEC §6.3 "Turn on live trading" dialog.
pub const TURN_ON_TITLE: &str = "Turn on live trading?";
pub const TURN_ON_SAFE_LABEL: &str = "Keep off";
pub const TURN_ON_CONFIRM_LABEL: &str = "Turn on";

/// SAFETY.md §4 step 1: what a gated action returns while live trading is off.
pub const LIVE_OFF_MESSAGE: &str = "Turn on live trading to submit.";
/// The selected account changed (or the session ended) while the dialog was open.
pub const SESSION_CHANGED_MESSAGE: &str =
    "The account or connection changed while you were confirming. Live trading is still off.";
/// A second `set_live_trading(true)` while the first dialog is still open.
pub const ALREADY_ASKING_MESSAGE: &str = "The live trading confirmation is already open.";
/// A pasted API key is being validated: no live trading, previews or order changes until
/// it is accepted (or rejected).
pub const KEY_CHECK_MESSAGE: &str = "Checking your new API key\u{2026}";
/// Live trading was switched or forced off (e.g. the window was hidden to the tray) while
/// the turn-on dialog was open.
pub const FORCED_OFF_MESSAGE: &str = "Live trading was switched off while the confirmation was open (for example, the window was hidden). Turn it on again.";

/// The account the dialog names: the selected account id and its subtype when known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectedAccount {
    pub id: i64,
    pub subtype: Option<AccountSubtype>,
}

/// Title, message, safe label, confirm label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogCopy {
    pub title: String,
    pub message: String,
    pub safe_label: String,
    pub confirm_label: String,
}

/// `Margin ••••9816` / `Cash ••••9816`, or just `••••9816` when the subtype is unknown
/// (same masking as `fmtAccount` in `src/lib/format.ts`).
pub fn account_label(account: SelectedAccount) -> String {
    let digits = account.id.to_string();
    let tail: String = {
        let chars: Vec<char> = digits.chars().collect();
        chars[chars.len().saturating_sub(4)..].iter().collect()
    };
    let masked = format!("\u{2022}\u{2022}\u{2022}\u{2022}{tail}");
    match account.subtype {
        Some(AccountSubtype::Margin) => format!("Margin {masked}"),
        Some(AccountSubtype::Cash) => format!("Cash {masked}"),
        Some(AccountSubtype::Other) | None => masked,
    }
}

/// Exact copy of the "Turn on live trading" dialog (UI_SPEC §6.3).
pub fn turn_on_dialog_copy(account: SelectedAccount) -> DialogCopy {
    DialogCopy {
        title: TURN_ON_TITLE.to_string(),
        message: format!(
            "Orders and option instructions will go to ClearStreet and use real money. \
             Account {}. Every order still needs its own confirmation. You can turn this \
             off at any time from the top bar.",
            account_label(account)
        ),
        safe_label: TURN_ON_SAFE_LABEL.to_string(),
        confirm_label: TURN_ON_CONFIRM_LABEL.to_string(),
    }
}

#[derive(Debug, Default)]
struct Inner {
    /// Account live trading was turned on for; `Some` exactly when `on` is true.
    on_for: Option<i64>,
    /// Selected account of the last `Connected` session state seen; `None` otherwise.
    session_account: Option<i64>,
    /// A turn-on dialog is open.
    asking: bool,
    /// A pasted key is being validated ([`LiveTrading::begin_key_check`]).
    key_check: bool,
    /// Incremented by every key check, so a turn-on dialog that was open while a key was
    /// pasted (and validated) can't turn live trading back on afterwards.
    key_epoch: u64,
    /// Incremented by every switch-off or force-off (even when already off: hide to tray,
    /// 401, lock, account switch, the user's "off"), so a turn-on dialog open across one
    /// can't turn live trading on afterwards (e.g. Windows/Linux, where the dialog isn't
    /// modal to a window that was just hidden).
    off_epoch: u64,
}

/// What `start_asking` saw; `turn_on` refuses if either changed while the dialog was open.
#[derive(Debug, Clone, Copy)]
struct AskEpochs {
    key: u64,
    off: u64,
}

/// The in-memory live trading switch, shared through `AppState`.
pub struct LiveTrading {
    on: AtomicBool,
    inner: Mutex<Inner>,
    emit: LiveEmitter,
    audit: LiveAuditSink,
    /// Practice money (N-9): live trading can't be turned on and every `require_on*` is
    /// `blocked` while closed. Shared with the [`PreviewStore`](super::preview::PreviewStore).
    money: Arc<MoneyGate>,
}

impl LiveTrading {
    /// Always starts off (S-3). There is deliberately no way to construct it "on".
    pub fn new(emit: LiveEmitter, audit: LiveAuditSink, money: Arc<MoneyGate>) -> Self {
        Self {
            on: AtomicBool::new(false),
            inner: Mutex::new(Inner::default()),
            emit,
            audit,
            money,
        }
    }

    /// The practice-money gate this switch checks (set by the mode service).
    pub fn money_gate(&self) -> &Arc<MoneyGate> {
        &self.money
    }

    /// The state is a few plain fields, so a panic elsewhere can't leave it inconsistent:
    /// recover from poisoning rather than wedge the switch.
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::SeqCst)
    }

    /// The account live trading is on for, or `None` when off.
    pub fn account(&self) -> Option<i64> {
        self.lock().on_for
    }

    /// `Ok` when live trading is on, else `blocked` "Turn on live trading to submit." With
    /// practice money it is always `blocked` with the practice message (N-9), checked first.
    pub fn require_on(&self) -> Result<(), AppError> {
        self.money.require_real()?;
        if self.is_on() {
            Ok(())
        } else {
            Err(AppError::blocked(LIVE_OFF_MESSAGE))
        }
    }

    /// Like [`Self::require_on`], and also requires it to be on for `account_id` (the
    /// account the gated action targets).
    pub fn require_on_for(&self, account_id: i64) -> Result<(), AppError> {
        self.money.require_real()?;
        if self.lock().on_for == Some(account_id) {
            Ok(())
        } else {
            Err(AppError::blocked(LIVE_OFF_MESSAGE))
        }
    }

    /// Called on every session state change (from `session::apply_state_effects`):
    /// remembers the selected account and forces live trading off when the session is no
    /// longer connected or a different account is selected (SAFETY.md §7).
    pub fn observe_session(&self, state: &SessionState) {
        let mut inner = self.lock();
        let reason = match state {
            SessionState::Connected {
                selected_account_id,
                ..
            } => {
                inner.session_account = Some(*selected_account_id);
                match inner.on_for {
                    Some(on_for) if on_for != *selected_account_id => Some("account switched"),
                    _ => None,
                }
            }
            SessionState::NoKey => {
                inner.session_account = None;
                Some("key removed")
            }
            SessionState::Locked => {
                inner.session_account = None;
                Some("key file locked")
            }
            SessionState::NeedsPassphrase => {
                inner.session_account = None;
                Some("key not saved yet")
            }
            SessionState::Expired => {
                inner.session_account = None;
                Some("key expired or revoked")
            }
        };
        if let Some(reason) = reason {
            self.switch_off(&mut inner, reason, false);
        }
    }

    /// Forces live trading off (e.g. on a 401). Emits and audits only if it was on.
    pub fn force_off(&self, reason: &str) {
        let mut inner = self.lock();
        self.switch_off(&mut inner, reason, false);
    }

    /// The user turned it off (`set_live_trading(false)`): no dialog. Always emits so the
    /// UI resyncs; audits `live_off` only if it was on. Returns the new value (`false`).
    pub fn turn_off(&self) -> bool {
        let mut inner = self.lock();
        self.switch_off(&mut inner, "turned off by the user", true);
        false
    }

    fn switch_off(&self, inner: &mut Inner, reason: &str, always_emit: bool) {
        inner.off_epoch = inner.off_epoch.wrapping_add(1);
        let was_on_for = inner.on_for.take();
        self.on.store(false, Ordering::SeqCst);
        if was_on_for.is_some() || always_emit {
            (self.emit)(false);
        }
        if let Some(account_id) = was_on_for {
            tracing::info!(account_id, reason, "live trading off");
            (self.audit)(
                audit_entry(
                    AuditAction::LiveOff,
                    Some(account_id),
                    format!("Live trading off: {reason}"),
                ),
                "ok",
            );
        }
    }

    /// A pasted API key is being validated (SAFETY.md §7): forces live trading off and
    /// refuses to turn it on (`blocked` "Checking your new API key…") until the returned
    /// guard is dropped. A turn-on dialog open across a key paste can't turn it on either.
    pub fn begin_key_check(&self) -> KeyCheckGuard<'_> {
        let mut inner = self.lock();
        inner.key_check = true;
        inner.key_epoch = inner.key_epoch.wrapping_add(1);
        self.switch_off(&mut inner, "API key replaced", false);
        KeyCheckGuard(self)
    }

    /// True while a pasted key is being validated.
    pub fn key_check_in_progress(&self) -> bool {
        self.lock().key_check
    }

    /// After the confirm button: turns on for `account_id` unless the session moved on
    /// (or a key was pasted) while the dialog was open.
    fn turn_on(&self, account_id: i64, epochs: AskEpochs) -> Result<bool, AppError> {
        let mut inner = self.lock();
        // Money switched to Practice while the dialog was open (N-9).
        self.money.require_real()?;
        if inner.key_check {
            return Err(AppError::blocked(KEY_CHECK_MESSAGE));
        }
        if inner.key_epoch != epochs.key || inner.session_account != Some(account_id) {
            return Err(AppError::blocked(SESSION_CHANGED_MESSAGE));
        }
        if inner.off_epoch != epochs.off {
            return Err(AppError::blocked(FORCED_OFF_MESSAGE));
        }
        if inner.on_for == Some(account_id) {
            return Ok(true);
        }
        inner.on_for = Some(account_id);
        self.on.store(true, Ordering::SeqCst);
        (self.emit)(true);
        tracing::info!(account_id, "live trading on");
        (self.audit)(
            audit_entry(
                AuditAction::LiveOn,
                Some(account_id),
                "Live trading on".to_string(),
            ),
            "ok",
        );
        Ok(true)
    }

    /// Returns the guard and the current epochs (checked again by `turn_on`).
    fn start_asking(&self) -> Result<(AskingGuard<'_>, AskEpochs), AppError> {
        self.money.require_real()?;
        let mut inner = self.lock();
        if inner.key_check {
            return Err(AppError::blocked(KEY_CHECK_MESSAGE));
        }
        if inner.asking {
            return Err(AppError::blocked(ALREADY_ASKING_MESSAGE));
        }
        inner.asking = true;
        let epochs = AskEpochs {
            key: inner.key_epoch,
            off: inner.off_epoch,
        };
        Ok((AskingGuard(self), epochs))
    }
}

/// Ends a key check ([`LiveTrading::begin_key_check`]) when dropped. Live trading stays
/// off: the user turns it on again with the dialog.
pub struct KeyCheckGuard<'a>(&'a LiveTrading);

impl Drop for KeyCheckGuard<'_> {
    fn drop(&mut self) {
        self.0.lock().key_check = false;
    }
}

/// Clears `asking` when the dialog flow ends, however it ends.
struct AskingGuard<'a>(&'a LiveTrading);

impl Drop for AskingGuard<'_> {
    fn drop(&mut self) {
        self.0.lock().asking = false;
    }
}

fn audit_entry(action: AuditAction, account_id: Option<i64>, summary: String) -> AuditEntry {
    AuditEntry {
        at: Utc::now(),
        account_id,
        action,
        token: None,
        client_ids: vec![],
        summary: Some(summary),
    }
}

/// Service behind `set_live_trading` (SAFETY.md §7, IPC.md).
///
/// - `on == false`: turns off, no dialog, returns `false`.
/// - `on == true` and already on: returns `true`, no dialog.
/// - `on == true`: needs a selected account (`not_connected` otherwise), raises the native
///   dialog; only the confirm button turns it on (returns `true`). The safe button,
///   Escape or closing the dialog → `cancelled_by_user`, still off. If the session changed
///   while the dialog was open → `blocked`, still off.
pub async fn set_live_trading(
    live: &LiveTrading,
    dialog: Arc<dyn ConfirmDialog>,
    account: Option<SelectedAccount>,
    on: bool,
) -> Result<bool, AppError> {
    if !on {
        return Ok(live.turn_off());
    }
    // Practice money: never on (N-9), not even "already on".
    live.money.require_real()?;
    if live.is_on() {
        return Ok(true);
    }
    let account = account.ok_or_else(AppError::not_connected)?;
    let (_asking, epochs) = live.start_asking()?;
    let copy = turn_on_dialog_copy(account);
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
    if !confirmed {
        (live.audit)(
            audit_entry(
                AuditAction::DialogDeclined,
                Some(account.id),
                format!("{TURN_ON_TITLE} {TURN_ON_SAFE_LABEL}"),
            ),
            "declined",
        );
        return Err(AppError::cancelled_by_user());
    }
    live.turn_on(account.id, epochs)
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// Records what a [`LiveTrading`] emitted and audited.
    #[derive(Default)]
    pub struct Recorder {
        pub emitted: Mutex<Vec<bool>>,
        pub audited: Mutex<Vec<(AuditAction, Option<i64>, &'static str)>>,
    }

    impl Recorder {
        pub fn emitted(&self) -> Vec<bool> {
            self.emitted.lock().expect("lock").clone()
        }
        pub fn actions(&self) -> Vec<AuditAction> {
            self.audited
                .lock()
                .expect("lock")
                .iter()
                .map(|a| a.0)
                .collect()
        }
    }

    pub fn live() -> (Arc<LiveTrading>, Arc<Recorder>) {
        let rec = Arc::new(Recorder::default());
        let e = rec.clone();
        let a = rec.clone();
        let live = Arc::new(LiveTrading::new(
            Arc::new(move |on| e.emitted.lock().expect("lock").push(on)),
            Arc::new(move |entry, outcome| {
                a.audited
                    .lock()
                    .expect("lock")
                    .push((entry.action, entry.account_id, outcome))
            }),
            // Real money: the S-tests exercise the gate as Pro / Guided Real.
            Arc::new(MoneyGate::open()),
        ));
        (live, rec)
    }

    pub fn connected(account_id: i64) -> SessionState {
        SessionState::Connected {
            host: "localhost:4011".into(),
            build: "mock".into(),
            account_ids: vec![19816, 22070],
            selected_account_id: account_id,
            key_expires_at: None,
        }
    }

    pub const MARGIN: SelectedAccount = SelectedAccount {
        id: 19816,
        subtype: Some(AccountSubtype::Margin),
    };

    /// Turns live trading on for [`MARGIN`] through the real flow (confirm pressed).
    pub async fn turn_on(live: &LiveTrading) {
        live.observe_session(&connected(MARGIN.id));
        let dialog = Arc::new(crate::safety::dialog::fake::FakeDialog::answers([true]));
        let on = set_live_trading(live, dialog, Some(MARGIN), true)
            .await
            .expect("turned on");
        assert!(on);
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::*;
    use super::*;
    use crate::error::ErrorKind;
    use crate::safety::dialog::fake::FakeDialog;

    const MESSAGE: &str = "Orders and option instructions will go to ClearStreet and use real \
        money. Account Margin \u{2022}\u{2022}\u{2022}\u{2022}9816. Every order still needs its \
        own confirmation. You can turn this off at any time from the top bar.";

    #[test]
    fn s3_live_off_at_startup() {
        let (live, rec) = live();
        assert!(!live.is_on());
        assert_eq!(live.account(), None);
        assert_eq!(live.require_on().expect_err("off").kind, ErrorKind::Blocked);
        assert!(rec.emitted().is_empty());
        // Not persisted: settings have no live trading field (IPC.md § Settings).
        let settings = serde_json::to_string(&crate::settings::Settings::default())
            .expect("settings json")
            .to_lowercase();
        assert!(!settings.contains("live"), "{settings}");
    }

    #[test]
    fn s3_live_trading_changed_payload_matches_ipc_md() {
        assert_eq!(
            serde_json::to_value(LiveTradingChanged { on: true }).expect("json"),
            serde_json::json!({ "on": true })
        );
    }

    #[test]
    fn s3_turn_on_dialog_copy_is_exact() {
        let copy = turn_on_dialog_copy(MARGIN);
        assert_eq!(copy.title, "Turn on live trading?");
        assert_eq!(copy.message, MESSAGE);
        assert_eq!(copy.safe_label, "Keep off");
        assert_eq!(copy.confirm_label, "Turn on");

        let cash = SelectedAccount {
            id: 22070,
            subtype: Some(AccountSubtype::Cash),
        };
        assert_eq!(
            account_label(cash),
            "Cash \u{2022}\u{2022}\u{2022}\u{2022}2070"
        );
        let unknown = SelectedAccount {
            id: 7,
            subtype: None,
        };
        assert_eq!(account_label(unknown), "\u{2022}\u{2022}\u{2022}\u{2022}7");
    }

    #[tokio::test]
    async fn s3_turn_on_requires_dialog_confirm() {
        let (live, rec) = live();
        live.observe_session(&connected(MARGIN.id));
        let dialog = Arc::new(FakeDialog::answers([true]));
        let on = set_live_trading(&live, dialog.clone(), Some(MARGIN), true)
            .await
            .expect("on");
        assert!(on);
        assert!(live.is_on());
        assert_eq!(live.account(), Some(MARGIN.id));
        assert!(live.require_on().is_ok());
        assert!(live.require_on_for(MARGIN.id).is_ok());
        assert!(live.require_on_for(22070).is_err());
        assert_eq!(rec.emitted(), vec![true]);
        assert_eq!(
            rec.audited.lock().expect("lock").clone(),
            vec![(AuditAction::LiveOn, Some(MARGIN.id), "ok")]
        );
        assert_eq!(
            dialog.shown.lock().expect("lock").clone(),
            vec![("Turn on live trading?".to_string(), MESSAGE.to_string())]
        );
    }

    #[tokio::test]
    async fn n9_practice_blocks_live_on() {
        use crate::mode::Money;
        use crate::safety::money::PRACTICE_MONEY_MESSAGE;
        let (live, rec) = live();
        live.observe_session(&connected(MARGIN.id));
        live.money_gate().set(Money::Practice);
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = set_live_trading(&live, dialog.clone(), Some(MARGIN), true)
            .await
            .expect_err("practice");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, PRACTICE_MONEY_MESSAGE);
        assert!(dialog.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(!live.is_on());
        assert!(rec.emitted().is_empty());
        // Turning off still works.
        assert!(
            !set_live_trading(&live, dialog.clone(), None, false)
                .await
                .expect("off")
        );

        // Money switched to Practice while the dialog was open: stays off.
        live.money_gate().set(Money::Real);
        struct PracticeThenConfirm(Arc<LiveTrading>);
        impl ConfirmDialog for PracticeThenConfirm {
            fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
                self.0.money_gate().set(Money::Practice);
                true
            }
        }
        let err = set_live_trading(
            &live,
            Arc::new(PracticeThenConfirm(live.clone())),
            Some(MARGIN),
            true,
        )
        .await
        .expect_err("practice meanwhile");
        assert_eq!(err.message, PRACTICE_MONEY_MESSAGE);
        assert!(!live.is_on());

        // Even if it were on, every gated check refuses with practice money.
        live.money_gate().set(Money::Real);
        turn_on(&live).await;
        live.money_gate().set(Money::Practice);
        assert_eq!(
            live.require_on_for(MARGIN.id)
                .expect_err("practice")
                .message,
            PRACTICE_MONEY_MESSAGE
        );
        assert!(live.require_on().is_err());
    }

    #[tokio::test]
    async fn s3_safe_button_leaves_live_off() {
        // FakeDialog answers false for the safe button, Escape and close alike (the real
        // dialog maps all of them to false, see dialog::is_confirmed).
        let (live, rec) = live();
        live.observe_session(&connected(MARGIN.id));
        let dialog = Arc::new(FakeDialog::answers([false]));
        let err = set_live_trading(&live, dialog.clone(), Some(MARGIN), true)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(!live.is_on());
        assert!(
            rec.emitted().is_empty(),
            "no live-trading-changed {{on:true}}"
        );
        assert_eq!(
            rec.audited.lock().expect("lock").clone(),
            vec![(AuditAction::DialogDeclined, Some(MARGIN.id), "declined")]
        );
        assert_eq!(dialog.shown.lock().expect("lock").len(), 1);
        assert!(live.require_on().is_err());
    }

    #[tokio::test]
    async fn s3_already_on_returns_true_without_dialog() {
        let (live, rec) = live();
        turn_on(&live).await;
        let dialog = Arc::new(FakeDialog::answers([]));
        let on = set_live_trading(&live, dialog.clone(), Some(MARGIN), true)
            .await
            .expect("still on");
        assert!(on);
        assert!(dialog.shown.lock().expect("lock").is_empty());
        assert_eq!(rec.emitted(), vec![true]);
    }

    #[tokio::test]
    async fn s3_turn_off_needs_no_dialog() {
        let (live, rec) = live();
        turn_on(&live).await;
        let dialog = Arc::new(FakeDialog::answers([]));
        let on = set_live_trading(&live, dialog.clone(), Some(MARGIN), false)
            .await
            .expect("off");
        assert!(!on);
        assert!(!live.is_on());
        assert!(dialog.shown.lock().expect("lock").is_empty());
        assert_eq!(rec.emitted(), vec![true, false]);
        assert_eq!(
            rec.actions(),
            vec![AuditAction::LiveOn, AuditAction::LiveOff]
        );

        // Turning off while already off: emits (UI resync), no extra audit row.
        let dialog = Arc::new(FakeDialog::answers([]));
        assert!(
            !set_live_trading(&live, dialog, None, false)
                .await
                .expect("off")
        );
        assert_eq!(rec.emitted(), vec![true, false, false]);
        assert_eq!(rec.actions().len(), 2);
    }

    #[tokio::test]
    async fn s3_turn_on_needs_a_connected_account() {
        let (live, rec) = live();
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = set_live_trading(&live, dialog.clone(), None, true)
            .await
            .expect_err("no account");
        assert_eq!(err.kind, ErrorKind::NotConnected);
        assert!(dialog.shown.lock().expect("lock").is_empty());

        // An account was passed but the switch never saw a connected session for it.
        let err = set_live_trading(&live, dialog, Some(MARGIN), true)
            .await
            .expect_err("no session");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert!(!live.is_on());
        assert!(rec.emitted().is_empty());
    }

    /// Confirms, but the session changes while the dialog is open.
    struct ChangesSessionThenConfirms(Arc<LiveTrading>, SessionState);
    impl ConfirmDialog for ChangesSessionThenConfirms {
        fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
            self.0.observe_session(&self.1);
            true
        }
    }

    #[tokio::test]
    async fn s3_session_change_during_dialog_keeps_live_off() {
        for change in [
            connected(22070),
            SessionState::Expired,
            SessionState::NoKey,
            SessionState::Locked,
        ] {
            let (live, rec) = live();
            live.observe_session(&connected(MARGIN.id));
            let dialog = Arc::new(ChangesSessionThenConfirms(live.clone(), change.clone()));
            let err = set_live_trading(&live, dialog, Some(MARGIN), true)
                .await
                .expect_err("session changed");
            assert_eq!(err.kind, ErrorKind::Blocked, "{change:?}");
            assert!(!live.is_on(), "{change:?}");
            assert!(rec.emitted().is_empty(), "{change:?}");
        }
    }

    #[tokio::test]
    async fn s3_forced_off_when_session_leaves_connected() {
        for state in [
            SessionState::Expired,
            SessionState::NoKey,
            SessionState::Locked,
            SessionState::NeedsPassphrase,
        ] {
            let (live, rec) = live();
            turn_on(&live).await;
            live.observe_session(&state);
            assert!(!live.is_on(), "{state:?}");
            assert_eq!(rec.emitted(), vec![true, false], "{state:?}");
            assert_eq!(
                rec.actions(),
                vec![AuditAction::LiveOn, AuditAction::LiveOff],
                "{state:?}"
            );
        }
    }

    #[tokio::test]
    async fn s3_forced_off_on_account_switch_but_not_on_same_account() {
        let (live, rec) = live();
        turn_on(&live).await;
        // Same account re-emitted (e.g. re-selected): stays on.
        live.observe_session(&connected(MARGIN.id));
        assert!(live.is_on());
        live.observe_session(&connected(22070));
        assert!(!live.is_on());
        assert_eq!(rec.emitted(), vec![true, false]);
        // Switching back doesn't turn it on again.
        live.observe_session(&connected(MARGIN.id));
        assert!(!live.is_on());
    }

    #[tokio::test]
    async fn s3_force_off_emits_only_when_it_was_on() {
        let (live, rec) = live();
        live.force_off("401");
        assert!(rec.emitted().is_empty());
        turn_on(&live).await;
        live.force_off("401");
        assert!(!live.is_on());
        assert_eq!(rec.emitted(), vec![true, false]);
    }

    #[tokio::test]
    async fn s3_turn_on_refused_while_a_pasted_key_is_checked() {
        let (live, rec) = live();
        turn_on(&live).await;
        let check = live.begin_key_check();
        assert!(!live.is_on(), "a key paste turns it off");
        let dialog = Arc::new(FakeDialog::answers([true]));
        let err = set_live_trading(&live, dialog.clone(), Some(MARGIN), true)
            .await
            .expect_err("key being checked");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, "Checking your new API key\u{2026}");
        assert!(dialog.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(!live.is_on());
        drop(check);
        // Once the key is accepted the user can turn it on again (with the dialog).
        turn_on(&live).await;
        assert_eq!(rec.emitted(), vec![true, false, true]);
    }

    /// Confirms, but a key is pasted (and maybe validated) while the dialog is open.
    struct PastesKeyThenConfirms(Arc<LiveTrading>, bool);
    impl ConfirmDialog for PastesKeyThenConfirms {
        fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
            let check = self.0.begin_key_check();
            if self.1 {
                drop(check); // validated before the user pressed confirm
            } else {
                std::mem::forget(check); // still validating
            }
            true
        }
    }

    #[tokio::test]
    async fn s3_key_paste_during_turn_on_dialog_keeps_live_off() {
        for validated in [false, true] {
            let (live, rec) = live();
            live.observe_session(&connected(MARGIN.id));
            let dialog = Arc::new(PastesKeyThenConfirms(live.clone(), validated));
            let err = set_live_trading(&live, dialog, Some(MARGIN), true)
                .await
                .expect_err("key pasted meanwhile");
            assert_eq!(err.kind, ErrorKind::Blocked, "validated={validated}");
            assert!(!live.is_on(), "validated={validated}");
            assert!(rec.emitted().is_empty(), "validated={validated}");
        }
    }

    /// Confirms, but live trading is forced off meanwhile (e.g. the window was hidden to
    /// the tray, where `force_off` runs even though live trading was still off).
    struct ForcedOffThenConfirms(Arc<LiveTrading>);
    impl ConfirmDialog for ForcedOffThenConfirms {
        fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
            self.0.force_off("window hidden to the tray");
            true
        }
    }

    #[tokio::test]
    async fn s3_force_off_during_turn_on_dialog_keeps_live_off() {
        let (live, rec) = live();
        live.observe_session(&connected(MARGIN.id));
        let dialog = Arc::new(ForcedOffThenConfirms(live.clone()));
        let err = set_live_trading(&live, dialog, Some(MARGIN), true)
            .await
            .expect_err("forced off meanwhile");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, FORCED_OFF_MESSAGE);
        assert!(!live.is_on());
        assert!(rec.emitted().is_empty());
        // The next attempt (a fresh dialog) works.
        turn_on(&live).await;
        assert!(live.is_on());
    }

    /// Never answers until told to: lets the test fire a second request meanwhile.
    struct Gate(Mutex<std::sync::mpsc::Receiver<bool>>);
    impl ConfirmDialog for Gate {
        fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
            self.0.lock().expect("lock").recv().unwrap_or(false)
        }
    }

    #[tokio::test]
    async fn s3_only_one_turn_on_dialog_at_a_time() {
        let (live, _) = live();
        live.observe_session(&connected(MARGIN.id));
        let (tx, rx) = std::sync::mpsc::channel();
        let first = {
            let live = live.clone();
            let gate: Arc<dyn ConfirmDialog> = Arc::new(Gate(Mutex::new(rx)));
            tokio::spawn(async move { set_live_trading(&live, gate, Some(MARGIN), true).await })
        };
        // Wait until the first flow holds the dialog.
        while !live.lock().asking {
            tokio::task::yield_now().await;
        }
        let err = set_live_trading(
            &live,
            Arc::new(FakeDialog::answers([true])),
            Some(MARGIN),
            true,
        )
        .await
        .expect_err("second dialog refused");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert!(!live.is_on());
        tx.send(false).expect("answer");
        let res = first.await.expect("join");
        assert_eq!(res.expect_err("declined").kind, ErrorKind::CancelledByUser);
        assert!(!live.lock().asking, "guard cleared");
    }
}
