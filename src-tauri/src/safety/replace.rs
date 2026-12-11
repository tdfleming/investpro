//! `preview_replace` and `submit_replace` (SAFETY.md S-2, S-4, S-12, S-16, §5; UI_SPEC
//! §5.4 "Replace", §6.3 "Replace"; IPC.md).
//!
//! `preview_replace(orderId, changes)` reads the order fresh (GET), validates the changes
//! against its type, re-runs the short checks when a SELL's quantity goes up (S-7, see
//! [`check_sell_increase`]), builds the exact `PATCH` body and stores it under a one-time token
//! (60 s, single use, one live token at a time, dropped on any account switch). It sends
//! nothing. Like batch previews it is refused while a pasted key is being validated, and a
//! token is tied to the [`PreviewStore`] generation: a session change while the preview is
//! in flight stores nothing ("Session changed. Preview again."), and any later session
//! change (account switch, key paste, 401) makes the token unusable.
//!
//! `submit_replace(token)`:
//! 1. Live trading must be on for the account (S-2: only cancels are exempt).
//! 2. The token must exist, be unused, unexpired and for the same account.
//! 3. Native dialog `Replace this order?` with `Before:` / `After:` (S-4); the safe button
//!    sends nothing and leaves the token valid until it expires.
//! 4. Live trading and the account are checked again; the token is consumed; `audit_log`
//!    `replace` is written **before** the call.
//! 5. One `PATCH` with exactly the stored body (S-12). Right before it leaves the app the
//!    client checks again: live trading on for the account, same account selected, token
//!    generation current, plus its app-wide checks (session connected, no key under
//!    validation, no 429 pause). If any fails nothing was sent (`blocked` message, never
//!    `outcome_unknown`). 4xx → ClearStreet's message.
//!    Timeout / 5xx / dropped connection → the order is read again (GET) and its real
//!    status reported as `outcome_unknown`; the PATCH is never repeated.
//!
//! The real API answers `PENDING_REPLACE`; the Prism mock answers `NEW`. Both are
//! returned as the `Order`; the orders poller shows what happens next.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::time::Instant;
use uuid::Uuid;

use super::cancel::{Answer, ask, classify, fetch_order, not_sent, status_text, unknown_outcome};
use super::trading;
use crate::checked;
use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{
    Instrument, Order, OrderStatus, OrderType, PositionIntent, ReplaceOrderRequest, SecurityType,
    Side, TrailingOffsetType,
};
use crate::commands::market::fetch_instrument;
use crate::db::{AuditAction, Db};
use crate::error::{AppError, ErrorKind};
use crate::guided::rules::refuse_replace;
use crate::orders::summary::existing_order_line;
use crate::orders::validate::looks_like_osi;
use crate::orders::{
    BlockReason, DraftQty, Holdings, SHORTS_ENABLED, ShortEligibility, plan_draft,
};
use crate::safety::audit;
use crate::safety::dialog::ConfirmDialog;
use crate::safety::live::LiveTrading;
use crate::safety::preview::{PreviewStore, fetch_account_context};
use crate::session::SessionState;

/// A replace token lives this long (same as batch previews, S-6).
pub const REPLACE_TTL: Duration = Duration::from_secs(60);

pub const REPLACE_TITLE: &str = "Replace this order?";
pub const REPLACE_SAFE: &str = "Keep current";
pub const REPLACE_CONFIRM: &str = "Replace";

pub const MSG_REPLACE_EXPIRED: &str = "Preview expired. Preview again.";
pub const MSG_ALREADY_CONFIRMING: &str = "This replace is already waiting for your confirmation.";
/// ClearStreet accepted the PATCH but neither its answer nor a read-back could be read.
pub const MSG_ACCEPTED_UNREAD: &str = "ClearStreet accepted the replace, but the order couldn't be read back. Check the order list for its status. Don't replace it again until it shows there.";
pub const MSG_NOT_REPLACEABLE: &str = "This order can't be replaced";
pub const MSG_NO_CHANGE: &str = "Change at least one field.";
const MSG_NUMBER: &str = "Enter a number.";
const MSG_QTY: &str = "Enter a quantity greater than 0.";
const MSG_WHOLE: &str = "Options trade in whole contracts.";
const MSG_LIMIT: &str = "Required for limit orders.";
const MSG_STOP: &str = "Required for stop orders.";
const MSG_TRAILING: &str = "Required for trailing orders.";
const MSG_LIMIT_OFFSET: &str = "Required for trailing stop-limit orders.";
const MSG_DECIMALS: &str = "Too many decimal places.";
const MSG_NOT_FOR_TYPE: &str = "This order type doesn't use this field.";
/// A replace that raises a SELL beyond what is held while the account holds some of it
/// long (S-7, §5): it can't be split into CLOSE + OPEN legs.
pub const MSG_REPLACE_OVERSELL: &str =
    "This replace would sell more than you hold. Cancel it and place a new order instead.";
const MSG_ACCOUNT_CHANGED: &str =
    "The account changed while you were confirming. Nothing was sent.";

/// `changes` argument of `preview_replace` (IPC.md). Decimal strings; empty = unchanged.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplaceChanges {
    #[serde(default)]
    pub quantity: Option<String>,
    #[serde(default)]
    pub limit_price: Option<String>,
    #[serde(default)]
    pub stop_price: Option<String>,
    #[serde(default)]
    pub trailing_offset: Option<String>,
    #[serde(default)]
    pub trailing_offset_type: Option<TrailingOffsetType>,
    #[serde(default)]
    pub limit_offset: Option<String>,
}

/// Result of `preview_replace` (IPC.md).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReplacePreview {
    pub token: String,
    pub expires_at: String,
    /// The order line now, e.g. `BUY 10 TSLA LMT 48.00 DAY`.
    pub before: String,
    /// The same line with the changes applied.
    pub after: String,
}

/// What a replace token holds: exactly what `submit_replace` sends.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredReplace {
    pub token: String,
    pub account_id: i64,
    /// Broker order id (path of the PATCH).
    pub order_id: String,
    pub client_order_id: String,
    /// The exact PATCH body.
    pub body: Value,
    pub before: String,
    pub after: String,
    pub expires_at: DateTime<Utc>,
    pub deadline: Instant,
    /// [`PreviewStore`] generation when the preview started.
    pub generation: u64,
}

struct Slot {
    stored: Arc<StoredReplace>,
    confirming: bool,
}

#[derive(Default)]
struct Inner {
    slot: Option<Slot>,
    session_account: Option<i64>,
}

/// One live replace token at a time (a new preview replaces it).
pub struct ReplaceStore {
    inner: Mutex<Inner>,
    ttl: Duration,
}

impl Default for ReplaceStore {
    fn default() -> Self {
        Self::new()
    }
}

fn expired() -> AppError {
    AppError::blocked(MSG_REPLACE_EXPIRED)
}

