//! `validate_order` and `preview_batch`, and the one-time preview token store
//! (SAFETY.md §4 up to `PreviewResult`, S-5, S-6, S-8, S-11, S-14; IPC.md).
//!
//! `preview_batch` refreshes positions, open orders, balances and instruments (S-8),
//! re-validates every draft (V-*), plans shorts and splits (S-7, S-9, S-10), assigns client
//! IDs (S-11), caps the batch at 50 orders (S-14), calls `POST …/orders/preview` (which
//! sends nothing) and stores **the exact request JSON** of every order under a token.
//! `submit_batch` (P3-06) can only send what is stored there (S-5).
//!
//! Tokens are single-use and expire 60 s after the preview (a timer emits
//! `preview-invalidated {reason:'expired'}`), when a newer preview replaces them
//! (`reason:'edited'`), and on any session change away from the account (account switch,
//! 401, key removed or replaced; `reason:'expired'`), and on every Guided/Pro or
//! Practice/Real change (`reason:'mode_changed'`, `mode.rs`, SAFETY.md §9.1). Expiry uses `tokio::time`, so tests
//! drive it with a paused clock. A preview still in flight when the tokens are dropped is
//! not stored ("Session changed. Preview again.", via the store's generation counter), and
//! no preview starts while a pasted key is being validated.
//!
//! Guided mode (N3-02, SAFETY.md §9.2): when the gate's mode is Guided, `preview_batch`
//! also runs the N-rules from fresh data ([`super::guided::check_batch`]) after the
//! V-rules and the short analysis, before `POST …/orders/preview`; a block fails the
//! preview with its exact message. The decision ([`GuidedStored`]: cool-off, the extra
//! acknowledgment, warnings) is stored with the token and returned as
//! `PreviewResult.guided`. Pro mode is unchanged (no N-rule, no extra read).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::Method;
use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::Value;
use tokio::time::Instant;
use uuid::Uuid;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{
    AccountBalances, Instrument, MarginType, NewOrderRequest, Order, OrderPreviewEntry,
    OrderPreviewOutcome, Position, PositionIntent, Side,
};
use crate::commands::accounts::{fetch_balances, fetch_positions};
use crate::commands::market::{fetch_borrow_rate_percent, fetch_instrument};
use crate::db::{AuditAction, Db};
use crate::error::{AppError, ErrorKind};
use crate::guided::journal::{TradeSeed, check_batch_drafts};
use crate::guided::rules::RuleDraft;
use crate::mode::Money;
use crate::orders::draft::parse_decimal;
use crate::orders::summary::{LineStyle, order_line};
use crate::orders::{
    DraftPlan, DraftQty, FieldErrors, Holdings, Leg, OrderDraft, SHORTS_ENABLED, ShortAnalysis,
    ShortEligibility, ValidationContext, plan_batch, plan_draft, validate_fields,
};
use crate::pollers::orders::fetch_open_orders;
use crate::pollers::quotes::fetch_snapshots;
use crate::safety::audit;
use crate::safety::guided::{self, GuidedInputs, GuidedStored};
use crate::safety::live::KEY_CHECK_MESSAGE;
use crate::safety::money::MoneyGate;
use crate::session::SessionState;

/// S-6: a preview token lives this long.
pub const PREVIEW_TTL: Duration = Duration::from_secs(60);
/// S-14: most orders in one batch, after splitting.
pub const MAX_BATCH: usize = 50;
/// `POST …/orders/preview` timeout (never retried, like every POST).
pub const PREVIEW_TIMEOUT: Duration = Duration::from_secs(15);

pub const MSG_BATCH_LIMIT: &str = "Batches are limited to 50 orders.";
pub const MSG_BATCH_EMPTY: &str = "Add at least one order to the batch.";
pub const MSG_DRAFTS_INVALID: &str = "Some orders need attention.";
/// SAFETY.md §4 step 2.
pub const PREVIEW_EXPIRED_MESSAGE: &str = "Preview expired. Preview again.";
pub const ALREADY_CONFIRMING_MESSAGE: &str = "This batch is already waiting for your confirmation.";
/// The session changed (account switch, key paste, unlock, 401) while a preview was in
/// flight: its result is not stored.
pub const MSG_SESSION_CHANGED: &str = "Session changed. Preview again.";

/// S-11: `ip-<uuidv7>`, 39 characters, sent as the request field `id`.
pub fn new_client_order_id() -> String {
    format!("ip-{}", Uuid::now_v7())
}

// ---------------------------------------------------------------------------------------
// IPC types
// ---------------------------------------------------------------------------------------

/// IPC.md `PlannedOrder`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlannedOrder {
    pub draft_id: String,
    pub client_order_id: String,
    pub side: Side,
    #[serde(with = "rust_decimal::serde::str")]
    pub quantity: Decimal,
    pub position_intent: PositionIntent,
    pub summary: String,
}

/// IPC.md `ValidationResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationResult {
    pub ok: bool,
    pub field_errors: FieldErrors,
    pub planned: Vec<PlannedOrder>,
    pub short: Option<ShortAnalysis>,
}

/// One non-blocking warning from the preview (`preview.errors[]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreviewWarning {
    #[serde(rename = "type")]
    pub error_type: String,
    pub description: String,
}

/// IPC.md `PreviewEntry` with `ok: true`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadyEntry {
    pub client_order_id: String,
    pub draft_id: String,
    pub ok: bool,
    pub summary: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub net_amount: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub gross_amount: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub buying_power_after: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub buying_power_change: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub equity_after: Decimal,
    pub errors: Vec<PreviewWarning>,
}

/// IPC.md `PreviewEntry` with `ok: false`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RejectedEntry {
    pub client_order_id: String,
    pub draft_id: String,
    pub ok: bool,
    pub summary: String,
    pub error_type: String,
    pub error_message: String,
}

/// IPC.md `PreviewEntry` (discriminated by `ok`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum PreviewEntry {
    Ready(ReadyEntry),
    Rejected(RejectedEntry),
}

/// IPC.md `PreviewResult`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewResult {
    pub token: String,
    pub expires_at: String,
    pub entries: Vec<PreviewEntry>,
    pub ready_count: usize,
    pub rejected_count: usize,
    /// Guided mode only (N3-02; IPC.md `GuidedPreviewInfo`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub guided: Option<guided::GuidedPreviewInfo>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum InvalidationReason {
    Expired,
    Edited,
    /// A Guided/Pro or Practice/Real change (SAFETY.md §9.1, `mode.rs`).
    ModeChanged,
}

/// Payload of `preview-invalidated` (IPC.md § Events).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PreviewInvalidated {
    pub token: String,
    pub reason: InvalidationReason,
}

// ---------------------------------------------------------------------------------------
// Stored batches
// ---------------------------------------------------------------------------------------

/// What the preview said about one order, if it could be previewed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewFigures {
    pub net_amount: Decimal,
    pub gross_amount: Decimal,
    pub buying_power_before: Decimal,
    pub buying_power_after: Decimal,
    pub buying_power_change: Decimal,
    pub equity_after: Decimal,
    pub warnings: Vec<PreviewWarning>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewOutcome {
    Ready(PreviewFigures),
    Rejected { error_type: String, message: String },
}

/// One order exactly as it will be sent.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredOrder {
    pub client_order_id: String,
    pub draft_id: String,
    /// The draft for **this leg only** (quantity = leg quantity). Kept for reconciliation
    /// ("Send again" re-previews this, never the whole original draft).
    pub leg_draft: OrderDraft,
    pub request: NewOrderRequest,
    /// The exact JSON sent to `POST …/orders` (S-5).
    pub request_json: Value,
    /// `SELL 40 XLE LMT 89.40 DAY · CLOSE`.
    pub summary: String,
    /// The native dialog line (UI_SPEC §6.3).
    pub dialog_line: String,
    pub outcome: PreviewOutcome,
}

impl StoredOrder {
    pub fn is_ready(&self) -> bool {
        matches!(self.outcome, PreviewOutcome::Ready(_))
    }
}

/// Everything stored under one token.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredBatch {
    pub token: String,
    pub account_id: i64,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub deadline: Instant,
    pub orders: Vec<StoredOrder>,
    /// What the N-rules decided (Guided mode only; `None` in Pro mode). `submit_batch`
    /// reads it from here, so the acknowledgment and the cool-off can't be skipped.
    pub guided: Option<GuidedStored>,
    /// The Guided plan's journal part (`guidedPlanId`, N3-04; Guided mode only):
    /// `submit_batch` writes the trade entries from it after the dialog, before sending.
    /// One for a Guided trade, one per draft for a coach rebalance (N5-05), else empty.
    pub journal: Vec<TradeSeed>,
}

impl StoredBatch {
    /// SAFETY.md §4 step 3: only orders whose preview succeeded are sent.
    pub fn ready_orders(&self) -> Vec<&StoredOrder> {
        self.orders.iter().filter(|o| o.is_ready()).collect()
    }
}

pub type InvalidatedEmitter = Arc<dyn Fn(&PreviewInvalidated) + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TokenState {
    Ready,
    /// The submit dialog for this token is open.
    Confirming,
}

struct Slot {
    batch: Arc<StoredBatch>,
    state: TokenState,
}

#[derive(Default)]
struct StoreInner {
    slots: HashMap<String, Slot>,
    /// Selected account of the last `Connected` session state seen.
    session_account: Option<i64>,
    /// A pasted key is being validated ([`PreviewStore::begin_key_check`]).
    key_check: bool,
    /// Bumped by every [`PreviewStore::invalidate_all`] (session change, key paste). A
    /// preview captures it when it starts and is stored only if it is unchanged.
    generation: u64,
}

/// The one-time token store (S-5, S-6), shared through `AppState`.
pub struct PreviewStore {
    inner: Arc<Mutex<StoreInner>>,
    emit: InvalidatedEmitter,
    ttl: Duration,
    /// Practice money (N-9): no preview starts or is stored and no token is used while
    /// closed. Shared with [`LiveTrading`](super::live::LiveTrading). Also carries the mode
    /// (Guided → the N-rules run in `preview_batch`).
    money: Arc<MoneyGate>,
    /// What the Guided gate reads besides the API (set once at startup).
    guided: OnceLock<GuidedInputs>,
}

fn lock(inner: &Mutex<StoreInner>) -> MutexGuard<'_, StoreInner> {
    // Plain map: a panic elsewhere can't leave it half-updated in a dangerous way, and
    // every token is re-checked before use.
    inner.lock().unwrap_or_else(|e| e.into_inner())
}

fn expired() -> AppError {
    AppError::blocked(PREVIEW_EXPIRED_MESSAGE)
}

impl PreviewStore {
    pub fn new(emit: InvalidatedEmitter, money: Arc<MoneyGate>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(StoreInner::default())),
            emit,
            ttl: PREVIEW_TTL,
            money,
            guided: OnceLock::new(),
        }
    }

    /// Installs the Guided gate's inputs (startup). Only the first call takes effect.
    pub fn set_guided_inputs(&self, inputs: GuidedInputs) {
        if self.guided.set(inputs).is_err() {
            tracing::warn!("guided inputs already set; ignored");
        }
    }

    fn guided_inputs(&self) -> Result<&GuidedInputs, AppError> {
        self.guided
            .get()
            .ok_or_else(|| AppError::bug("Guided mode preview without its inputs"))
    }

    /// The practice-money gate this store checks (set by the mode service).
    pub fn money_gate(&self) -> &Arc<MoneyGate> {
        &self.money
    }

    fn emit_all(&self, events: Vec<PreviewInvalidated>) {
        for e in &events {
            tracing::info!(token = %e.token, reason = ?e.reason, "preview invalidated");
            (self.emit)(e);
        }
    }

    /// Stores a new batch for `account_id` and returns it. Earlier tokens are replaced
    /// (`preview-invalidated {reason:'edited'}`): one live preview at a time. Starts the
    /// 60 s expiry timer.
    pub fn insert(&self, account_id: i64, orders: Vec<StoredOrder>) -> Arc<StoredBatch> {
        let batch = self.new_batch(account_id, orders, None, vec![]);
        let replaced = Self::replace_all(&mut lock(&self.inner), &batch);
        self.emit_all(replaced);
        self.start_timer(&batch);
        batch
    }

    /// Called when a preview starts: `blocked` while a pasted key is being validated,
    /// else the current generation, to pass to [`Self::insert_if_current`].
    pub fn begin_preview(&self) -> Result<u64, AppError> {
        self.money.require_real()?;
        let inner = lock(&self.inner);
        if inner.key_check {
            return Err(AppError::blocked(KEY_CHECK_MESSAGE));
        }
        Ok(inner.generation)
    }

    /// Like [`Self::insert`], but only if no session change dropped the tokens since the
    /// preview started (`generation` from [`Self::begin_preview`]); otherwise `blocked`
    /// "Session changed. Preview again." and nothing is stored.
    pub fn insert_if_current(
        &self,
        generation: u64,
        account_id: i64,
        orders: Vec<StoredOrder>,
    ) -> Result<Arc<StoredBatch>, AppError> {
        self.insert_if_current_with(generation, account_id, orders, None)
    }

    /// [`Self::insert_if_current`] with the N-rules' decision (Guided mode).
    pub fn insert_if_current_with(
        &self,
        generation: u64,
        account_id: i64,
        orders: Vec<StoredOrder>,
        guided: Option<GuidedStored>,
    ) -> Result<Arc<StoredBatch>, AppError> {
        self.insert_if_current_guided(generation, account_id, orders, guided, vec![])
    }

    /// [`Self::insert_if_current_with`] plus the Guided plan's journal part (N3-04).
    pub fn insert_if_current_guided(
        &self,
        generation: u64,
        account_id: i64,
        orders: Vec<StoredOrder>,
        guided: Option<GuidedStored>,
        journal: Vec<TradeSeed>,
    ) -> Result<Arc<StoredBatch>, AppError> {
        let batch = self.new_batch(account_id, orders, guided, journal);
        let replaced = {
            self.money.require_real()?;
            let mut inner = lock(&self.inner);
            if inner.key_check {
                return Err(AppError::blocked(KEY_CHECK_MESSAGE));
            }
            if inner.generation != generation {
                tracing::info!("session changed during preview; result discarded");
                return Err(AppError::blocked(MSG_SESSION_CHANGED));
            }
            Self::replace_all(&mut inner, &batch)
        };
        self.emit_all(replaced);
        self.start_timer(&batch);
        Ok(batch)
    }

    fn new_batch(
        &self,
        account_id: i64,
        orders: Vec<StoredOrder>,
        guided: Option<GuidedStored>,
        journal: Vec<TradeSeed>,
    ) -> Arc<StoredBatch> {
        let now = Utc::now();
        let ttl = chrono::Duration::from_std(self.ttl).unwrap_or(chrono::Duration::seconds(60));
        Arc::new(StoredBatch {
            token: format!("pv-{}", Uuid::now_v7()),
            account_id,
            created_at: now,
            expires_at: now + ttl,
            deadline: Instant::now() + self.ttl,
            orders,
            guided,
            journal,
        })
    }

    /// Makes `batch` the only stored batch; returns the replaced tokens' events.
    fn replace_all(inner: &mut StoreInner, batch: &Arc<StoredBatch>) -> Vec<PreviewInvalidated> {
        let old: Vec<String> = inner.slots.keys().cloned().collect();
        inner.slots.clear();
        inner.slots.insert(
            batch.token.clone(),
            Slot {
                batch: batch.clone(),
                state: TokenState::Ready,
            },
        );
        old.into_iter()
            .map(|token| PreviewInvalidated {
                token,
                reason: InvalidationReason::Edited,
            })
            .collect()
    }

    fn start_timer(&self, batch: &StoredBatch) {
        // Without a runtime (plain unit tests) there's no timer, but every use still
        // checks the deadline.
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let inner = self.inner.clone();
        let emit = self.emit.clone();
        let token = batch.token.clone();
        let deadline = batch.deadline;
        handle.spawn(async move {
            tokio::time::sleep_until(deadline).await;
            let removed = lock(&inner).slots.remove(&token).is_some();
            if removed {
                let event = PreviewInvalidated {
                    token,
                    reason: InvalidationReason::Expired,
                };
                tracing::info!(token = %event.token, "preview expired");
                emit(&event);
            }
        });
    }

    /// Removes an expired slot (emitting `expired`) and returns the error.
    fn expire_now(&self, inner: &mut StoreInner, token: &str) -> AppError {
        if inner.slots.remove(token).is_some() {
            (self.emit)(&PreviewInvalidated {
                token: token.to_string(),
                reason: InvalidationReason::Expired,
            });
        }
        expired()
    }

    /// SAFETY.md §4 step 2, before the dialog: the token exists, is unused, unexpired and
    /// for `account_id`. Marks it as "confirming" so a second submit can't open another
    /// dialog for it. Every failure is `blocked` "Preview expired. Preview again." (or
    /// "already waiting" for a concurrent submit).
    pub fn begin_submit(&self, token: &str, account_id: i64) -> Result<Arc<StoredBatch>, AppError> {
        self.money.require_real()?;
        let mut inner = lock(&self.inner);
        if inner.key_check {
            return Err(AppError::blocked(KEY_CHECK_MESSAGE));
        }
        let Some(slot) = inner.slots.get_mut(token) else {
            return Err(expired());
        };
        if Instant::now() >= slot.batch.deadline {
            return Err(self.expire_now(&mut inner, token));
        }
        if slot.batch.account_id != account_id {
            return Err(expired());
        }
        if slot.state == TokenState::Confirming {
            return Err(AppError::blocked(ALREADY_CONFIRMING_MESSAGE));
        }
        slot.state = TokenState::Confirming;
        Ok(slot.batch.clone())
    }

    /// The safe button: the token stays valid until it expires (SAFETY.md §4 step 4).
    pub fn cancel_submit(&self, token: &str) {
        if let Some(slot) = lock(&self.inner).slots.get_mut(token) {
            slot.state = TokenState::Ready;
        }
    }

    /// After the confirm button: removes the token (single use, S-6) and returns its
    /// batch. Fails if it expired, was replaced or invalidated while the dialog was open.
    pub fn consume(&self, token: &str, account_id: i64) -> Result<Arc<StoredBatch>, AppError> {
        self.money.require_real()?;
        let mut inner = lock(&self.inner);
        if inner.key_check {
            return Err(AppError::blocked(KEY_CHECK_MESSAGE));
        }
        let Some(slot) = inner.slots.get(token) else {
            return Err(expired());
        };
        if Instant::now() >= slot.batch.deadline {
            return Err(self.expire_now(&mut inner, token));
        }
        if slot.batch.account_id != account_id || slot.state != TokenState::Confirming {
            return Err(expired());
        }
        inner
            .slots
            .remove(token)
            .map(|s| s.batch)
            .ok_or_else(expired)
    }

    /// For the other one-time store (replace tokens, `safety::replace`), which shares this
    /// store's session tracking: `blocked` while a pasted key is being validated, or
    /// "Session changed. Preview again." if a session change dropped the tokens since
    /// `generation` ([`Self::begin_preview`]) was taken.
    pub fn require_current(&self, generation: u64) -> Result<(), AppError> {
        self.money.require_real()?;
        let inner = lock(&self.inner);
        if inner.key_check {
            return Err(AppError::blocked(KEY_CHECK_MESSAGE));
        }
        if inner.generation != generation {
            return Err(AppError::blocked(MSG_SESSION_CHANGED));
        }
        Ok(())
    }

    /// A pasted API key is being validated (SAFETY.md §7): drops every token and refuses
    /// new previews and submits (`blocked` "Checking your new API key…") until the returned
    /// guard is dropped.
    pub fn begin_key_check(&self) -> PreviewKeyCheck<'_> {
        lock(&self.inner).key_check = true;
        self.invalidate_all(InvalidationReason::Expired);
        PreviewKeyCheck(self)
    }

    /// `blocked` while a pasted key is being validated.
    pub fn require_no_key_check(&self) -> Result<(), AppError> {
        if lock(&self.inner).key_check {
            Err(AppError::blocked(KEY_CHECK_MESSAGE))
        } else {
            Ok(())
        }
    }

    /// Drops every token (emitting `preview-invalidated`) and bumps the generation, so a
    /// preview in flight isn't stored when it returns.
    pub fn invalidate_all(&self, reason: InvalidationReason) {
        let events: Vec<PreviewInvalidated> = {
            let mut inner = lock(&self.inner);
            inner.generation = inner.generation.wrapping_add(1);
            inner
                .slots
                .drain()
                .map(|(token, _)| PreviewInvalidated { token, reason })
                .collect()
        };
        self.emit_all(events);
    }

    /// Called on every session state change: an account switch or leaving `Connected`
    /// (401, key removed, locked) invalidates every token (S-6).
    pub fn observe_session(&self, state: &SessionState) {
        let invalidate = {
            let mut inner = lock(&self.inner);
            match state {
                SessionState::Connected {
                    selected_account_id,
                    ..
                } => {
                    let changed = inner
                        .session_account
                        .is_some_and(|a| a != *selected_account_id);
                    inner.session_account = Some(*selected_account_id);
                    changed
                }
                _ => {
                    inner.session_account = None;
                    true
                }
            }
        };
        if invalidate {
            self.invalidate_all(InvalidationReason::Expired);
        }
    }

    /// Number of live tokens (tests, diagnostics).
    pub fn len(&self) -> usize {
        lock(&self.inner).slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Ends a key check ([`PreviewStore::begin_key_check`]) when dropped.
pub struct PreviewKeyCheck<'a>(&'a PreviewStore);