impl ReplaceStore {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(Inner::default()),
            ttl: REPLACE_TTL,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        // Every token is re-checked before use; a poisoned lock can't make one valid.
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Stores the token unless the session changed (or a key paste started) since the
    /// preview began (`generation` from [`PreviewStore::begin_preview`]).
    #[allow(clippy::too_many_arguments)]
    fn insert_if_current(
        &self,
        previews: &PreviewStore,
        generation: u64,
        account_id: i64,
        order: &Order,
        body: Value,
        before: String,
        after: String,
    ) -> Result<Arc<StoredReplace>, AppError> {
        previews.require_current(generation).inspect_err(|_| {
            tracing::info!("session changed during replace preview; result discarded");
        })?;
        let ttl = chrono::Duration::from_std(self.ttl).unwrap_or(chrono::Duration::seconds(60));
        let stored = Arc::new(StoredReplace {
            token: format!("rp-{}", Uuid::now_v7()),
            account_id,
            order_id: order.id.clone(),
            client_order_id: order.client_order_id.clone(),
            body,
            before,
            after,
            expires_at: Utc::now() + ttl,
            deadline: Instant::now() + self.ttl,
            generation,
        });
        self.lock().slot = Some(Slot {
            stored: stored.clone(),
            confirming: false,
        });
        Ok(stored)
    }

    /// Before the dialog: valid, unexpired, same account, same session generation, not
    /// already confirming.
    fn begin(
        &self,
        previews: &PreviewStore,
        token: &str,
        account_id: i64,
    ) -> Result<Arc<StoredReplace>, AppError> {
        let mut inner = self.lock();
        let Some(slot) = inner.slot.as_mut().filter(|s| s.stored.token == token) else {
            return Err(expired());
        };
        if let Err(e) = previews.require_current(slot.stored.generation) {
            // The session changed since the preview (a key paste counts: it drops every
            // token): this token can never be used.
            inner.slot = None;
            return Err(e);
        }
        if Instant::now() >= slot.stored.deadline {
            inner.slot = None;
            return Err(expired());
        }
        if slot.stored.account_id != account_id {
            return Err(expired());
        }
        if slot.confirming {
            return Err(AppError::blocked(MSG_ALREADY_CONFIRMING));
        }
        slot.confirming = true;
        Ok(slot.stored.clone())
    }

    /// The safe button: the token stays valid until it expires.
    fn cancel(&self, token: &str) {
        if let Some(slot) = self
            .lock()
            .slot
            .as_mut()
            .filter(|s| s.stored.token == token)
        {
            slot.confirming = false;
        }
    }

    /// After the confirm button: removes the token (single use).
    fn consume(&self, token: &str, account_id: i64) -> Result<Arc<StoredReplace>, AppError> {
        let mut inner = self.lock();
        let ok = inner.slot.as_ref().is_some_and(|s| {
            s.stored.token == token
                && s.confirming
                && s.stored.account_id == account_id
                && Instant::now() < s.stored.deadline
        });
        if !ok {
            if inner
                .slot
                .as_ref()
                .is_some_and(|s| Instant::now() >= s.stored.deadline)
            {
                inner.slot = None;
            }
            return Err(expired());
        }
        inner.slot.take().map(|s| s.stored).ok_or_else(expired)
    }

    /// Account switch or leaving `Connected` drops the token (like batch previews, S-6).
    pub fn observe_session(&self, state: &SessionState) {
        let mut inner = self.lock();
        match state {
            SessionState::Connected {
                selected_account_id,
                ..
            } => {
                if inner
                    .session_account
                    .is_some_and(|a| a != *selected_account_id)
                {
                    inner.slot = None;
                }
                inner.session_account = Some(*selected_account_id);
            }
            _ => {
                inner.session_account = None;
                inner.slot = None;
            }
        }
    }

    /// Drops the token, if any (a Guided/Pro or Practice/Real change, SAFETY.md §9.1).
    /// The token is also tied to the [`PreviewStore`] generation, which the same change
    /// bumps, so this is belt and braces.
    pub fn clear(&self) {
        self.lock().slot = None;
    }

    pub fn is_empty(&self) -> bool {
        self.lock().slot.is_none()
    }
}

// ---------------------------------------------------------------------------------------
// Validation
// ---------------------------------------------------------------------------------------

fn given(v: &Option<String>) -> Option<&str> {
    v.as_deref().map(str::trim).filter(|s| !s.is_empty())
}

fn parse(field: &str, raw: &str, errors: &mut BTreeMap<String, String>) -> Option<Decimal> {
    match raw.parse::<Decimal>() {
        Ok(d) => Some(d),
        Err(_) => {
            errors.insert(field.to_string(), MSG_NUMBER.to_string());
            None
        }
    }
}

fn uses_limit(t: OrderType) -> bool {
    matches!(t, OrderType::Limit | OrderType::StopLimit)
}
fn uses_stop(t: OrderType) -> bool {
    matches!(t, OrderType::Stop | OrderType::StopLimit)
}
fn uses_trailing(t: OrderType) -> bool {
    matches!(t, OrderType::TrailingStop | OrderType::TrailingStopLimit)
}

/// A positive price with at most 4 decimals (V-5/V-6/V-16).
fn price(
    field: &str,
    raw: Option<&str>,
    allowed: bool,
    required_msg: &str,
    errors: &mut BTreeMap<String, String>,
) -> Option<Decimal> {
    let raw = raw?;
    if !allowed {
        errors.insert(field.to_string(), MSG_NOT_FOR_TYPE.to_string());
        return None;
    }
    let d = parse(field, raw, errors)?;
    if d <= Decimal::ZERO {
        errors.insert(field.to_string(), required_msg.to_string());
        return None;
    }
    if d.normalize().scale() > 4 {
        errors.insert(field.to_string(), MSG_DECIMALS.to_string());
        return None;
    }
    Some(d)
}

/// Checks `changes` against `order` (open, type-appropriate fields, V-rules) and returns
/// the PATCH body with only the fields that differ. Field errors → `validation` with
/// `details` keyed by the `changes` field names.
pub fn build_replace(
    order: &Order,
    changes: &ReplaceChanges,
) -> Result<ReplaceOrderRequest, AppError> {
    if !order.status.is_open()
        || matches!(
            order.status,
            OrderStatus::PendingCancel | OrderStatus::PendingReplace
        )
    {
        return Err(AppError::blocked(format!(
            "{MSG_NOT_REPLACEABLE} ({}).",
            status_text(order.status)
        )));
    }
    let t = order.order_type;
    let mut errors = BTreeMap::new();
    let mut req = ReplaceOrderRequest::default();

    if let Some(raw) = given(&changes.quantity)
        && let Some(q) = parse("quantity", raw, &mut errors)
    {
        let is_option = order.instrument_type == Some(SecurityType::Option);
        if q <= Decimal::ZERO {
            errors.insert("quantity".into(), MSG_QTY.into());
        } else if is_option && q.fract() != Decimal::ZERO {
            errors.insert("quantity".into(), MSG_WHOLE.into());
        } else if q <= order.filled_quantity {
            errors.insert(
                "quantity".into(),
                format!(
                    "Must be more than the {} already filled.",
                    order.filled_quantity.normalize()
                ),
            );
        } else if q != order.quantity {
            req.quantity = Some(q);
        }
    }
    if let Some(p) = price(
        "limitPrice",
        given(&changes.limit_price),
        uses_limit(t),
        MSG_LIMIT,
        &mut errors,
    ) && Some(p) != order.limit_price
    {
        req.limit_price = Some(p);
    }
    if let Some(p) = price(
        "stopPrice",
        given(&changes.stop_price),
        uses_stop(t),
        MSG_STOP,
        &mut errors,
    ) && Some(p) != order.stop_price
    {
        req.stop_price = Some(p);
    }
    if let Some(p) = price(
        "trailingOffset",
        given(&changes.trailing_offset),
        uses_trailing(t),
        MSG_TRAILING,
        &mut errors,
    ) && Some(p) != order.trailing_offset
    {
        req.trailing_offset = Some(p);
    }
    if let Some(kind) = changes.trailing_offset_type {
        if !uses_trailing(t) {
            errors.insert("trailingOffsetType".into(), MSG_NOT_FOR_TYPE.into());
        } else if kind == TrailingOffsetType::Other {
            errors.insert("trailingOffsetType".into(), MSG_TRAILING.into());
        } else if Some(kind) != order.trailing_offset_type {
            req.trailing_offset_type = Some(kind);
        }
    }
    // A new offset type changes what the offset means: send the offset with it.
    if req.trailing_offset_type.is_some() && req.trailing_offset.is_none() {
        req.trailing_offset = order.trailing_offset;
    }
    if let Some(raw) = given(&changes.limit_offset) {
        if t != OrderType::TrailingStopLimit {
            errors.insert("limitOffset".into(), MSG_NOT_FOR_TYPE.into());
        } else if let Some(d) = parse("limitOffset", raw, &mut errors) {
            if d.is_zero() {
                errors.insert("limitOffset".into(), MSG_LIMIT_OFFSET.into());
            } else if d.normalize().scale() > 4 {
                errors.insert("limitOffset".into(), MSG_DECIMALS.into());
            } else if Some(d) != order.limit_offset {
                req.limit_offset = Some(d);
            }
        }
    }
    if !errors.is_empty() {
        return Err(AppError::validation(errors));
    }
    if req == ReplaceOrderRequest::default() {
        let mut details = BTreeMap::new();
        details.insert("changes".to_string(), MSG_NO_CHANGE.to_string());
        return Err(
            AppError::new(crate::error::ErrorKind::Validation, MSG_NO_CHANGE).with_details(details),
        );
    }
    Ok(req)
}

/// `order` with `req` applied (for the `After:` line).
fn apply(order: &Order, req: &ReplaceOrderRequest) -> Order {
    let mut after = order.clone();
    if let Some(q) = req.quantity {
        after.quantity = q;
    }
    if let Some(p) = req.limit_price {
        after.limit_price = Some(p);
    }
    if let Some(p) = req.stop_price {
        after.stop_price = Some(p);
    }
    if let Some(p) = req.trailing_offset {
        after.trailing_offset = Some(p);
    }
    if let Some(k) = req.trailing_offset_type {
        after.trailing_offset_type = Some(k);
    }
    if let Some(p) = req.limit_offset {
        after.limit_offset = Some(p);
    }
    after
}

// ---------------------------------------------------------------------------------------
// Services
// ---------------------------------------------------------------------------------------

/// Service behind `preview_replace`. Reads the order (GET) and sends nothing. Refused in
/// Guided mode (N-1, `guided_replace`: cancel and place a new order), before any read.
pub async fn preview_replace(
    api: &dyn ClearStreetApi,
    store: &ReplaceStore,
    previews: &PreviewStore,
    account_id: i64,
    order_id: &str,
    changes: &ReplaceChanges,
) -> Result<ReplacePreview, AppError> {
    // Refused while a pasted key is validated; the generation detects a session change
    // while this preview is in flight.
    let generation = previews.begin_preview()?;
    // N-1 (N3-02): read after the generation, like `preview_batch`.
    if previews.money_gate().is_guided() {
        return Err(refuse_replace().to_error());
    }
    let order = fetch_order(api, account_id, order_id).await?;
    let req = build_replace(&order, changes)?;
    // S-7: a SELL whose quantity goes up may now open (or grow) a short.
    if let Some(new_quantity) = req.quantity
        && order.side == Side::Sell
        && new_quantity > order.quantity
    {
        check_sell_increase(api, account_id, &order, new_quantity).await?;
    }
    let body = serde_json::to_value(&req)?;
    let before = existing_order_line(&order);
    let after = existing_order_line(&apply(&order, &req));
    let stored = store.insert_if_current(
        previews, generation, account_id, &order, body, before, after,
    )?;
    Ok(ReplacePreview {
        token: stored.token.clone(),
        expires_at: stored.expires_at.to_rfc3339(),
        before: stored.before.clone(),
        after: stored.after.clone(),
    })
}

/// The instrument `order` trades, fetched fresh, or `None` when it can't be read (or is a
/// different symbol than the order's). Transport errors propagate (nothing is stored).
async fn order_instrument(
    api: &dyn ClearStreetApi,
    order: &Order,
) -> Result<Option<Instrument>, AppError> {
    let symbol = order.symbol.as_deref().unwrap_or("");
    let key = order
        .instrument_id
        .as_deref()
        .filter(|id| !id.trim().is_empty())
        .unwrap_or(symbol);
    if key.trim().is_empty() {
        return Ok(None);
    }
    match fetch_instrument(api, key).await {
        Ok(inst) if symbol.is_empty() || inst.symbol == symbol => Ok(Some(inst)),
        Ok(_) => Ok(None),
        Err(e) if matches!(e.kind, ErrorKind::Api | ErrorKind::Validation) => Ok(None),
        Err(e) => Err(e),
    }
}

/// S-7 for a replace that raises a SELL to `new_quantity` (SAFETY.md S-7, §5 "Replace").
///
/// Fresh positions, open orders (without this order's own leaves), balances and the
/// instrument are read, and the order's new leaves are planned like a new SELL draft
/// (§3). Nothing more to check when they still only close. Otherwise:
/// - an option contract → `option_writing` (always refused);
/// - the account holds some of it long → [`MSG_REPLACE_OVERSELL`]: the order is (or
///   partly is) a CLOSE sell, and a replace can't be split into CLOSE + OPEN legs (the
///   order's intent isn't in the API's `Order`, so a long holding is taken to mean the
///   order closes it);
/// - nothing held long → the order is an OPEN short sell and the increase must pass the
///   full S-7 eligibility again (ETB, not prohibited, margin account, known
///   shortability).
async fn check_sell_increase(
    api: &dyn ClearStreetApi,
    account_id: i64,
    order: &Order,
    new_quantity: Decimal,
) -> Result<(), AppError> {
    let (ctx, instrument) = tokio::try_join!(
        fetch_account_context(api, account_id),
        order_instrument(api, order),
    )?;
    let order_symbol = order.symbol.clone().unwrap_or_default();
    let symbol = instrument
        .as_ref()
        .map(|i| i.symbol.clone())
        .unwrap_or_else(|| order_symbol.clone());
    let instrument_id = instrument
        .as_ref()
        .map(|i| i.id.clone())
        .or_else(|| order.instrument_id.clone())
        .unwrap_or_default();
    let others: Vec<Order> = ctx
        .open_orders
        .into_iter()
        .filter(|o| o.id != order.id)
        .collect();
    let holdings = Holdings::for_instrument(&ctx.positions, &others, &instrument_id, &symbol)?;
    let mut eligibility =
        ShortEligibility::new(instrument.as_ref(), Some(ctx.margin_type), None, None);
    eligibility.is_option |=
        order.instrument_type == Some(SecurityType::Option) || looks_like_osi(&order_symbol);
    let leaves = checked::sub(new_quantity, order.filled_quantity)?.max(Decimal::ZERO);
    let plan = plan_draft(
        DraftQty {
            side: Side::Sell,
            quantity: leaves,
        },
        &holdings,
        &eligibility,
        SHORTS_ENABLED,
    );
    let opens = plan
        .legs
        .iter()
        .any(|l| l.position_intent == PositionIntent::Open);
    if !opens {
        return Ok(());
    }
    if eligibility.is_option {
        return Err(BlockReason::OptionWriting.to_error(&symbol));
    }
    if holdings.long_held > Decimal::ZERO {
        return Err(AppError::blocked(MSG_REPLACE_OVERSELL));
    }
    match plan.blocked() {
        Some(reason) => Err(reason.to_error(&symbol)),
        None => Ok(()),
    }
}