impl Drop for PreviewKeyCheck<'_> {
    fn drop(&mut self) {
        lock(&self.0.inner).key_check = false;
    }
}

// ---------------------------------------------------------------------------------------
// Fresh data (S-8)
// ---------------------------------------------------------------------------------------

/// Positions, open orders and margin type of one account.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountContext {
    pub positions: Vec<Position>,
    pub open_orders: Vec<Order>,
    pub margin_type: MarginType,
}

/// Fetches positions, open orders and balances together (S-8: always fresh here).
pub async fn fetch_account_context(
    api: &dyn ClearStreetApi,
    account_id: i64,
) -> Result<AccountContext, AppError> {
    Ok(fetch_account_context_and_balances(api, account_id).await?.0)
}

/// [`fetch_account_context`] keeping the balances (the same three GETs; the Guided
/// N-rules need equity and settled cash).
pub async fn fetch_account_context_and_balances(
    api: &dyn ClearStreetApi,
    account_id: i64,
) -> Result<(AccountContext, AccountBalances), AppError> {
    let (positions, open_orders, balances) = tokio::try_join!(
        fetch_positions(api, account_id),
        fetch_open_orders(api, account_id),
        fetch_balances(api, account_id),
    )?;
    Ok((
        AccountContext {
            positions,
            open_orders,
            margin_type: balances.margin_type,
        },
        balances,
    ))
}

/// The instrument a draft trades: by `instrumentId` when given, else by symbol. `None`
/// when it doesn't resolve, or resolves to a different symbol than the one that will be
/// sent (the request carries the symbol; V-1 then fails). Transport errors propagate.
pub async fn resolve_instrument(
    api: &dyn ClearStreetApi,
    draft: &OrderDraft,
) -> Result<Option<Instrument>, AppError> {
    if draft.symbol.trim().is_empty() {
        return Ok(None);
    }
    let key = draft
        .instrument_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or(&draft.symbol);
    match fetch_instrument(api, key).await {
        Ok(inst) if inst.symbol == draft.symbol => Ok(Some(inst)),
        Ok(inst) => {
            tracing::warn!(draft_symbol = %draft.symbol, instrument_symbol = %inst.symbol, "draft symbol doesn't match its instrument");
            Ok(None)
        }
        Err(e) if matches!(e.kind, ErrorKind::Api | ErrorKind::Validation) => Ok(None),
        Err(e) => Err(e),
    }
}

const INSTRUMENT_TTL: Duration = Duration::from_secs(60);
const ACCOUNT_TTL: Duration = Duration::from_secs(5);

/// `(instrumentId, symbol)` of a draft.
type InstrumentKey = (Option<String>, String);

/// Short-lived cache for `validate_order`, which runs on every ticket change. Never used
/// by `preview_batch` (S-8).
#[derive(Default)]
pub struct ContextCache {
    instruments: Mutex<HashMap<InstrumentKey, (Instant, Option<Instrument>)>>,
    accounts: Mutex<HashMap<i64, (Instant, Arc<AccountContext>)>>,
}

impl ContextCache {
    pub fn new() -> Self {
        Self::default()
    }

    async fn instrument(
        &self,
        api: &dyn ClearStreetApi,
        draft: &OrderDraft,
    ) -> Result<Option<Instrument>, AppError> {
        let key = (draft.instrument_id.clone(), draft.symbol.clone());
        if let Some((at, inst)) = self
            .instruments
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            && at.elapsed() < INSTRUMENT_TTL
        {
            return Ok(inst.clone());
        }
        let inst = resolve_instrument(api, draft).await?;
        self.instruments
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(key, (Instant::now(), inst.clone()));
        Ok(inst)
    }

    async fn account(
        &self,
        api: &dyn ClearStreetApi,
        account_id: i64,
    ) -> Result<Arc<AccountContext>, AppError> {
        if let Some((at, ctx)) = self
            .accounts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&account_id)
            && at.elapsed() < ACCOUNT_TTL
        {
            return Ok(ctx.clone());
        }
        let ctx = Arc::new(fetch_account_context(api, account_id).await?);
        self.accounts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(account_id, (Instant::now(), ctx.clone()));
        Ok(ctx)
    }
}

// ---------------------------------------------------------------------------------------
// Building orders
// ---------------------------------------------------------------------------------------

/// One leg turned into the request that will be sent.
struct BuiltLeg {
    client_order_id: String,
    leg_draft: OrderDraft,
    request: NewOrderRequest,
    request_json: Value,
    summary: String,
    dialog_line: String,
}

fn build_leg(draft: &OrderDraft, leg: &Leg) -> Result<BuiltLeg, AppError> {
    let client_order_id = new_client_order_id();
    let request = draft.to_request(&client_order_id, leg.quantity, leg.position_intent)?;
    let request_json = serde_json::to_value(&request)?;
    let mut leg_draft = draft.stripped();
    leg_draft.quantity = leg.quantity.normalize().to_string();
    Ok(BuiltLeg {
        summary: order_line(&request, draft.source, LineStyle::Summary),
        dialog_line: order_line(&request, draft.source, LineStyle::Dialog),
        client_order_id,
        leg_draft,
        request,
        request_json,
    })
}

fn planned(draft: &OrderDraft, built: &BuiltLeg, leg: &Leg) -> PlannedOrder {
    PlannedOrder {
        draft_id: draft.draft_id.clone(),
        client_order_id: built.client_order_id.clone(),
        side: leg.side,
        quantity: leg.quantity,
        position_intent: leg.position_intent,
        summary: built.summary.clone(),
    }
}

/// A valid draft's positive quantity, if it has one.
fn quantity(draft: &OrderDraft) -> Option<Decimal> {
    parse_decimal(&draft.quantity).filter(|q| *q > Decimal::ZERO)
}

// ---------------------------------------------------------------------------------------
// Short decorations: Rule 201 and borrow rate (SAFETY.md §3)
// ---------------------------------------------------------------------------------------

/// Display-only facts about a short. Neither ever blocks (SAFETY.md §3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ShortFacts {
    /// Snapshot `short_sale_restricted`; `None` when unknown (null, missing snapshot or a
    /// failed fetch), which the UI shows as a warning just like `true`.
    pub rule201: Option<bool>,
    /// Borrow rate in percent; `None` when ClearStreet has no rate or the fetch failed.
    pub borrow_rate: Option<Decimal>,
}

/// Fetches Rule 201 from a **fresh** snapshot (never the quote cache) and the borrow rate,
/// together. Both are plain GETs through the shared rate limiter. A failure never blocks
/// and never errors: the value is just unknown.
pub async fn fetch_short_facts(api: &dyn ClearStreetApi, instrument_id: &str) -> ShortFacts {
    let ids = [instrument_id.to_string()];
    let (snapshots, rate) = tokio::join!(
        fetch_snapshots(api, &ids),
        fetch_borrow_rate_percent(api, instrument_id),
    );
    let rule201 = match snapshots {
        Ok(list) => list
            .into_iter()
            .find(|s| s.instrument_id == instrument_id)
            .and_then(|s| s.short_sale_restricted),
        Err(e) => {
            tracing::warn!(error = %e.message, request_id = ?e.request_id, "Rule 201 snapshot fetch failed");
            None
        }
    };
    let borrow_rate = rate.unwrap_or_else(|e| {
        tracing::warn!(error = %e.message, request_id = ?e.request_id, "borrow rate fetch failed");
        None
    });
    ShortFacts {
        rule201,
        borrow_rate,
    }
}

// ---------------------------------------------------------------------------------------
// validate_order
// ---------------------------------------------------------------------------------------

/// Service behind `validate_order` (IPC.md): field rules, short analysis and the planned
/// legs of one draft, from cached data (≤ 5 s old for positions/orders). Bad input never
/// errors (`ok:false`); only transport/session problems do. The client IDs in `planned`
/// are not reserved: `preview_batch` assigns new ones.
pub async fn validate_order(
    api: &dyn ClearStreetApi,
    cache: &ContextCache,
    account_id: i64,
    draft: &OrderDraft,
    now: DateTime<Utc>,
) -> Result<ValidationResult, AppError> {
    let instrument = cache.instrument(api, draft).await?;
    let field_errors = validate_fields(
        draft,
        &ValidationContext {
            instrument: instrument.as_ref(),
            now,
        },
    );
    let (Some(inst), Some(qty)) = (instrument, quantity(draft)) else {
        return Ok(ValidationResult {
            ok: false,
            field_errors,
            planned: vec![],
            short: None,
        });
    };
    let ctx = cache.account(api, account_id).await?;
    let holdings =
        Holdings::for_instrument(&ctx.positions, &ctx.open_orders, &inst.id, &inst.symbol)?;
    let eligibility = ShortEligibility::new(Some(&inst), Some(ctx.margin_type), None, None);
    let mut plan = plan_draft(
        DraftQty {
            side: draft.side,
            quantity: qty,
        },
        &holdings,
        &eligibility,
        SHORTS_ENABLED,
    );
    // Rule 201 and the borrow rate only decorate an allowed short (UI_SPEC §5.4 item 9),
    // so they are fetched only then: never for closes, buys or blocked shorts.
    if let Some(short) = plan.short.as_mut()
        && short.allowed
        && short.short_qty > Decimal::ZERO
    {
        let facts = fetch_short_facts(api, &inst.id).await;
        short.rule201 = facts.rule201;
        short.borrow_rate = facts.borrow_rate;
    }
    let ok = field_errors.is_empty() && plan.blocked().is_none() && !plan.legs.is_empty();
    let mut planned_orders = vec![];
    if ok {
        for leg in &plan.legs {
            let built = build_leg(draft, leg)?;
            planned_orders.push(planned(draft, &built, leg));
        }
    }
    Ok(ValidationResult {
        ok,
        field_errors,
        planned: planned_orders,
        short: plan.short,
    })
}

// ---------------------------------------------------------------------------------------
// preview_batch
// ---------------------------------------------------------------------------------------

pub struct PreviewDeps<'a> {
    pub api: &'a dyn ClearStreetApi,
    pub store: &'a PreviewStore,
    /// Audit trail; `None` in tests that don't check it.
    pub db: Option<Arc<Db>>,
}

fn limit_error() -> AppError {
    AppError::new(ErrorKind::Validation, MSG_BATCH_LIMIT)
}

/// `type` of a per-order preview error: the first `details[].type`, else the code.
fn preview_error_type(error: &crate::clearstreet::envelope::ApiError) -> String {
    error
        .details
        .as_ref()
        .and_then(|d| {
            d.iter()
                .find_map(|v| v.get("type")?.as_str().map(str::to_owned))
        })
        .unwrap_or_else(|| error.code.to_string())
}

/// Guided mode (N-2, second check after `guided::rules::check`): any draft whose §3
/// analysis opens a short (`short_qty > 0`) fails the preview with `guided_no_short`'s
/// message (`{H}` = the long part the draft would close).
fn refuse_guided_shorts(
    drafts: &[OrderDraft],
    plans: &[Option<DraftPlan>],
) -> Result<(), AppError> {
    for (d, plan) in drafts.iter().zip(plans) {
        let opens = plan
            .as_ref()
            .and_then(|p| p.short.as_ref())
            .filter(|s| s.short_qty > Decimal::ZERO);
        if let Some(s) = opens {
            return Err(
                crate::guided::rules::no_short_block(&d.symbol, s.close_qty, &d.draft_id)
                    .to_error(),
            );
        }
    }
    Ok(())
}

/// Service behind `preview_batch` (SAFETY.md §4 up to `PreviewResult`).
///
/// Errors: `validation` for an empty batch, more than 50 orders (before or after
/// splitting, S-14), or field errors (`details` keys are `"<draftId>.<field>"`);
/// `blocked` for a short that isn't allowed (S-7 / V-17); transport and API errors as
/// usual. A per-order preview error is not an error: that entry is `ok:false` and won't be
/// sent.
pub async fn preview_batch(
    deps: &PreviewDeps<'_>,
    account_id: i64,
    drafts: &[OrderDraft],
    now: DateTime<Utc>,
) -> Result<PreviewResult, AppError> {
    preview_batch_guided(deps, account_id, drafts, now, None).await
}