pub struct ReplaceDeps<'a> {
    pub api: &'a dyn ClearStreetApi,
    pub store: &'a ReplaceStore,
    /// Shared session tracking (key check, generation) with batch previews.
    pub previews: &'a PreviewStore,
    pub live: &'a LiveTrading,
    pub dialog: Arc<dyn ConfirmDialog>,
    pub db: Arc<Db>,
    pub account_id: i64,
    pub current_account: &'a (dyn Fn() -> Option<i64> + Send + Sync),
}

/// Dialog message (UI_SPEC §6.3 "Replace").
pub fn replace_message(before: &str, after: &str) -> String {
    format!("Before: {before}\nAfter: {after}")
}

/// Service behind `submit_replace` (see the module docs for the steps).
pub async fn submit_replace(deps: &ReplaceDeps<'_>, token: &str) -> Result<Order, AppError> {
    let account_id = deps.account_id;
    // N-1: a mode change drops replace tokens; refusing here too is a second line.
    if deps.previews.money_gate().is_guided() {
        return Err(refuse_replace().to_error());
    }
    // 1. S-2.
    deps.live.require_on_for(account_id)?;
    // 2.
    let stored = deps.store.begin(deps.previews, token, account_id)?;
    let message = replace_message(&stored.before, &stored.after);
    let ids = vec![stored.client_order_id.clone()];
    // 3. S-4.
    let confirmed = match ask(
        &deps.dialog,
        REPLACE_TITLE,
        &message,
        REPLACE_SAFE,
        REPLACE_CONFIRM,
    )
    .await
    {
        Ok(c) => c,
        Err(e) => {
            deps.store.cancel(token);
            return Err(e);
        }
    };
    if !confirmed {
        deps.store.cancel(token);
        audit::record(
            &deps.db,
            audit::entry(
                AuditAction::DialogDeclined,
                Some(account_id),
                Some(token.to_string()),
                ids,
                format!("{REPLACE_TITLE} {REPLACE_SAFE}"),
            ),
            "declined",
            None,
        )
        .await;
        return Err(AppError::cancelled_by_user());
    }
    // 4. Things may have changed while the dialog was open.
    if let Err(e) = deps.live.require_on_for(account_id) {
        deps.store.cancel(token);
        return Err(e);
    }
    if (deps.current_account)() != Some(account_id) {
        deps.store.cancel(token);
        return Err(AppError::blocked(MSG_ACCOUNT_CHANGED));
    }
    if let Err(e) = deps.previews.require_current(stored.generation) {
        deps.store.cancel(token);
        return Err(e);
    }
    let stored = deps.store.consume(token, account_id)?;
    let row = audit::start(
        &deps.db,
        audit::entry(
            AuditAction::Replace,
            Some(account_id),
            Some(token.to_string()),
            ids,
            message,
        ),
    )
    .await?;

    // 5. Exactly the stored body, once.
    tracing::info!(account_id, order_id = %stored.order_id, "replacing order");
    // Checked again by the client right before the PATCH leaves the app (after any
    // rate-limit wait): live trading still on for this account, account still selected,
    // no session change since the preview.
    let still_allowed = || -> Result<(), AppError> {
        deps.live.require_on_for(account_id)?;
        if (deps.current_account)() != Some(account_id) {
            return Err(AppError::blocked(MSG_ACCOUNT_CHANGED));
        }
        deps.previews.require_current(stored.generation)
    };
    let response = trading::replace_order(
        deps.api,
        account_id,
        &stored.order_id,
        stored.body.clone(),
        &still_allowed,
    )
    .await;
    let http_status = match &response {
        Ok(env) => Some(env.http_status),
        Err(e) => e.http_status,
    };
    match classify(response) {
        Answer::Accepted(data, rid) => {
            let order: Result<Order, _> = match data {
                Some(d) if !d.is_null() => serde_json::from_value(d).map_err(AppError::from),
                _ => Err(AppError::internal(
                    "ClearStreet accepted the replace but sent no order.",
                )),
            };
            let status = order.as_ref().map(|o| status_text(o.status)).ok();
            let detail = json!({ "httpStatus": http_status, "status": status }).to_string();
            audit::finish(&deps.db, row, "ok", rid.clone(), Some(detail)).await;
            match order {
                Ok(o) => Ok(o),
                // Accepted, but the body didn't parse: report the real status from a GET.
                // If that read fails too, still say it was accepted: a plain network error
                // here would read as "try again" and invite a second replace.
                Err(_) => fetch_order(deps.api, account_id, &stored.order_id)
                    .await
                    .map_err(|e| {
                        tracing::warn!(kind = ?e.kind, "replace accepted; read-back failed");
                        let err = AppError::internal(MSG_ACCEPTED_UNREAD);
                        match rid {
                            Some(id) => err.with_request_id(id),
                            None => err,
                        }
                    }),
            }
        }
        Answer::Refused(err) => {
            let detail = json!({ "httpStatus": http_status, "message": err.message }).to_string();
            audit::finish(
                &deps.db,
                row,
                "rejected",
                err.request_id.clone(),
                Some(detail),
            )
            .await;
            Err(err)
        }
        Answer::NotSent(err) => Err(not_sent(&deps.db, row, err).await),
        Answer::Unknown(cause) => {
            let detail = json!({ "httpStatus": http_status, "kind": cause.kind }).to_string();
            audit::finish(
                &deps.db,
                row,
                "unknown",
                cause.request_id.clone(),
                Some(detail),
            )
            .await;
            Err(unknown_outcome(deps.api, account_id, &stored.order_id, "replace", &cause).await)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;
    use crate::error::ErrorKind;
    use crate::safety::dialog::fake::FakeDialog;
    use crate::safety::live::test_support::{MARGIN, connected, live, turn_on};
    use crate::testing::fake_api::{ACCOUNT, FakeApi, MutationBehaviour, order};
    use reqwest::Method;

    fn limit_order(status: &str) -> Value {
        let mut o = order("ip-1", "TSLA", "BUY", "10", status);
        o["limit_price"] = json!("48.00");
        o
    }

    fn change_price(p: &str) -> ReplaceChanges {
        ReplaceChanges {
            limit_price: Some(p.into()),
            ..Default::default()
        }
    }

    struct H {
        api: FakeApi,
        store: ReplaceStore,
        previews: Arc<PreviewStore>,
        live: Arc<LiveTrading>,
        db: Arc<Db>,
    }

    impl H {
        async fn new(api: FakeApi, live_on: bool) -> Self {
            let (live, _) = live();
            if live_on {
                turn_on(&live).await;
            } else {
                live.observe_session(&connected(MARGIN.id));
            }
            Self {
                api,
                store: ReplaceStore::new(),
                previews: crate::safety::preview::test_support::store().0,
                live,
                db: Arc::new(Db::open_in_memory().expect("db")),
            }
        }

        async fn preview(&self, changes: ReplaceChanges) -> Result<ReplacePreview, AppError> {
            preview_replace(
                &self.api,
                &self.store,
                &self.previews,
                ACCOUNT,
                "broker-ip-1",
                &changes,
            )
            .await
        }

        async fn submit(&self, dialog: Arc<FakeDialog>, token: &str) -> Result<Order, AppError> {
            let current = || Some(ACCOUNT);
            submit_replace(
                &ReplaceDeps {
                    api: &self.api,
                    store: &self.store,
                    previews: &self.previews,
                    live: &self.live,
                    dialog,
                    db: self.db.clone(),
                    account_id: ACCOUNT,
                    current_account: &current,
                },
                token,
            )
            .await
        }

        fn audit(&self) -> Vec<(String, Option<String>)> {
            db::audit_rows(&self.db)
        }
    }

    fn yes() -> Arc<FakeDialog> {
        Arc::new(FakeDialog::answers([true]))
    }

    #[tokio::test]
    async fn n9_practice_blocks_real_replace() {
        use crate::mode::Money;
        use crate::safety::money::PRACTICE_MONEY_MESSAGE;
        let h = H::new(
            FakeApi::new().with_open_orders(vec![limit_order("NEW")]),
            true,
        )
        .await;
        // A token from before the switch to Practice can't be used either.
        let p = h.preview(change_price("49")).await.expect("preview");
        h.previews.money_gate().set(Money::Practice);
        let err = h.preview(change_price("50")).await.expect_err("practice");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, PRACTICE_MONEY_MESSAGE);
        let d = yes();
        let err = h.submit(d.clone(), &p.token).await.expect_err("practice");
        assert_eq!(err.message, PRACTICE_MONEY_MESSAGE);
        assert!(d.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(h.api.mutations().is_empty(), "nothing sent");
    }

    /// N-1 (N3-02): Guided mode refuses `preview_replace` with the exact `guided_replace`
    /// message before reading the order; nothing is stored. A token from before the switch
    /// can't be submitted either (the mode change also drops it).
    #[tokio::test]
    async fn n1_guided_refuses_preview_replace() {
        use crate::mode::Mode;
        let h = H::new(
            FakeApi::new().with_open_orders(vec![limit_order("NEW")]),
            true,
        )
        .await;
        let p = h.preview(change_price("49")).await.expect("Pro preview");
        let calls_before = h.api.calls().len();
        h.previews.money_gate().set_mode(Mode::Guided);
        let err = h.preview(change_price("50")).await.expect_err("guided");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(
            err.message,
            "Changing an order isn't available in Guided mode. Cancel it and place a new one."
        );
        assert_eq!(
            h.api.calls().len(),
            calls_before,
            "the order isn't even read"
        );
        let d = yes();
        let err = h.submit(d.clone(), &p.token).await.expect_err("guided");
        assert_eq!(
            err.message,
            "Changing an order isn't available in Guided mode. Cancel it and place a new one."
        );
        assert!(d.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(h.api.mutations().is_empty(), "nothing sent");
    }

    #[tokio::test]
    async fn preview_replace_sends_nothing_and_describes_the_change() {
        let h = H::new(
            FakeApi::new().with_open_orders(vec![limit_order("NEW")]),
            true,
        )
        .await;
        let p = h.preview(change_price("49")).await.expect("preview");
        assert_eq!(p.before, "BUY 10 TSLA LMT 48.00 DAY");
        assert_eq!(p.after, "BUY 10 TSLA LMT 49.00 DAY");
        assert!(p.token.starts_with("rp-"));
        assert!(h.api.mutations().is_empty());
    }

    #[tokio::test]
    async fn s4_replace_requires_dialog_confirm() {
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![limit_order("NEW")])
                .on_mutation(MutationBehaviour::Ok("PENDING_REPLACE")),
            true,
        )
        .await;
        let p = h.preview(change_price("49.00")).await.expect("preview");
        let dialog = yes();
        let out = h.submit(dialog.clone(), &p.token).await.expect("replaced");
        assert_eq!(out.status, OrderStatus::PendingReplace);
        assert_eq!(
            dialog.shown.lock().expect("lock").clone(),
            vec![(
                "Replace this order?".to_string(),
                "Before: BUY 10 TSLA LMT 48.00 DAY\nAfter: BUY 10 TSLA LMT 49.00 DAY".to_string()
            )]
        );
        let sent = h.api.mutations();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].method, Method::PATCH);
        assert_eq!(sent[0].path, "/v1/accounts/19816/orders/broker-ip-1");
        assert_eq!(sent[0].body, Some(json!({ "limit_price": "49.00" })));
        assert!(sent[0].guarded);
        assert_eq!(sent[0].timeout, Some(trading::CANCEL_REPLACE_TIMEOUT));
        assert_eq!(
            h.audit(),
            vec![("replace".to_string(), Some("ok".to_string()))]
        );
        // Single use.
        let err = h.submit(yes(), &p.token).await.expect_err("used");
        assert_eq!(err.message, MSG_REPLACE_EXPIRED);
    }

    #[tokio::test]
    async fn replace_accepts_the_mock_new_status() {
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![limit_order("NEW")])
                .on_mutation(MutationBehaviour::Ok("NEW")),
            true,
        )
        .await;
        let p = h.preview(change_price("49")).await.expect("preview");
        let out = h.submit(yes(), &p.token).await.expect("replaced");
        assert_eq!(out.status, OrderStatus::New);
        assert_eq!(out.limit_price, Some(Decimal::new(4900, 2)));
    }

    #[tokio::test]
    async fn s4_replace_safe_button_sends_nothing() {
        let h = H::new(
            FakeApi::new().with_open_orders(vec![limit_order("NEW")]),
            true,
        )
        .await;
        let p = h.preview(change_price("49")).await.expect("preview");
        let err = h
            .submit(Arc::new(FakeDialog::answers([false])), &p.token)
            .await
            .expect_err("declined");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
        assert!(h.api.mutations().is_empty());
        assert_eq!(
            h.audit(),
            vec![("dialog_declined".to_string(), Some("declined".to_string()))]
        );
        // The token stays valid until expiry.
        h.submit(yes(), &p.token).await.expect("second try");
        assert_eq!(h.api.mutations().len(), 1);
    }

    /// Live trading goes off (or the account changes) after the dialog, right before the
    /// PATCH would leave: the guard's precheck refuses, nothing is sent, not sent (never
    /// `outcome_unknown`).
    #[tokio::test]
    async fn replace_change_just_before_send_is_not_sent() {
        let (live, _) = live();
        turn_on(&live).await;
        let off = live.clone();
        let mut h = H::new(
            FakeApi::new()
                .with_open_orders(vec![limit_order("NEW")])
                .before_guarded_send(Box::new(move || {
                    off.turn_off();
                })),
            true,
        )
        .await;
        h.live = live;
        let p = h.preview(change_price("49")).await.expect("preview");
        let err = h.submit(yes(), &p.token).await.expect_err("not sent");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, "Turn on live trading to submit.");
        assert!(h.api.mutations().is_empty());
        assert_eq!(
            h.audit(),
            vec![("replace".to_string(), Some("rejected".to_string()))]
        );
    }

    /// A 429 paused the client while the dialog was open: the PATCH is refused at once,
    /// nothing reaches the server, reported as not sent (no read-back, no unknown).
    #[tokio::test(flavor = "multi_thread")]
    async fn s12_replace_refused_while_rate_limited_not_sent() {
        use crate::clearstreet::client::MSG_SLOW_DOWN;
        use crate::clearstreet::test_server::TestServer;
        use crate::safety::cancel::test_support::{PausesLimiterThenConfirms, client, ok};
        let server = TestServer::start(vec![ok(limit_order("NEW"))]).await;
        let limiter = Arc::new(crate::clearstreet::RateLimiter::default());
        let api = client(&server, limiter.clone());
        let h = H::new(FakeApi::new(), true).await;
        let p = preview_replace(
            &api,
            &h.store,
            &h.previews,
            ACCOUNT,
            "broker-ip-1",
            &change_price("49"),
        )
        .await
        .expect("preview");
        let current = || Some(ACCOUNT);
        let deps = ReplaceDeps {
            api: &api,
            store: &h.store,
            previews: &h.previews,
            live: &h.live,
            dialog: Arc::new(PausesLimiterThenConfirms(limiter)),
            db: h.db.clone(),
            account_id: ACCOUNT,
            current_account: &current,
        };
        let err = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            submit_replace(&deps, &p.token),
        )
        .await
        .expect("refused at once, not after the pause")
        .expect_err("refused");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, MSG_SLOW_DOWN);
        let reqs = server.requests();
        assert_eq!(reqs.len(), 1, "only the preview's GET reached the server");
        assert_eq!(reqs[0].method, "GET");
        assert_eq!(
            h.audit(),
            vec![("replace".to_string(), Some("rejected".to_string()))]
        );
    }

    /// Runs `during` while the order is being read, then answers like `inner`.
    struct DuringGet<'a> {
        inner: FakeApi,
        during: &'a (dyn Fn() + Send + Sync),
    }

    #[async_trait::async_trait]
    impl ClearStreetApi for DuringGet<'_> {
        async fn get_json(
            &self,
            path: &str,
            q: &[(&str, String)],
        ) -> Result<crate::clearstreet::Envelope<Value>, AppError> {
            (self.during)();
            self.inner.get_json(path, q).await
        }

        async fn send_json(
            &self,
            m: Method,
            path: &str,
            body: Option<Value>,
            guard: Option<&crate::safety::TradingGuard<'_>>,
            timeout: Duration,
        ) -> Result<crate::clearstreet::Envelope<Value>, AppError> {
            self.inner.send_json(m, path, body, guard, timeout).await
        }
    }

    #[tokio::test]
    async fn session_change_during_replace_preview_stores_no_token() {
        use crate::safety::preview::{InvalidationReason, MSG_SESSION_CHANGED};
        let h = H::new(FakeApi::new(), true).await;
        let previews = h.previews.clone();
        // An account switch / 401 / key paste lands while the order is being read.
        let during = move || previews.invalidate_all(InvalidationReason::Expired);
        let api = DuringGet {
            inner: FakeApi::new().with_open_orders(vec![limit_order("NEW")]),
            during: &during,
        };
        let err = preview_replace(
            &api,
            &h.store,
            &h.previews,
            ACCOUNT,
            "broker-ip-1",
            &change_price("49"),
        )
        .await
        .expect_err("discarded");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, MSG_SESSION_CHANGED);
        assert!(h.store.is_empty(), "no token stored");
    }

    #[tokio::test]
    async fn session_change_after_replace_preview_kills_the_token() {
        use crate::safety::preview::{InvalidationReason, MSG_SESSION_CHANGED};
        let h = H::new(
            FakeApi::new().with_open_orders(vec![limit_order("NEW")]),
            true,
        )
        .await;
        let p = h.preview(change_price("49")).await.expect("preview");
        h.previews.invalidate_all(InvalidationReason::Expired);
        let dialog = yes();
        let err = h
            .submit(dialog.clone(), &p.token)
            .await
            .expect_err("dead token");
        assert_eq!(err.message, MSG_SESSION_CHANGED);
        assert!(dialog.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(h.store.is_empty());
        assert!(h.api.mutations().is_empty());
    }

    /// SAFETY.md §7: while a pasted key is validated nothing can be previewed or replaced
    /// ("Checking your new API key…"), and a token from before the paste is never usable.
    #[tokio::test]
    async fn replace_refused_while_a_pasted_key_is_checked() {
        use crate::safety::live::KEY_CHECK_MESSAGE;
        let h = H::new(
            FakeApi::new().with_open_orders(vec![limit_order("NEW")]),
            true,
        )
        .await;
        let p = h.preview(change_price("49")).await.expect("preview");
        let check = h.previews.begin_key_check();
        let calls = h.api.calls().len();
        let err = h.preview(change_price("50")).await.expect_err("key check");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, KEY_CHECK_MESSAGE);
        assert_eq!(h.api.calls().len(), calls, "not even the GET");
        let dialog = yes();
        let err = h
            .submit(dialog.clone(), &p.token)
            .await
            .expect_err("key check");
        assert_eq!(err.message, KEY_CHECK_MESSAGE);
        drop(check);
        let err = h.submit(dialog.clone(), &p.token).await.expect_err("dead");
        assert_eq!(err.message, MSG_REPLACE_EXPIRED);
        assert!(dialog.shown.lock().expect("lock").is_empty(), "no dialog");
        assert!(h.api.mutations().is_empty());
        // A new preview after the key was accepted works.
        h.preview(change_price("50")).await.expect("preview again");
    }

    #[tokio::test]
    async fn s2_replace_blocked_when_live_off() {
        let h = H::new(
            FakeApi::new().with_open_orders(vec![limit_order("NEW")]),
            false,
        )
        .await;
        let p = h
            .preview(change_price("49"))
            .await
            .expect("preview works with live off");
        let dialog = yes();
        let err = h
            .submit(dialog.clone(), &p.token)
            .await
            .expect_err("live off");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, "Turn on live trading to submit.");
        assert!(dialog.shown.lock().expect("lock").is_empty());
        assert!(h.api.mutations().is_empty());
    }

    #[tokio::test]
    async fn s12_replace_timeout_rereads_order_no_retry() {
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![limit_order("NEW")])
                .on_mutation(MutationBehaviour::Timeout { applied: false }),
            true,
        )
        .await;
        let p = h.preview(change_price("49")).await.expect("preview");
        let err = h.submit(yes(), &p.token).await.expect_err("unknown");
        assert_eq!(err.kind, ErrorKind::OutcomeUnknown);
        assert_eq!(
            err.message,
            "ClearStreet didn't confirm the replace. The order now shows as NEW. Nothing was retried. Check the order list for the final status."
        );
        assert_eq!(h.api.mutations().len(), 1, "exactly one PATCH");
        assert_eq!(
            h.audit(),
            vec![("replace".to_string(), Some("unknown".to_string()))]
        );
    }

    #[tokio::test]
    async fn accepted_replace_with_unreadable_answer_never_reads_as_try_again() {
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![limit_order("NEW")])
                .on_mutation(MutationBehaviour::Reply(
                    200,
                    json!({ "data": null, "metadata": { "request_id": "rid-9" } }),
                )),
            true,
        )
        .await;
        let p = h.preview(change_price("49")).await.expect("preview");
        // The read-back after the PATCH fails too (404).
        h.api.set_open_orders(vec![]);
        let err = h.submit(yes(), &p.token).await.expect_err("unreadable");
        assert_eq!(err.kind, ErrorKind::Internal);
        assert_eq!(err.message, MSG_ACCEPTED_UNREAD);
        assert_eq!(err.request_id.as_deref(), Some("rid-9"));
        assert!(!err.message.to_lowercase().contains("try again"));
        assert_eq!(h.api.mutations().len(), 1, "exactly one PATCH");
        assert_eq!(
            h.audit(),
            vec![("replace".to_string(), Some("ok".to_string()))]
        );
    }

    #[tokio::test]
    async fn replace_refused_shows_api_message() {
        let h = H::new(
            FakeApi::new()
                .with_open_orders(vec![limit_order("NEW")])
                .on_mutation(MutationBehaviour::Reply(
                    404,
                    json!({ "error": { "code": 404, "message": "Order broker-ip-1 not found for account 19816" }, "metadata": { "request_id": "rid-4" } }),
                )),
            true,
        )
        .await;
        let p = h.preview(change_price("49")).await.expect("preview");
        let err = h.submit(yes(), &p.token).await.expect_err("refused");
        assert_eq!(err.kind, ErrorKind::Api);
        assert_eq!(err.message, "Order broker-ip-1 not found for account 19816");
        assert_eq!(h.api.mutations().len(), 1);
    }

    #[tokio::test]
    async fn replace_token_expires_and_drops_on_account_switch() {
        tokio::time::pause();
        let h = H::new(
            FakeApi::new().with_open_orders(vec![limit_order("NEW")]),
            true,
        )
        .await;
        let p = h.preview(change_price("49")).await.expect("preview");
        tokio::time::advance(REPLACE_TTL + Duration::from_millis(1)).await;
        let err = h.submit(yes(), &p.token).await.expect_err("expired");
        assert_eq!(err.message, MSG_REPLACE_EXPIRED);

        let p = h.preview(change_price("49")).await.expect("preview");
        h.store.observe_session(&connected(ACCOUNT));
        h.store.observe_session(&connected(22070));
        assert!(h.store.is_empty());
        let err = h.submit(yes(), &p.token).await.expect_err("dropped");
        assert_eq!(err.message, MSG_REPLACE_EXPIRED);
        assert!(h.api.mutations().is_empty());
    }

    fn parsed(v: Value) -> Order {
        serde_json::from_value(v).expect("order")
    }

    #[test]
    fn build_replace_validates_against_the_order_type() {
        let o = parsed(limit_order("NEW"));
        // Stop price on a LIMIT order, bad number, too many decimals.
        let err = build_replace(
            &o,
            &ReplaceChanges {
                stop_price: Some("40".into()),
                quantity: Some("abc".into()),
                limit_price: Some("48.12345".into()),
                ..Default::default()
            },
        )
        .expect_err("invalid");
        let d = err.details.expect("details");
        assert_eq!(
            d.get("stopPrice").map(String::as_str),
            Some(MSG_NOT_FOR_TYPE)
        );
        assert_eq!(d.get("quantity").map(String::as_str), Some(MSG_NUMBER));
        assert_eq!(d.get("limitPrice").map(String::as_str), Some(MSG_DECIMALS));

        let err = build_replace(&o, &change_price("0")).expect_err("zero");
        assert_eq!(
            err.details
                .and_then(|d| d.get("limitPrice").cloned())
                .as_deref(),
            Some(MSG_LIMIT)
        );

        // Unchanged values aren't a change.
        let err = build_replace(
            &o,
            &ReplaceChanges {
                quantity: Some("10".into()),
                limit_price: Some("48".into()),
                ..Default::default()
            },
        )
        .expect_err("no change");
        assert_eq!(err.message, MSG_NO_CHANGE);

        // Only the changed field is sent.
        let req = build_replace(
            &o,
            &ReplaceChanges {
                quantity: Some("12".into()),
                limit_price: Some("48.00".into()),
                ..Default::default()
            },
        )
        .expect("ok");
        assert_eq!(
            serde_json::to_value(&req).expect("json"),
            json!({ "quantity": "12" })
        );
    }

    #[test]
    fn build_replace_quantity_rules() {
        let mut v = limit_order("PARTIALLY_FILLED");
        v["filled_quantity"] = json!("4");
        let o = parsed(v);
        let err = build_replace(
            &o,
            &ReplaceChanges {
                quantity: Some("4".into()),
                ..Default::default()
            },
        )
        .expect_err("not above filled");
        assert_eq!(
            err.details
                .and_then(|d| d.get("quantity").cloned())
                .as_deref(),
            Some("Must be more than the 4 already filled.")
        );
        let mut opt = limit_order("NEW");
        opt["instrument_type"] = json!("OPTION");
        let err = build_replace(
            &parsed(opt),
            &ReplaceChanges {
                quantity: Some("1.5".into()),
                ..Default::default()
            },
        )
        .expect_err("whole contracts");
        assert_eq!(
            err.details
                .and_then(|d| d.get("quantity").cloned())
                .as_deref(),
            Some(MSG_WHOLE)
        );
    }

    #[test]
    fn build_replace_refuses_closed_or_pending_orders() {
        for status in ["FILLED", "CANCELED", "PENDING_CANCEL", "PENDING_REPLACE"] {
            let err =
                build_replace(&parsed(limit_order(status)), &change_price("49")).expect_err(status);
            assert_eq!(err.kind, ErrorKind::Blocked);
            assert!(err.message.contains(status), "{}", err.message);
        }
    }

    #[test]
    fn build_replace_trailing_type_change_carries_the_offset() {
        let mut v = order("ip-1", "TSLA", "SELL", "10", "NEW");
        v["order_type"] = json!("TRAILING_STOP");
        v["trailing_offset"] = json!("2.00");
        v["trailing_offset_type"] = json!("PRICE");
        let req = build_replace(
            &parsed(v),
            &ReplaceChanges {
                trailing_offset_type: Some(TrailingOffsetType::Bps),
                ..Default::default()
            },
        )
        .expect("ok");
        assert_eq!(
            serde_json::to_value(&req).expect("json"),
            json!({ "trailing_offset": "2.00", "trailing_offset_type": "BPS" })
        );
    }
    // --- S-7: raising a SELL's quantity --------------------------------------------------

    const GME_ID: &str = "c4c5c6c7-d4d5-e4e5-f4f5-a6a7a8a9aaab";
    const OSI: &str = "TSLA  270115C00250000";
    const OSI_ID: &str = "d4d5d6d7-e4e5-f4f5-a4a5-a6a7a8a9aaab";

    fn sell(symbol: &str, qty: &str) -> Value {
        let mut o = order("ip-1", symbol, "SELL", qty, "NEW");
        o["limit_price"] = json!("48.00");
        o
    }

    fn qty(q: &str) -> ReplaceChanges {
        ReplaceChanges {
            quantity: Some(q.into()),
            ..Default::default()
        }
    }

    fn short_fact_calls(api: &FakeApi) -> usize {
        api.calls()
            .iter()
            .filter(|c| {
                c.path.ends_with("/positions")
                    || c.path.ends_with("/balances")
                    || c.path.starts_with("/v1/instruments/")
                    || (c.path.ends_with("/orders") && c.method == Method::GET)
            })
            .count()
    }

    #[tokio::test]
    async fn s7_replace_cannot_increase_close_sell_into_short() {
        use crate::testing::fake_api::{AAPL_ID, position};
        // Hold 10 AAPL, SELL 10 working (a CLOSE): raising it to 15 would open 5 short.
        // AAPL is easy to borrow on a margin account, so a new short order would be
        // allowed; the replace is still refused because it can't be split into CLOSE + OPEN.
        let h = H::new(
            FakeApi::new()
                .with_positions(vec![position("AAPL", AAPL_ID, "10", true)])
                .with_open_orders(vec![sell("AAPL", "10")]),
            true,
        )
        .await;
        let err = h.preview(qty("15")).await.expect_err("oversell");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, MSG_REPLACE_OVERSELL);
        assert!(h.store.is_empty(), "no token is stored");
        assert!(h.api.mutations().is_empty());
        // Within the long (hold 20, other SELL 5 working → 15 available), raising to 15 is
        // a plain close and allowed.
        let mut other = order("ip-2", "AAPL", "SELL", "5", "NEW");
        other["id"] = json!("broker-ip-2");
        let h = H::new(
            FakeApi::new()
                .with_positions(vec![position("AAPL", AAPL_ID, "20", true)])
                .with_open_orders(vec![sell("AAPL", "10"), other.clone()]),
            true,
        )
        .await;
        h.preview(qty("15")).await.expect("still closes");
        // 16 would be one more than the 15 available.
        let h = H::new(
            FakeApi::new()
                .with_positions(vec![position("AAPL", AAPL_ID, "20", true)])
                .with_open_orders(vec![sell("AAPL", "10"), other]),
            true,
        )
        .await;
        let err = h.preview(qty("16")).await.expect_err("oversell");
        assert_eq!(err.message, MSG_REPLACE_OVERSELL);
    }

    #[tokio::test]
    async fn s7_replace_cannot_increase_option_sell_into_write() {
        use crate::testing::fake_api::option_position;
        let mut inst = crate::testing::fake_api::instrument(OSI, OSI_ID);
        inst["instrument_type"] = json!("OPTION");
        inst["is_fractionable"] = json!(false);
        let mut o = sell(OSI, "1");
        o["instrument_id"] = json!(OSI_ID);
        o["instrument_type"] = json!("OPTION");
        // Hold 1 contract long, SELL 1 working: raising to 2 would write one.
        for positions in [vec![option_position(OSI, OSI_ID, "1", true)], vec![]] {
            let h = H::new(
                FakeApi::new()
                    .with_instrument(inst.clone())
                    .with_positions(positions)
                    .with_open_orders(vec![o.clone()]),
                true,
            )
            .await;
            let err = h.preview(qty("2")).await.expect_err("writing");
            assert_eq!(err.kind, ErrorKind::Blocked);
            assert_eq!(err.message, BlockReason::OptionWriting.message(OSI));
            assert!(
                err.message.contains("TSLA  270115C00250000"),
                "OSI kept exact"
            );
            assert!(h.store.is_empty());
        }
        // Option detection doesn't depend on the instrument fetch: an unknown instrument is
        // still refused as writing (not as unknown shortability).
        let h = H::new(FakeApi::new().with_open_orders(vec![o.clone()]), true).await;
        let err = h.preview(qty("2")).await.expect_err("writing");
        assert_eq!(err.message, BlockReason::OptionWriting.message(OSI));
        // Within the long it's a close: hold 3, raise SELL 1 to 3.
        let h = H::new(
            FakeApi::new()
                .with_instrument(inst)
                .with_positions(vec![option_position(OSI, OSI_ID, "3", true)])
                .with_open_orders(vec![o]),
            true,
        )
        .await;
        h.preview(qty("3")).await.expect("closes");
    }

    #[tokio::test]
    async fn s7_replace_increase_open_short_rechecks_eligibility() {
        // Nothing held: the working SELL is a short. Hard to borrow → refused.
        let mut gme = crate::testing::fake_api::instrument("GME", GME_ID);
        gme["shortable_attribute"] = json!("HARD_TO_BORROW");
        let h = H::new(
            FakeApi::new()
                .with_instrument(gme)
                .with_open_orders(vec![sell("GME", "10")]),
            true,
        )
        .await;
        let err = h.preview(qty("20")).await.expect_err("htb");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, BlockReason::HardToBorrow.message("GME"));
        assert!(h.store.is_empty());

        // Easy to borrow on a margin account → allowed (also when adding to a short held).
        use crate::testing::fake_api::{AAPL_ID, position};
        for positions in [vec![], vec![position("AAPL", AAPL_ID, "30", false)]] {
            let h = H::new(
                FakeApi::new()
                    .with_positions(positions)
                    .with_open_orders(vec![sell("AAPL", "10")]),
                true,
            )
            .await;
            let p = h.preview(qty("20")).await.expect("etb margin");
            assert_eq!(p.after, "SELL 20 AAPL LMT 48.00 DAY");
        }

        // Cash account → refused; instrument unknown → unknown shortability.
        let h = H::new(
            FakeApi::new()
                .with_balances("CashAccountBalances")
                .with_open_orders(vec![sell("AAPL", "10")]),
            true,
        )
        .await;
        let err = h.preview(qty("20")).await.expect_err("cash");
        assert_eq!(err.message, BlockReason::CashAccount.message("AAPL"));
        let h = H::new(
            FakeApi::new().with_open_orders(vec![sell("ZZZZ", "10")]),
            true,
        )
        .await;
        let err = h.preview(qty("20")).await.expect_err("unknown");
        assert_eq!(
            err.message,
            BlockReason::UnknownShortability.message("ZZZZ")
        );
    }

    #[tokio::test]
    async fn replace_sell_decrease_needs_no_short_check() {
        let mut gme = crate::testing::fake_api::instrument("GME", GME_ID);
        gme["shortable_attribute"] = json!("HARD_TO_BORROW");
        let h = H::new(
            FakeApi::new()
                .with_instrument(gme)
                .with_balances("CashAccountBalances")
                .with_open_orders(vec![sell("GME", "10")]),
            true,
        )
        .await;
        let p = h.preview(qty("5")).await.expect("decrease");
        assert_eq!(p.after, "SELL 5 GME LMT 48.00 DAY");
        // A price-only change doesn't check either.
        h.preview(change_price("47")).await.expect("price only");
        assert_eq!(short_fact_calls(&h.api), 0);
    }

    #[tokio::test]
    async fn replace_buy_increase_unaffected() {
        let h = H::new(
            FakeApi::new()
                .with_balances("CashAccountBalances")
                .with_open_orders(vec![limit_order("NEW")]),
            true,
        )
        .await;
        let p = h.preview(qty("200")).await.expect("buy increase");
        assert_eq!(p.after, "BUY 200 TSLA LMT 48.00 DAY");
        assert_eq!(short_fact_calls(&h.api), 0);
    }
}