/// [`preview_batch`] with the Guided plan's journal part (`preview_batch(drafts,
/// guidedPlanId)`, N3-04): the seed of a Guided trade, or one per draft of a coach
/// rebalance. The seeds are checked against the drafts and kept with the token
/// only in Guided mode; Pro mode ignores them (and the UI never sends one there), so a Pro
/// submit writes no journal entry.
pub async fn preview_batch_guided(
    deps: &PreviewDeps<'_>,
    account_id: i64,
    drafts: &[OrderDraft],
    now: DateTime<Utc>,
    journal: impl IntoIterator<Item = TradeSeed>,
) -> Result<PreviewResult, AppError> {
    // A pasted key is being validated: nothing may be previewed with it yet. The
    // generation detects a session change while this preview is in flight.
    let generation = deps.store.begin_preview()?;
    // Read after the generation: a switch to Guided sets the mode before it drops the
    // tokens, so a preview that misses it is never stored (SAFETY.md §9.1).
    let guided_mode = deps.store.money_gate().is_guided();
    if drafts.is_empty() {
        return Err(AppError::new(ErrorKind::Validation, MSG_BATCH_EMPTY));
    }
    if drafts.len() > MAX_BATCH {
        return Err(limit_error());
    }
    let api = deps.api;
    let mut journal: Vec<TradeSeed> = journal.into_iter().collect();
    if !journal.is_empty() {
        if guided_mode {
            check_batch_drafts(&journal, Money::Real, drafts)?;
        } else {
            tracing::warn!("guided plan id on a Pro mode preview; ignored");
            journal.clear();
        }
    }

    // S-8: fresh positions, open orders and balances; fresh instruments.
    let (ctx, balances) = fetch_account_context_and_balances(api, account_id).await?;
    let mut instruments: HashMap<InstrumentKey, Option<Instrument>> = HashMap::new();
    for d in drafts {
        let key = (d.instrument_id.clone(), d.symbol.clone());
        if let std::collections::hash_map::Entry::Vacant(slot) = instruments.entry(key) {
            slot.insert(resolve_instrument(api, d).await?);
        }
    }
    let instrument_of = |d: &OrderDraft| -> Option<&Instrument> {
        instruments
            .get(&(d.instrument_id.clone(), d.symbol.clone()))
            .and_then(Option::as_ref)
    };

    // V-*: every draft, every field error.
    let mut details = std::collections::BTreeMap::new();
    for d in drafts {
        let errors = validate_fields(
            d,
            &ValidationContext {
                instrument: instrument_of(d),
                now,
            },
        );
        for (field, message) in errors {
            details.insert(format!("{}.{field}", d.draft_id), message);
        }
    }
    if !details.is_empty() {
        return Err(AppError::new(ErrorKind::Validation, MSG_DRAFTS_INVALID).with_details(details));
    }

    // S-7/S-9/S-10: plan per instrument in batch order (earlier drafts count as open
    // orders for later ones).
    let mut groups: Vec<(String, Vec<usize>)> = vec![];
    for (i, d) in drafts.iter().enumerate() {
        let id = instrument_of(d)
            .map(|inst| inst.id.clone())
            .unwrap_or_default();
        match groups.iter_mut().find(|(g, _)| *g == id) {
            Some((_, idx)) => idx.push(i),
            None => groups.push((id, vec![i])),
        }
    }
    let mut plans = vec![None; drafts.len()];
    for (_, idx) in &groups {
        let first = &drafts[idx[0]];
        let inst = instrument_of(first)
            .ok_or_else(|| AppError::internal("Validated draft without an instrument."))?;
        let holdings =
            Holdings::for_instrument(&ctx.positions, &ctx.open_orders, &inst.id, &inst.symbol)?;
        // Rule 201 and the borrow rate never block and `PreviewResult` carries no short
        // analysis, so preview doesn't fetch them (the ticket's `validate_order` does, from
        // a fresh snapshot, and the broker applies Rule 201 itself).
        let eligibility = ShortEligibility::new(Some(inst), Some(ctx.margin_type), None, None);
        let qtys: Vec<DraftQty> = idx
            .iter()
            .map(|&i| {
                let d = &drafts[i];
                quantity(d)
                    .map(|q| DraftQty {
                        side: d.side,
                        quantity: q,
                    })
                    .ok_or_else(|| AppError::internal("Validated draft without a quantity."))
            })
            .collect::<Result<_, _>>()?;
        for (plan, &i) in plan_batch(&qtys, holdings, &eligibility, SHORTS_ENABLED)?
            .into_iter()
            .zip(idx)
        {
            plans[i] = Some(plan);
        }
    }

    // Guided mode (SAFETY.md §9.2): the N-rules from fresh data, before anything is
    // built or previewed. A block fails the whole preview.
    let guided = if guided_mode {
        let inputs = deps.store.guided_inputs()?;
        let rule_drafts = drafts
            .iter()
            .map(|d| {
                instrument_of(d)
                    .map(|instrument| RuleDraft {
                        draft: d,
                        instrument,
                    })
                    .ok_or_else(|| AppError::internal("Validated draft without an instrument."))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let check =
            guided::check_batch(api, inputs, account_id, now, &ctx, &balances, &rule_drafts)
                .await?;
        // N-2 belt and braces: the short analysis itself must open no short either, so a
        // drift between the rules' holdings arithmetic and `plan_batch` can't send one.
        refuse_guided_shorts(drafts, &plans)?;
        Some(GuidedStored::new(check))
    } else {
        None
    };

    // Build the exact requests (S-11 client IDs), refusing blocked shorts.
    let mut built: Vec<(usize, BuiltLeg)> = vec![];
    for (i, d) in drafts.iter().enumerate() {
        let plan = plans[i]
            .as_ref()
            .ok_or_else(|| AppError::internal("Draft wasn't planned."))?;
        if let Some(reason) = plan.blocked() {
            return Err(reason.to_error(&d.symbol));
        }
        if plan.legs.is_empty() {
            return Err(AppError::internal("Draft has nothing to send."));
        }
        for leg in &plan.legs {
            built.push((i, build_leg(d, leg)?));
        }
    }
    if built.len() > MAX_BATCH {
        return Err(limit_error());
    }

    // POST …/orders/preview: sends nothing (no guard needed, S-1).
    let body = Value::Array(built.iter().map(|(_, b)| b.request_json.clone()).collect());
    let env = api
        .send_json(
            Method::POST,
            &format!("/v1/accounts/{account_id}/orders/preview"),
            Some(body),
            None,
            PREVIEW_TIMEOUT,
        )
        .await?;
    let request_id = env.request_id().map(str::to_owned);
    if env.http_status >= 400 {
        let message = env.error.as_ref().map_or_else(
            || "ClearStreet couldn't preview these orders.".to_string(),
            |e| e.message.clone(),
        );
        tracing::warn!(status = env.http_status, request_id = ?request_id, "preview rejected");
        let e = AppError::api(message).with_http_status(env.http_status);
        return Err(match request_id {
            Some(id) => e.with_request_id(id),
            None => e,
        });
    }
    let entries: Vec<OrderPreviewEntry> = match env.data {
        Some(data) if !data.is_null() => serde_json::from_value(data)?,
        _ => vec![],
    };

    let mut orders = Vec::with_capacity(built.len());
    for (pos, (i, b)) in built.into_iter().enumerate() {
        // Spec: one result per order, in request order, each echoing its `id`.
        let entry = entries
            .iter()
            .find(|e| e.id.as_deref() == Some(b.client_order_id.as_str()))
            .or_else(|| entries.get(pos).filter(|e| e.id.is_none()));
        let outcome = match entry.map(|e| &e.outcome) {
            Some(OrderPreviewOutcome::Preview { preview }) => {
                PreviewOutcome::Ready(PreviewFigures {
                    net_amount: preview.amount.net_amount,
                    gross_amount: preview.amount.gross_amount,
                    buying_power_before: preview.buying_power.before,
                    buying_power_after: preview.buying_power.after,
                    buying_power_change: preview.buying_power.change,
                    equity_after: preview.equity.after,
                    warnings: preview
                        .errors
                        .iter()
                        .map(|w| PreviewWarning {
                            error_type: w.error_type.clone(),
                            description: w.description.clone(),
                        })
                        .collect(),
                })
            }
            Some(OrderPreviewOutcome::Error { error }) => PreviewOutcome::Rejected {
                error_type: preview_error_type(error),
                message: error.message.clone(),
            },
            None => PreviewOutcome::Rejected {
                error_type: "NO_PREVIEW".to_string(),
                message: "ClearStreet returned no preview for this order.".to_string(),
            },
        };
        orders.push(StoredOrder {
            client_order_id: b.client_order_id,
            draft_id: drafts[i].draft_id.clone(),
            leg_draft: b.leg_draft,
            request: b.request,
            request_json: b.request_json,
            summary: b.summary,
            dialog_line: b.dialog_line,
            outcome,
        });
    }

    let batch = deps
        .store
        .insert_if_current_guided(generation, account_id, orders, guided, journal)?;
    if let Some(db) = &deps.db {
        audit::record(
            db,
            audit::entry(
                AuditAction::Preview,
                Some(account_id),
                Some(batch.token.clone()),
                batch
                    .orders
                    .iter()
                    .map(|o| o.client_order_id.clone())
                    .collect(),
                batch
                    .orders
                    .iter()
                    .map(|o| o.summary.as_str())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ),
            "ok",
            request_id,
        )
        .await;
    }
    Ok(result_of(&batch))
}

/// The IPC view of a stored batch.
pub fn result_of(batch: &StoredBatch) -> PreviewResult {
    let entries: Vec<PreviewEntry> = batch
        .orders
        .iter()
        .map(|o| match &o.outcome {
            PreviewOutcome::Ready(f) => PreviewEntry::Ready(ReadyEntry {
                client_order_id: o.client_order_id.clone(),
                draft_id: o.draft_id.clone(),
                ok: true,
                summary: o.summary.clone(),
                net_amount: f.net_amount,
                gross_amount: f.gross_amount,
                buying_power_after: f.buying_power_after,
                buying_power_change: f.buying_power_change,
                equity_after: f.equity_after,
                errors: f.warnings.clone(),
            }),
            PreviewOutcome::Rejected {
                error_type,
                message,
            } => PreviewEntry::Rejected(RejectedEntry {
                client_order_id: o.client_order_id.clone(),
                draft_id: o.draft_id.clone(),
                ok: false,
                summary: o.summary.clone(),
                error_type: error_type.clone(),
                error_message: message.clone(),
            }),
        })
        .collect();
    let ready_count = batch.orders.iter().filter(|o| o.is_ready()).count();
    PreviewResult {
        token: batch.token.clone(),
        expires_at: batch.expires_at.to_rfc3339(),
        rejected_count: entries.len() - ready_count,
        ready_count,
        entries,
        guided: batch.guided.as_ref().map(GuidedStored::info),
    }
}

#[cfg(test)]
pub(crate) mod test_support {
    use super::*;

    /// A store that records what it emitted.
    pub fn store() -> (Arc<PreviewStore>, Arc<Mutex<Vec<PreviewInvalidated>>>) {
        let seen = Arc::new(Mutex::new(vec![]));
        let s = seen.clone();
        let store = Arc::new(PreviewStore::new(
            Arc::new(move |e| s.lock().expect("lock").push(e.clone())),
            // Real money: the S-tests exercise the gate as Pro / Guided Real.
            Arc::new(MoneyGate::open()),
        ));
        (store, seen)
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::store;
    use super::*;
    use crate::clearstreet::models::{OrderType, PositionIntent};
    use crate::orders::draft::tests::limit_buy;
    use crate::pollers::orders::OPEN_STATUSES;
    use crate::testing::fake_api::{
        AAPL_ID, ACCOUNT, FakeApi, PreviewBehaviour, XLE_ID, order, position,
    };
    use rust_decimal_macros::dec;

    fn draft(id: &str, symbol: &str, side: Side, qty: &str) -> OrderDraft {
        OrderDraft {
            draft_id: id.into(),
            symbol: symbol.into(),
            side,
            quantity: qty.into(),
            ..limit_buy()
        }
    }

    async fn preview(
        api: &FakeApi,
        store: &PreviewStore,
        drafts: &[OrderDraft],
    ) -> Result<PreviewResult, AppError> {
        preview_batch(
            &PreviewDeps {
                api,
                store,
                db: None,
            },
            ACCOUNT,
            drafts,
            Utc::now(),
        )
        .await
    }

    fn ready(e: &PreviewEntry) -> &ReadyEntry {
        match e {
            PreviewEntry::Ready(r) => r,
            PreviewEntry::Rejected(r) => panic!("rejected: {r:?}"),
        }
    }

    #[tokio::test]
    async fn n9_practice_blocks_real_preview() {
        use crate::mode::Money;
        use crate::safety::money::PRACTICE_MONEY_MESSAGE;
        let api = FakeApi::new();
        let (store, _) = store();
        store.money_gate().set(Money::Practice);
        let err = preview(&api, &store, &[draft("d1", "AAPL", Side::Buy, "1")])
            .await
            .expect_err("practice");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, PRACTICE_MONEY_MESSAGE);
        assert!(api.calls().is_empty(), "nothing asked of ClearStreet");
        assert!(store.is_empty());

        // Switched to Practice while the preview was in flight: nothing is stored.
        store.money_gate().set(Money::Real);
        let generation = store.begin_preview().expect("real");
        store.money_gate().set(Money::Practice);
        assert_eq!(
            store
                .insert_if_current(generation, ACCOUNT, vec![])
                .expect_err("practice")
                .message,
            PRACTICE_MONEY_MESSAGE
        );
        assert!(store.is_empty());
    }

    /// Review nit (N-2 belt and braces): in Guided mode any draft whose short analysis
    /// opens a short fails with `guided_no_short`'s message, even if the rules missed it;
    /// a SELL within the long passes.
    #[test]
    fn n2_guided_second_check_refuses_any_short_qty() {
        let holdings = Holdings {
            long_held: dec!(5),
            ..Holdings::default()
        };
        let elig = ShortEligibility::default();
        let sell = |q| DraftQty {
            side: Side::Sell,
            quantity: q,
        };
        let draft = OrderDraft {
            side: Side::Sell,
            quantity: "8".into(),
            ..limit_buy()
        };
        let over = vec![Some(plan_draft(
            sell(dec!(8)),
            &holdings,
            &elig,
            SHORTS_ENABLED,
        ))];
        let err = refuse_guided_shorts(std::slice::from_ref(&draft), &over).expect_err("short");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "Guided mode can't sell more than you own. You own 5 of AAPL."
        );
        let within = vec![Some(plan_draft(
            sell(dec!(5)),
            &holdings,
            &elig,
            SHORTS_ENABLED,
        ))];
        refuse_guided_shorts(std::slice::from_ref(&draft), &within).expect("within the long");
    }

    /// N-1 / D-N4 (N3-02): Pro mode is today's gate. A STOP order previews exactly as
    /// before (no N-rule, no extra read, no `guided`); the same draft in Guided mode is
    /// blocked with `guided_order_type` before ClearStreet's preview is called.
    #[tokio::test]
    async fn n1_pro_mode_unchanged_allows_stop_order() {
        let stop = OrderDraft {
            order_type: OrderType::Stop,
            limit_price: None,
            stop_price: Some("90".into()),
            ..draft("d1", "AAPL", Side::Sell, "1")
        };
        let api = FakeApi::new().with_positions(vec![position("AAPL", AAPL_ID, "5", true)]);
        let (store, _) = store();
        let res = preview(&api, &store, std::slice::from_ref(&stop))
            .await
            .expect("Pro: stop order previews");
        assert_eq!(res.ready_count, 1);
        assert!(res.guided.is_none());
        let sent = api.calls_to(Method::POST, "/orders/preview");
        assert_eq!(sent.len(), 1);
        let body = sent[0].body.as_ref().expect("body");
        assert_eq!(body[0]["order_type"], "STOP");
        assert_eq!(
            api.calls()
                .iter()
                .filter(|c| c.method == Method::GET)
                .map(|c| c.path.as_str())
                .filter(|p| p.ends_with("/calendars/market-hours")
                    || p.ends_with("/executions")
                    || p.ends_with("/market-data/snapshot"))
                .count(),
            0,
            "no Guided reads in Pro mode"
        );

        let api = FakeApi::new().with_positions(vec![position("AAPL", AAPL_ID, "5", true)]);
        let guided = crate::safety::guided::test_support::guided_store();
        let err = preview(&api, &guided, &[stop])
            .await
            .expect_err("Guided: stop blocked");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, "Guided mode uses limit or market orders only.");
        assert!(api.calls_to(Method::POST, "/orders/preview").is_empty());
        assert!(guided.is_empty());
    }

    #[tokio::test]
    async fn s11_client_id_format_and_sent_as_id_field() {
        let api = FakeApi::new();
        let (store, _) = store();
        let res = preview(&api, &store, &[draft("d1", "AAPL", Side::Buy, "1")])
            .await
            .expect("preview");
        let id = &ready(&res.entries[0]).client_order_id;
        assert_eq!(id.len(), 39, "{id}");
        assert!(id.starts_with("ip-"));
        let uuid = Uuid::parse_str(&id[3..]).expect("uuid");
        assert_eq!(uuid.get_version_num(), 7);

        let calls = api.calls_to(Method::POST, "/orders/preview");
        assert_eq!(calls.len(), 1);
        assert!(!calls[0].guarded, "preview never needs a guard");
        let body = calls[0].body.as_ref().expect("body");
        assert_eq!(body[0]["id"], serde_json::json!(id));
        assert_eq!(body[0]["position_intent"], "OPEN");

        // The stored request is the exact JSON that was previewed.
        let batch = store.begin_submit(&res.token, ACCOUNT).expect("valid");
        assert_eq!(batch.orders[0].request_json, body[0]);
        assert_eq!(batch.orders[0].client_order_id, *id);
    }

    #[tokio::test]
    async fn s11_every_leg_gets_its_own_id() {
        let api = FakeApi::new().with_positions(vec![position("XLE", XLE_ID, "10", false)]);
        let (store, _) = store();
        // BUY 30 while short 10: CLOSE 10 + OPEN 20 (S-10).
        let res = preview(&api, &store, &[draft("d1", "XLE", Side::Buy, "30")])
            .await
            .expect("preview");
        assert_eq!(res.entries.len(), 2);
        let a = ready(&res.entries[0]);
        let b = ready(&res.entries[1]);
        assert_ne!(a.client_order_id, b.client_order_id);
        assert!(a.summary.ends_with("\u{b7} CLOSE"), "{}", a.summary);
        assert!(b.summary.ends_with("\u{b7} OPEN"), "{}", b.summary);
        assert_eq!(a.draft_id, "d1");
        assert_eq!(b.draft_id, "d1");
    }

    #[tokio::test]
    async fn s8_positions_and_open_orders_are_fetched_fresh_in_preview() {
        let api = FakeApi::new().with_positions(vec![position("AAPL", AAPL_ID, "100", true)]);
        let (store, _) = store();
        let cache = ContextCache::new();
        // validate_order sees 100 long (and caches it).
        let v = validate_order(
            &api,
            &cache,
            ACCOUNT,
            &draft("d1", "AAPL", Side::Sell, "40"),
            Utc::now(),
        )
        .await
        .expect("validate");
        assert!(v.ok);
        assert_eq!(v.planned[0].position_intent, PositionIntent::Close);

        // The position is sold elsewhere and an open SELL appears; the cache doesn't know.
        api.set_positions(vec![position("AAPL", AAPL_ID, "40", true)]);
        api.set_open_orders(vec![order("ip-other", "AAPL", "SELL", "40", "NEW")]);
        let before = api.calls_to(Method::GET, "/positions").len();
        // Fresh data: nothing is left to close, so the whole SELL opens an (easy-to-borrow)
        // short instead of closing the long the cache still shows.
        let res = preview(&api, &store, &[draft("d1", "AAPL", Side::Sell, "40")])
            .await
            .expect("an allowed short");
        assert_eq!(res.entries.len(), 1);
        let batch = store.begin_submit(&res.token, ACCOUNT).expect("valid");
        assert_eq!(
            batch.orders[0].request.position_intent,
            Some(PositionIntent::Open)
        );
        assert_eq!(
            api.calls_to(Method::GET, "/positions").len(),
            before + 1,
            "fresh positions"
        );
        let open = api.calls_to(Method::GET, "/v1/accounts/19816/orders");
        let q = &open.last().expect("open orders fetched").query;
        assert!(
            q.iter()
                .any(|(k, v)| k == "status" && *v == OPEN_STATUSES.join(","))
        );
        // Preview never fetches Rule 201 / borrow rate (no consumer; validate_order does).
        assert!(
            api.calls_to(Method::GET, "/market-data/snapshot")
                .is_empty()
        );
        assert!(api.calls().iter().all(|c| !c.path.contains("/locates/")));
    }

    #[tokio::test]
    async fn s8_open_sell_orders_count_in_preview() {
        let api = FakeApi::new()
            .with_positions(vec![position("AAPL", AAPL_ID, "100", true)])
            .with_open_orders(vec![order("ip-o", "AAPL", "SELL", "60", "NEW")]);
        let (store, _) = store();
        // 100 long − 60 already selling = 40 closable.
        let res = preview(&api, &store, &[draft("d1", "AAPL", Side::Sell, "40")])
            .await
            .expect("ok");
        assert_eq!(res.entries.len(), 1);
        let batch = store.begin_submit(&res.token, ACCOUNT).expect("valid");
        assert_eq!(
            batch.orders[0].request.position_intent,
            Some(PositionIntent::Close)
        );
        assert_eq!(batch.orders[0].request.quantity, dec!(40));
    }

    #[tokio::test]
    async fn s14_batch_over_50_rejected() {
        let api = FakeApi::new();
        let (store, _) = store();
        let drafts: Vec<OrderDraft> = (0..51)
            .map(|i| draft(&format!("d{i}"), "AAPL", Side::Buy, "1"))
            .collect();
        let err = preview(&api, &store, &drafts).await.expect_err("51");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(err.message, "Batches are limited to 50 orders.");
        assert!(api.calls().is_empty(), "rejected before any request");

        // 50 is fine.
        let res = preview(&api, &store, &drafts[..50]).await.expect("50");
        assert_eq!(res.ready_count, 50);

        let err = preview(&api, &store, &[]).await.expect_err("empty");
        assert_eq!(err.kind, ErrorKind::Validation);
    }

    #[tokio::test]
    async fn s14_limit_applies_after_splitting() {
        // 49 AAPL buys + BUY 2 XLE while short 1 (CLOSE 1 + OPEN 1) = 51 orders.
        let api = FakeApi::new().with_positions(vec![position("XLE", XLE_ID, "1", false)]);
        let (store, _) = store();
        let mut drafts: Vec<OrderDraft> = (0..49)
            .map(|i| draft(&format!("d{i}"), "AAPL", Side::Buy, "1"))
            .collect();
        drafts.push(draft("x", "XLE", Side::Buy, "2"));
        let err = preview(&api, &store, &drafts)
            .await
            .expect_err("51 after split");
        assert_eq!(err.message, MSG_BATCH_LIMIT);
        assert!(api.calls_to(Method::POST, "/orders/preview").is_empty());
    }

    #[tokio::test]
    async fn preview_reports_field_errors_per_draft() {
        let api = FakeApi::new();
        let (store, _) = store();
        let mut bad = draft("d2", "AAPL", Side::Buy, "0");
        bad.limit_price = None;
        let err = preview(&api, &store, &[draft("d1", "AAPL", Side::Buy, "1"), bad])
            .await
            .expect_err("invalid");
        assert_eq!(err.kind, ErrorKind::Validation);
        let details = err.details.expect("details");
        assert_eq!(details["d2.quantity"], "Enter a quantity greater than 0.");
        assert_eq!(details["d2.limitPrice"], "Required for limit orders.");
        assert!(!details.contains_key("d1.quantity"));
        let unknown = preview(&api, &store, &[draft("d1", "NOPE", Side::Buy, "1")])
            .await
            .expect_err("unknown symbol");
        assert_eq!(
            unknown.details.expect("details")["d1.symbol"],
            "Choose a tradable symbol."
        );
        assert!(store.is_empty());
    }

    #[tokio::test]
    async fn preview_error_entries_are_not_ready() {
        let api = FakeApi::new().with_preview(PreviewBehaviour::ErrorFor(vec!["XLE".into()]));
        let (store, _) = store();
        let res = preview(
            &api,
            &store,
            &[
                draft("d1", "AAPL", Side::Buy, "2"),
                draft("d2", "XLE", Side::Buy, "1"),
            ],
        )
        .await
        .expect("preview");
        assert_eq!((res.ready_count, res.rejected_count), (1, 1));
        let r = ready(&res.entries[0]);
        assert_eq!(r.net_amount, dec!(201.00));
        assert_eq!(r.buying_power_change, dec!(-201.00));
        match &res.entries[1] {
            PreviewEntry::Rejected(e) => {
                assert_eq!(e.error_type, "400");
                assert_eq!(e.error_message, "Security not found: XLE");
                assert_eq!(e.draft_id, "d2");
            }
            other => panic!("{other:?}"),
        }
        let batch = store.begin_submit(&res.token, ACCOUNT).expect("valid");
        assert_eq!(batch.ready_orders().len(), 1);
    }

    #[tokio::test]
    async fn preview_entry_json_matches_ipc_md() {
        let api = FakeApi::new().with_preview(PreviewBehaviour::ErrorFor(vec!["XLE".into()]));
        let (store, _) = store();
        let res = preview(
            &api,
            &store,
            &[
                draft("d1", "AAPL", Side::Buy, "1"),
                draft("d2", "XLE", Side::Buy, "1"),
            ],
        )
        .await
        .expect("preview");
        let v = serde_json::to_value(&res).expect("json");
        assert!(v["token"].as_str().is_some());
        assert!(v["expiresAt"].as_str().is_some());
        assert_eq!(v["readyCount"], 1);
        assert_eq!(v["rejectedCount"], 1);
        let ok = &v["entries"][0];
        assert_eq!(ok["ok"], true);
        assert_eq!(ok["netAmount"], "100.50");
        for k in [
            "clientOrderId",
            "draftId",
            "summary",
            "grossAmount",
            "buyingPowerAfter",
            "buyingPowerChange",
            "equityAfter",
            "errors",
        ] {
            assert!(ok.get(k).is_some(), "{k}");
        }
        let bad = &v["entries"][1];
        assert_eq!(bad["ok"], false);
        assert_eq!(bad["errorType"], "400");
        assert!(bad["errorMessage"].as_str().is_some());
    }

    #[tokio::test]
    async fn preview_http_error_is_an_api_error_and_stores_nothing() {
        let api = FakeApi::new().with_preview(PreviewBehaviour::Fail(AppError::server()));
        let (store, _) = store();
        let err = preview(&api, &store, &[draft("d1", "AAPL", Side::Buy, "1")])
            .await
            .expect_err("5xx");
        assert_eq!(err.kind, ErrorKind::Server);
        assert!(store.is_empty());
    }

    #[tokio::test]
    async fn validate_order_reports_fields_short_and_plan() {
        let api = FakeApi::new().with_positions(vec![position("XLE", XLE_ID, "40", true)]);
        let cache = ContextCache::new();
        let v = validate_order(
            &api,
            &cache,
            ACCOUNT,
            &draft("d1", "XLE", Side::Sell, "100"),
            Utc::now(),
        )
        .await
        .expect("validate");
        assert!(v.ok, "an easy-to-borrow short in a margin account");
        assert!(v.field_errors.is_empty());
        assert_eq!(v.planned.len(), 2, "split: CLOSE 40 + OPEN 60");
        assert_eq!(v.planned[0].position_intent, PositionIntent::Close);
        assert_eq!(v.planned[1].position_intent, PositionIntent::Open);
        let short = v.short.expect("analysis");
        assert_eq!(short.short_qty, dec!(60));
        assert_eq!(short.close_qty, dec!(40));
        assert!(short.allowed);
        // The fake has no snapshot and no cached rate: unknown, still allowed.
        assert_eq!(short.rule201, None);
        assert_eq!(short.borrow_rate, None);

        let mut market = draft("d2", "XLE", Side::Sell, "40");
        market.order_type = OrderType::Market;
        let v = validate_order(&api, &cache, ACCOUNT, &market, Utc::now())
            .await
            .expect("ok");
        assert!(v.ok);
        assert_eq!(v.planned.len(), 1);
        assert_eq!(v.planned[0].summary, "SELL 40 XLE MKT DAY \u{b7} CLOSE");
        let json = serde_json::to_value(&v).expect("json");
        assert_eq!(json["planned"][0]["quantity"], "40");
        assert_eq!(json["planned"][0]["positionIntent"], "CLOSE");
        assert_eq!(json["short"]["closeQty"], "40");

        let mut bad = draft("d3", "", Side::Buy, "abc");
        bad.limit_price = None;
        let v = validate_order(&api, &cache, ACCOUNT, &bad, Utc::now())
            .await
            .expect("never errors");
        assert!(!v.ok);
        assert_eq!(v.field_errors["symbol"], "Choose a tradable symbol.");
        assert_eq!(
            v.field_errors["quantity"],
            "Enter a quantity greater than 0."
        );
        assert!(v.short.is_none());
    }

    #[tokio::test]
    async fn validate_order_uses_its_cache() {
        let api = FakeApi::new();
        let cache = ContextCache::new();
        for _ in 0..3 {
            validate_order(
                &api,
                &cache,
                ACCOUNT,
                &draft("d1", "AAPL", Side::Buy, "1"),
                Utc::now(),
            )
            .await
            .expect("ok");
        }
        assert_eq!(api.calls_to(Method::GET, "/v1/instruments/AAPL").len(), 1);
        assert_eq!(api.calls_to(Method::GET, "/positions").len(), 1);
    }

    #[tokio::test]
    async fn instrument_id_must_match_the_symbol_sent() {
        let api = FakeApi::new();
        let (store, _) = store();
        let mut d = draft("d1", "AAPL", Side::Buy, "1");
        d.instrument_id = Some(XLE_ID.into());
        let err = preview(&api, &store, &[d]).await.expect_err("mismatch");
        assert_eq!(
            err.details.expect("details")["d1.symbol"],
            "Choose a tradable symbol."
        );
    }

    // ---- Shorts (P6-03, SAFETY.md §3, TESTING.md §6 step 5) ----

    const GME_ID: &str = "c3c4c5c6-d3d4-e3e4-f3f4-f5f6f7f8f9fa";
    const OSI: &str = "TSLA  270115C00250000";
    const OSI_ID: &str = "d4d5d6d7-e4e5-f4f5-a4a5-a6a7a8a9aaab";

    fn gme_htb() -> serde_json::Value {
        let mut v = crate::testing::fake_api::instrument("GME", GME_ID);
        v["shortable_attribute"] = serde_json::json!("HARD_TO_BORROW");
        v
    }

    fn tsla_call() -> serde_json::Value {
        let mut v = crate::testing::fake_api::instrument(OSI, OSI_ID);
        v["instrument_type"] = serde_json::json!("OPTION");
        v["is_fractionable"] = serde_json::json!(false);
        v["shortable_attribute"] = serde_json::json!("NOT_SHORTABLE");
        v
    }

    async fn validate(api: &FakeApi, d: &OrderDraft) -> ValidationResult {
        validate_order(api, &ContextCache::new(), ACCOUNT, d, Utc::now())
            .await
            .expect("validate")
    }

    fn market_fact_calls(api: &FakeApi) -> (usize, usize) {
        let calls = api.calls();
        (
            calls
                .iter()
                .filter(|c| c.path.ends_with("/market-data/snapshot"))
                .count(),
            calls
                .iter()
                .filter(|c| c.path.starts_with("/v1/locates/rates/"))
                .count(),
        )
    }

    #[tokio::test]
    async fn s7_adding_to_a_short_shows_fresh_rule201_and_borrow_rate() {
        // Mock smoke step 5: hold −40 XLE, SELL 100 → adds a short of 100.
        let api = FakeApi::new()
            .with_positions(vec![position("XLE", XLE_ID, "40", false)])
            .with_snapshot(XLE_ID, Some(false))
            .with_borrow_rate(XLE_ID, "0.0030");
        let cache = ContextCache::new();
        let d = draft("d1", "XLE", Side::Sell, "100");
        let v = validate_order(&api, &cache, ACCOUNT, &d, Utc::now())
            .await
            .expect("validate");
        assert!(v.ok);
        assert_eq!(v.planned.len(), 1);
        assert_eq!(v.planned[0].position_intent, PositionIntent::Open);
        let s = v.short.clone().expect("analysis");
        assert!(s.allowed);
        assert_eq!((s.short_qty, s.close_qty), (dec!(100), dec!(0)));
        assert_eq!(s.rule201, Some(false));
        assert_eq!(s.borrow_rate, Some(dec!(0.3)));
        let json = serde_json::to_value(&v).expect("json");
        assert_eq!(json["short"]["borrowRate"], "0.3");
        assert_eq!(json["short"]["rule201"], false);

        // The snapshot is asked for this instrument only, and again on the next validate
        // (fresh, not cached), while positions come from the 5 s cache.
        let snaps = api.calls_to(Method::GET, "/market-data/snapshot");
        assert_eq!(snaps.len(), 1);
        assert_eq!(
            snaps[0].query,
            vec![("instrument_ids".to_string(), XLE_ID.to_string())]
        );
        validate_order(&api, &cache, ACCOUNT, &d, Utc::now())
            .await
            .expect("again");
        assert_eq!(market_fact_calls(&api), (2, 2));
        assert_eq!(api.calls_to(Method::GET, "/positions").len(), 1);
    }

    #[tokio::test]
    async fn s7_rule201_true_null_and_unknown_warn_but_never_block() {
        let cases: [(FakeApi, Option<bool>); 4] = [
            (FakeApi::new().with_snapshot(XLE_ID, Some(true)), Some(true)),
            (FakeApi::new().with_snapshot(XLE_ID, None), None),
            // No snapshot for the instrument at all.
            (FakeApi::new(), None),
            // The snapshot (and rate) fetch fails.
            (FakeApi::new().fail_market_facts(AppError::server()), None),
        ];
        for (api, want) in cases {
            let v = validate(&api, &draft("d1", "XLE", Side::Sell, "10")).await;
            assert!(v.ok, "{want:?}");
            let s = v.short.expect("analysis");
            assert!(s.allowed);
            assert_eq!(s.rule201, want);
        }
    }

    #[tokio::test]
    async fn s7_borrow_rate_failure_or_absence_does_not_block() {
        for api in [
            FakeApi::new().with_snapshot(XLE_ID, Some(false)),
            FakeApi::new().fail_market_facts(AppError::network("dropped")),
        ] {
            let v = validate(&api, &draft("d1", "XLE", Side::Sell, "10")).await;
            assert!(v.ok);
            let s = v.short.expect("analysis");
            assert_eq!(s.borrow_rate, None);
            let json = serde_json::to_value(&s).expect("json");
            assert!(json.get("borrowRate").is_none(), "absent, not null");
        }
    }

    #[tokio::test]
    async fn short_facts_are_fetched_only_for_an_allowed_short() {
        let api = FakeApi::new()
            .with_positions(vec![position("AAPL", AAPL_ID, "100", true)])
            .with_instrument(gme_htb());
        // A buy, a closing sell, and a blocked short: no snapshot, no rate.
        for d in [
            draft("d1", "AAPL", Side::Buy, "10"),
            draft("d2", "AAPL", Side::Sell, "100"),
            draft("d3", "GME", Side::Sell, "10"),
        ] {
            validate(&api, &d).await;
        }
        assert_eq!(market_fact_calls(&api), (0, 0));
        // A normal preview doesn't fetch them either.
        let (store, _) = store();
        preview(&api, &store, &[draft("d1", "AAPL", Side::Buy, "1")])
            .await
            .expect("preview");
        assert_eq!(market_fact_calls(&api), (0, 0));
    }

    #[tokio::test]
    async fn s7_hard_to_borrow_blocked_in_validate_and_preview() {
        // Mock smoke step 5: SELL 10 GME → blocked (hard to borrow).
        let api = FakeApi::new().with_instrument(gme_htb());
        let v = validate(&api, &draft("d1", "GME", Side::Sell, "10")).await;
        assert!(!v.ok);
        assert!(v.planned.is_empty());
        let s = v.short.expect("analysis");
        assert!(!s.allowed);
        assert_eq!(
            s.block_reason,
            Some(crate::orders::BlockReason::HardToBorrow)
        );
        let (store, _) = store();
        let err = preview(&api, &store, &[draft("d1", "GME", Side::Sell, "10")])
            .await
            .expect_err("blocked");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "Can't short GME: it's hard to borrow (locates aren't supported)."
        );
        assert!(api.calls_to(Method::POST, "/orders/preview").is_empty());
        assert!(store.is_empty());
    }

    #[tokio::test]
    async fn s7_cash_account_blocks_any_short() {
        // Mock smoke step 5: account 22070 (cash) → any short blocked.
        let api = FakeApi::new().with_balances("CashAccountBalances");
        let v = validate(&api, &draft("d1", "XLE", Side::Sell, "1")).await;
        assert!(!v.ok);
        assert_eq!(
            v.short.expect("analysis").block_reason,
            Some(crate::orders::BlockReason::CashAccount)
        );
        let (store, _) = store();
        let err = preview(&api, &store, &[draft("d1", "XLE", Side::Sell, "1")])
            .await
            .expect_err("blocked");
        assert_eq!(err.message, "Can't short XLE: this is a cash account.");
        assert!(api.calls_to(Method::POST, "/orders/preview").is_empty());
        // Buying still works in a cash account.
        preview(&api, &store, &[draft("d1", "XLE", Side::Buy, "1")])
            .await
            .expect("buy");
    }

    #[tokio::test]
    async fn s7_option_writing_blocked_closing_sells_and_buys_allowed() {
        let api = FakeApi::new()
            .with_instrument(tsla_call())
            .with_positions(vec![position(OSI, OSI_ID, "1", true)]);
        let (store, _) = store();

        // Hold 1, sell 3: the whole draft is refused, no partial CLOSE order.
        let v = validate(&api, &draft("d1", OSI, Side::Sell, "3")).await;
        assert!(!v.ok);
        assert!(v.planned.is_empty());
        let s = v.short.expect("analysis for a write");
        assert_eq!(
            s.block_reason,
            Some(crate::orders::BlockReason::OptionWriting)
        );
        assert_eq!((s.close_qty, s.short_qty), (dec!(1), dec!(2)));
        let err = preview(&api, &store, &[draft("d1", OSI, Side::Sell, "3")])
            .await
            .expect_err("writing");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "Can't sell TSLA  270115C00250000 to open: writing options isn't supported in InvestPro."
        );
        assert!(api.calls_to(Method::POST, "/orders/preview").is_empty());

        // Sell the 1 held: a plain CLOSE, no analysis (IPC.md: short null for options).
        let v = validate(&api, &draft("d2", OSI, Side::Sell, "1")).await;
        assert!(v.ok);
        assert!(v.short.is_none());
        assert_eq!(v.planned[0].position_intent, PositionIntent::Close);
        let res = preview(&api, &store, &[draft("d2", OSI, Side::Sell, "1")])
            .await
            .expect("close");
        let batch = store.begin_submit(&res.token, ACCOUNT).expect("valid");
        assert_eq!(
            batch.orders[0].request.symbol.as_deref(),
            Some(OSI),
            "OSI kept exact"
        );
        assert_eq!(
            batch.orders[0].request.position_intent,
            Some(PositionIntent::Close)
        );
        store.cancel_submit(&res.token);

        // Buying to cover a short option position is fine.
        api.set_positions(vec![position(OSI, OSI_ID, "2", false)]);
        let v = validate(&api, &draft("d3", OSI, Side::Buy, "2")).await;
        assert!(v.ok);
        assert!(v.short.is_none());
        assert_eq!(v.planned[0].position_intent, PositionIntent::Close);
        // Nothing about an option fetched Rule 201 or a borrow rate.
        assert_eq!(market_fact_calls(&api), (0, 0));
    }

    // ---- token store (S-6) ----

    async fn one_token(api: &FakeApi, store: &PreviewStore) -> String {
        preview(api, store, &[draft("d1", "AAPL", Side::Buy, "1")])
            .await
            .expect("preview")
            .token
    }

    #[tokio::test(start_paused = true)]
    async fn s6_token_expires_after_60s() {
        let api = FakeApi::new();
        let (store, seen) = store();
        let token = one_token(&api, &store).await;
        tokio::time::advance(Duration::from_secs(59)).await;
        tokio::task::yield_now().await;
        assert!(seen.lock().expect("lock").is_empty());
        assert_eq!(store.len(), 1);

        tokio::time::advance(Duration::from_secs(2)).await;
        tokio::task::yield_now().await;
        assert_eq!(
            seen.lock().expect("lock").clone(),
            vec![PreviewInvalidated {
                token: token.clone(),
                reason: InvalidationReason::Expired
            }]
        );
        let err = store.begin_submit(&token, ACCOUNT).expect_err("expired");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, "Preview expired. Preview again.");
        assert_eq!(
            serde_json::to_value(&seen.lock().expect("lock")[0]).expect("json"),
            serde_json::json!({ "token": token, "reason": "expired" })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn s6_deadline_is_checked_even_before_the_timer_fires() {
        let api = FakeApi::new();
        let (store, _) = store();
        let token = one_token(&api, &store).await;
        let batch = store.begin_submit(&token, ACCOUNT).expect("valid");
        assert!(batch.expires_at > batch.created_at);
        // The dialog stays open past the deadline: consuming fails.
        tokio::time::advance(Duration::from_secs(61)).await;
        let err = store
            .consume(&token, ACCOUNT)
            .expect_err("expired during dialog");
        assert_eq!(err.message, PREVIEW_EXPIRED_MESSAGE);
    }

    #[tokio::test]
    async fn s6_token_single_use() {
        let api = FakeApi::new();
        let (store, _) = store();
        let token = one_token(&api, &store).await;
        store.begin_submit(&token, ACCOUNT).expect("first");
        store.consume(&token, ACCOUNT).expect("used");
        assert_eq!(
            store
                .begin_submit(&token, ACCOUNT)
                .expect_err("reused")
                .kind,
            ErrorKind::Blocked
        );
        assert_eq!(
            store.consume(&token, ACCOUNT).expect_err("reused").kind,
            ErrorKind::Blocked
        );
    }

    #[tokio::test]
    async fn s6_safe_button_keeps_token_and_blocks_concurrent_dialogs() {
        let api = FakeApi::new();
        let (store, _) = store();
        let token = one_token(&api, &store).await;
        store.begin_submit(&token, ACCOUNT).expect("dialog open");
        let err = store
            .begin_submit(&token, ACCOUNT)
            .expect_err("second dialog");
        assert_eq!(err.message, ALREADY_CONFIRMING_MESSAGE);
        // consume without a dialog is impossible.
        store.cancel_submit(&token);
        assert!(store.consume(&token, ACCOUNT).is_err());
        store
            .begin_submit(&token, ACCOUNT)
            .expect("still valid after Cancel");
    }

    #[tokio::test]
    async fn s6_token_rejected_after_account_switch() {
        let api = FakeApi::new();
        let (store, seen) = store();
        store.observe_session(&crate::safety::live::test_support::connected(ACCOUNT));
        let token = one_token(&api, &store).await;
        // Wrong account at submit time.
        assert!(store.begin_submit(&token, 22070).is_err());
        // The session switches account: every token goes.
        store.observe_session(&crate::safety::live::test_support::connected(22070));
        assert!(store.is_empty());
        assert_eq!(
            seen.lock().expect("lock")[0].reason,
            InvalidationReason::Expired
        );
        assert!(store.begin_submit(&token, ACCOUNT).is_err());

        // 401 (expired session) too.
        store.observe_session(&crate::safety::live::test_support::connected(ACCOUNT));
        let token = one_token(&api, &store).await;
        store.observe_session(&SessionState::Expired);
        assert!(store.begin_submit(&token, ACCOUNT).is_err());
    }

    #[tokio::test]
    async fn s6_no_preview_or_submit_while_a_pasted_key_is_checked() {
        let api = FakeApi::new();
        let (store, seen) = store();
        let token = one_token(&api, &store).await;
        let calls_before = api.calls().len();
        let check = store.begin_key_check();
        assert!(store.is_empty(), "tokens dropped");
        assert_eq!(
            seen.lock().expect("lock")[0].reason,
            InvalidationReason::Expired
        );
        let err = preview(&api, &store, &[draft("d1", "AAPL", Side::Buy, "1")])
            .await
            .expect_err("key being checked");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, KEY_CHECK_MESSAGE);
        assert_eq!(
            api.calls().len(),
            calls_before,
            "nothing fetched or previewed"
        );
        let err = store.begin_submit(&token, ACCOUNT).expect_err("blocked");
        assert_eq!(err.message, KEY_CHECK_MESSAGE);
        drop(check);
        one_token(&api, &store).await;
    }

    #[tokio::test]
    async fn s6_preview_in_flight_across_a_session_change_is_not_stored() {
        use crate::safety::live::test_support::connected;
        // Same-account key paste (tokens dropped) while the preview POST is in flight.
        let (st, _) = store();
        st.observe_session(&connected(ACCOUNT));
        let s = st.clone();
        let api = FakeApi::new().during_preview(Box::new(move || {
            drop(s.begin_key_check());
        }));
        let err = preview(&api, &st, &[draft("d1", "AAPL", Side::Buy, "1")])
            .await
            .expect_err("session changed");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, MSG_SESSION_CHANGED);
        assert!(st.is_empty(), "no token stored");

        // Key file locked and unlocked again (same account) meanwhile.
        let (st, _) = store();
        st.observe_session(&connected(ACCOUNT));
        let s = st.clone();
        let api = FakeApi::new().during_preview(Box::new(move || {
            s.observe_session(&SessionState::Locked);
            s.observe_session(&connected(ACCOUNT));
        }));
        let err = preview(&api, &st, &[draft("d1", "AAPL", Side::Buy, "1")])
            .await
            .expect_err("session changed");
        assert_eq!(err.message, MSG_SESSION_CHANGED);
        assert!(st.is_empty());

        // Nothing changed: stored as usual.
        one_token(&FakeApi::new(), &st).await;
        assert_eq!(st.len(), 1);
    }

    #[tokio::test]
    async fn s6_new_preview_replaces_the_old_token() {
        let api = FakeApi::new();
        let (store, seen) = store();
        let first = one_token(&api, &store).await;
        let second = one_token(&api, &store).await;
        assert_ne!(first, second);
        assert!(store.begin_submit(&first, ACCOUNT).is_err());
        assert_eq!(
            seen.lock().expect("lock").clone(),
            vec![PreviewInvalidated {
                token: first,
                reason: InvalidationReason::Edited
            }]
        );
        assert!(store.begin_submit(&second, ACCOUNT).is_ok());
    }

    /// TESTING.md §6 step 5 over HTTP against the local mock (`pnpm mock`, port 4011), with
    /// the real client and rate limiter. Ignored by default (needs the mock running):
    /// `cargo test mock_smoke -- --ignored`. Only GETs and `POST …/orders/preview` (which
    /// sends nothing); never compiled into a prod-feature build, never pointed elsewhere.
    #[cfg(not(feature = "prod"))]
    #[tokio::test]
    #[ignore = "needs `pnpm mock` on localhost:4011"]
    async fn mock_smoke_step5_shorts_over_http() {
        use crate::clearstreet::client::HttpClient;
        use crate::clearstreet::rate_limit::RateLimiter;
        use crate::orders::BlockReason;
        use secrecy::SecretString;

        assert_eq!(crate::config::BASE_URL, "http://localhost:4011");
        // Another local mock port may be given (e.g. when 4011 is taken), but only a
        // loopback http:// URL: this test never talks to anything else.
        let base = std::env::var("INVESTPRO_SMOKE_MOCK_URL")
            .unwrap_or_else(|_| crate::config::BASE_URL.to_string());
        assert!(
            base.starts_with("http://localhost:") || base.starts_with("http://127.0.0.1:"),
            "local mock only: {base}"
        );
        let api = HttpClient::new(
            &base,
            Arc::new(|| Some(SecretString::from("mock-key".to_string()))),
            Arc::new(RateLimiter::default()),
        )
        .expect("client");
        const MARGIN: i64 = 19816;
        const CASH: i64 = 22070;
        let validate = |account: i64, d: OrderDraft| {
            let api = &api;
            async move {
                validate_order(api, &ContextCache::new(), account, &d, Utc::now())
                    .await
                    .expect("validate")
            }
        };

        // SELL 100 XLE while short 40: adds a short of 100, allowed, with Rule 201 (seeded
        // false) and the borrow rate (0.0030 → 0.3 %).
        let v = validate(MARGIN, draft("d1", "XLE", Side::Sell, "100")).await;
        let s = v.short.clone().expect("analysis");
        assert!(v.ok && s.allowed, "{v:?}");
        assert_eq!((s.short_qty, s.close_qty), (dec!(100), dec!(0)));
        assert_eq!(s.rule201, Some(false));
        assert_eq!(s.borrow_rate, Some(dec!(0.3)));
        let (store, _) = store();
        let deps = PreviewDeps {
            api: &api,
            store: &store,
            db: None,
        };
        let res = preview_batch(
            &deps,
            MARGIN,
            &[draft("d1", "XLE", Side::Sell, "100")],
            Utc::now(),
        )
        .await
        .expect("preview");
        assert_eq!(res.entries.len(), 1);
        let batch = store.begin_submit(&res.token, MARGIN).expect("stored");
        assert_eq!(
            batch.orders[0].request.position_intent,
            Some(PositionIntent::Open)
        );
        store.cancel_submit(&res.token);

        // SELL 10 GME: hard to borrow → blocked, in validate and in preview.
        let v = validate(MARGIN, draft("d2", "GME", Side::Sell, "10")).await;
        assert_eq!(
            v.short.expect("analysis").block_reason,
            Some(BlockReason::HardToBorrow)
        );
        let err = preview_batch(
            &deps,
            MARGIN,
            &[draft("d2", "GME", Side::Sell, "10")],
            Utc::now(),
        )
        .await
        .expect_err("blocked");
        assert_eq!(
            err.message,
            "Can't short GME: it's hard to borrow (locates aren't supported)."
        );

        // Account 22070 (cash): any short blocked.
        let v = validate(CASH, draft("d3", "XLE", Side::Sell, "1")).await;
        assert_eq!(
            v.short.expect("analysis").block_reason,
            Some(BlockReason::CashAccount)
        );

        // Selling the seeded option contract beyond the 2 held long is writing.
        let osi = "TSLA  270115C00250000";
        let v = validate(MARGIN, draft("d4", osi, Side::Sell, "3")).await;
        assert_eq!(
            v.short.expect("analysis").block_reason,
            Some(BlockReason::OptionWriting)
        );
        let v = validate(MARGIN, draft("d5", osi, Side::Sell, "2")).await;
        assert!(v.ok && v.short.is_none(), "{v:?}");
    }
}
