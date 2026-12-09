//! Omni structured actions → things the UI can load (TASKS.md P4-03, SAFETY.md §6, S-13).
//!
//! `omni_action_to_drafts(responseId, actionId)` finds the `structured_action` part with
//! that `action_id` in the stored response and converts it:
//!
//! - `prefill_order` `NEW` → `OrderDraft[]` with `source: 'omni'`, loaded into the ticket.
//!   The user still has to press Preview, then Submit, then confirm the native dialog.
//! - `prefill_order` `MODIFY` → `{ kind: 'modify', orderIds }`: the UI opens the ticket in
//!   replace mode (the normal replace preview, then the gated replace command).
//! - `prefill_order` `CANCEL` → `{ kind: 'cancel', orderIds }`: the UI lists them; each
//!   cancel goes through the gated cancel command and its native dialog.
//!
//! Anything else (`open_chart`, `open_screener`, `open_entitlement_consent`, an action
//! this app doesn't know, a malformed order) is an `AppError`, never a panic.
//!
//! This file only **reads**: it never submits, cancels or replaces anything, and never
//! retries. Money and quantities stay `Decimal` until they become draft strings; symbols
//! (including OSI symbols with their spaces) are copied byte for byte.

use chrono::SecondsFormat;
use rust_decimal::Decimal;
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{
    OrderStrategy, OrderType, PrefillNewOrderRequest, PrefillOrderAction, Side, StructuredAction,
    StructuredActionPart, TimeInForce, TrailingOffsetType,
};
use crate::commands::market::fetch_instrument;
use crate::commands::watchlists::id_segment;
use crate::error::{AppError, ErrorKind};
use crate::omni::poller::{OmniPoller, StoredResponse, fetch_response};
use crate::orders::{DraftSource, OrderDraft, StrategyKind};

/// Most orders one suggestion may prefill (SAFETY.md S-14 caps a batch at 50).
pub const MAX_ORDERS: usize = 50;

/// Longest symbol we accept from Omni (OSI symbols are 21 characters).
const MAX_SYMBOL_LEN: usize = 64;

/// Longest order id we accept (spec: client ids are at most 64 characters).
const MAX_ORDER_ID_LEN: usize = 64;

/// Longest action id we look for.
const MAX_ACTION_ID_LEN: usize = 128;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TargetKind {
    Modify,
    Cancel,
}

/// `{ kind: 'modify' | 'cancel'; orderIds: string[] }` (IPC.md `omni_action_to_drafts`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderTargets {
    pub kind: TargetKind,
    pub order_ids: Vec<String>,
}

/// Result of `omni_action_to_drafts`: a JSON array of drafts, or a targets object.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(untagged)]
pub enum ActionResult {
    Drafts(Vec<OrderDraft>),
    Targets(OrderTargets),
}

fn unusable(reason: &str) -> AppError {
    AppError::new(
        ErrorKind::Validation,
        format!("This Omni suggestion can't be used: {reason}."),
    )
}

/// A NEW order converted to a draft; `resolve` is a UUID whose symbol must be looked up
/// (Omni gave only `instrument_id`).
#[derive(Debug, Clone, PartialEq)]
pub struct PendingDraft {
    pub draft: OrderDraft,
    pub resolve: Option<String>,
}

fn looks_like_uuid(s: &str) -> bool {
    s.len() == 36
        && s.bytes().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => b == b'-',
            _ => b.is_ascii_hexdigit(),
        })
}

/// A symbol as Omni sent it, unchanged. Blank → `None`; too long or containing control
/// characters → error. Never trimmed (CLAUDE.md rule 6).
fn exact_symbol(s: &Option<String>) -> Result<Option<String>, AppError> {
    match s {
        None => Ok(None),
        Some(s) if s.trim().is_empty() => Ok(None),
        Some(s) if s.len() > MAX_SYMBOL_LEN || s.chars().any(char::is_control) => {
            Err(unusable("the symbol isn't valid"))
        }
        Some(s) => Ok(Some(s.clone())),
    }
}

fn positive(v: Option<Decimal>, what: &str) -> Result<Option<String>, AppError> {
    match v {
        None => Ok(None),
        Some(d) if d > Decimal::ZERO => Ok(Some(d.to_string())),
        Some(_) => Err(unusable(&format!("the {what} must be more than 0"))),
    }
}

/// Converts one prefilled NEW order. Omni's `id` and `position_intent` are ignored: the
/// core generates client order ids (S-11) and sets the intent itself (S-10).
pub fn new_order_draft(o: &PrefillNewOrderRequest) -> Result<PendingDraft, AppError> {
    let r = &o.order;
    if r.side == Side::Other {
        return Err(unusable("the side isn't buy or sell"));
    }
    if r.order_type == OrderType::Other {
        return Err(unusable("the order type isn't supported"));
    }
    if r.time_in_force == TimeInForce::Other {
        return Err(unusable("the time in force isn't supported"));
    }
    if r.trailing_offset_type == Some(TrailingOffsetType::Other) {
        return Err(unusable("the trailing offset type isn't supported"));
    }
    if r.quantity <= Decimal::ZERO {
        return Err(unusable("the quantity must be more than 0"));
    }

    let symbol = exact_symbol(&r.symbol)?;
    let instrument = exact_symbol(&r.instrument_id)?;
    let (symbol, instrument_id, resolve) = match (symbol, instrument) {
        (Some(s), Some(id)) if looks_like_uuid(&id) => (s, Some(id), None),
        (Some(s), _) => (s, None, None),
        // `instrument_id` may be a UUID or a symbol (spec `InstrumentIdOrSymbol`).
        (None, Some(id)) if looks_like_uuid(&id) => (String::new(), Some(id.clone()), Some(id)),
        (None, Some(sym)) => (sym, None, None),
        (None, None) => return Err(unusable("it doesn't name a symbol")),
    };

    let (strategy, dma_destination, start, end) = match &r.strategy {
        None | Some(OrderStrategy::Sor) => (StrategyKind::Sor, None, None, None),
        Some(OrderStrategy::Vwap { start_at, end_at }) => {
            (StrategyKind::Vwap, None, *start_at, *end_at)
        }
        Some(OrderStrategy::Twap { start_at, end_at }) => {
            (StrategyKind::Twap, None, *start_at, *end_at)
        }
        Some(OrderStrategy::Dma { destination }) => {
            (StrategyKind::Dma, Some(destination.clone()), None, None)
        }
        Some(OrderStrategy::Other) => return Err(unusable("the strategy isn't supported")),
    };
    let iso = |t: chrono::DateTime<chrono::Utc>| t.to_rfc3339_opts(SecondsFormat::AutoSi, true);

    let draft = OrderDraft {
        draft_id: Uuid::now_v7().to_string(),
        symbol,
        instrument_id,
        side: r.side,
        quantity: r.quantity.to_string(),
        order_type: r.order_type,
        limit_price: positive(r.limit_price, "limit price")?,
        stop_price: positive(r.stop_price, "stop price")?,
        trailing_offset: positive(r.trailing_offset, "trailing offset")?,
        trailing_offset_type: r.trailing_offset_type,
        // Signed for trailing stop-limit orders (spec), so not checked for > 0.
        limit_offset: r.limit_offset.map(|d| d.to_string()),
        time_in_force: r.time_in_force,
        expires_at: r.expires_at.map(iso),
        strategy,
        dma_destination,
        strategy_start_at: start.map(iso),
        strategy_end_at: end.map(iso),
        extended_hours: r.extended_hours.unwrap_or(false),
        source: DraftSource::Omni,
    }
    // V-9: drop fields the order type / TIF / strategy don't use.
    .stripped();
    Ok(PendingDraft { draft, resolve })
}

fn order_id(id: &str) -> Result<String, AppError> {
    let ok = !id.is_empty()
        && id.len() <= MAX_ORDER_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if ok {
        Ok(id.to_string())
    } else {
        Err(unusable("an order id isn't valid"))
    }
}

fn same_account(action_account: Option<i64>, selected: i64) -> Result<(), AppError> {
    match action_account {
        Some(a) if a != selected => Err(AppError::new(
            ErrorKind::Validation,
            format!("This Omni suggestion is for account {a}. Switch to that account first."),
        )),
        _ => Ok(()),
    }
}

fn targets(
    kind: TargetKind,
    items: impl Iterator<Item = (Option<i64>, String)>,
    selected: i64,
) -> Result<ActionResult, AppError> {
    let mut ids: Vec<String> = Vec::new();
    for (account, id) in items {
        same_account(account, selected)?;
        let id = order_id(&id)?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return Err(unusable("it doesn't name any orders"));
    }
    if ids.len() > MAX_ORDERS {
        return Err(unusable("it names more than 50 orders"));
    }
    Ok(ActionResult::Targets(OrderTargets {
        kind,
        order_ids: ids,
    }))
}

/// What a structured action part turns into, before symbols are looked up.
#[derive(Debug, Clone, PartialEq)]
pub enum Converted {
    Pending(Vec<PendingDraft>),
    Ready(ActionResult),
}

/// Finds the `structured_action` part `action_id` among `parts` and parses it.
pub fn find_action(parts: &[Value], action_id: &str) -> Result<StructuredActionPart, AppError> {
    let part = parts
        .iter()
        .find(|p| {
            p.get("type").and_then(Value::as_str) == Some("structured_action")
                && p.get("action_id").and_then(Value::as_str) == Some(action_id)
        })
        .ok_or_else(|| {
            AppError::new(
                ErrorKind::Validation,
                "That Omni suggestion isn't available anymore.",
            )
        })?;
    serde_json::from_value(part.clone()).map_err(|e| {
        tracing::info!(error = %e, action_id, "omni structured action not understood");
        unusable("this app doesn't know that kind of suggestion")
    })
}

/// Pure conversion of one structured action for the selected account.
pub fn convert(part: &StructuredActionPart, selected: i64) -> Result<Converted, AppError> {
    let StructuredAction::PrefillOrder(prefill) = &part.action else {
        return Err(unusable("it doesn't fill in an order"));
    };
    match prefill {
        PrefillOrderAction::New { orders } => {
            if orders.is_empty() {
                return Err(unusable("it has no orders"));
            }
            if orders.len() > MAX_ORDERS {
                return Err(unusable("it has more than 50 orders"));
            }
            let drafts = orders
                .iter()
                .map(new_order_draft)
                .collect::<Result<Vec<_>, _>>()?;
            Ok(Converted::Pending(drafts))
        }
        PrefillOrderAction::Modify { orders } => targets(
            TargetKind::Modify,
            orders.iter().map(|o| (o.account_id, o.order_id.clone())),
            selected,
        )
        .map(Converted::Ready),
        PrefillOrderAction::Cancel { orders } => targets(
            TargetKind::Cancel,
            orders
                .iter()
                .map(|o| (Some(o.account_id), o.order_id.clone())),
            selected,
        )
        .map(Converted::Ready),
    }
}

/// Refusal for a response that belongs to (or can't be shown to belong to) another account.
pub const OTHER_ACCOUNT_MESSAGE: &str =
    "This Omni suggestion isn't for the selected account. Ask Omni again.";

/// Refusal when the session changed (account switch, key paste, lock) during a read.
pub const SESSION_CHANGED_MESSAGE: &str = "The session changed. Ask Omni again.";

fn other_account() -> AppError {
    AppError::new(ErrorKind::Validation, OTHER_ACCOUNT_MESSAGE)
}

/// The stored parts of `response_id`, checked against the selected account. When not in
/// memory (evicted), the response is fetched (read-only) and accepted only if its thread
/// is one of the selected account's threads (`GET …/threads?account_id=`, latest 100):
/// the response itself doesn't name an account.
async fn stored_parts(
    api: &dyn ClearStreetApi,
    poller: &OmniPoller,
    selected: i64,
    response_id: &str,
) -> Result<Vec<Value>, AppError> {
    if let Some(stored) = poller.store().get(response_id) {
        if stored.account_id != selected {
            tracing::info!(
                response_id,
                "omni action refused: stored under another account"
            );
            return Err(other_account());
        }
        return Ok(stored.parts);
    }
    // Read before the awaits: if the session or account changes meanwhile (a clear), the
    // answer is neither stored nor used.
    let generation = poller.generation();
    let snapshot = fetch_response(api, response_id).await?;
    let threads = super::list_threads(api, selected).await?;
    if !threads.iter().any(|t| t.id == snapshot.thread_id) {
        tracing::info!(
            response_id,
            "omni action refused: thread not in the selected account"
        );
        return Err(other_account());
    }
    let parts = snapshot.parts();
    let stored = poller.store_if_current(
        generation,
        response_id,
        StoredResponse {
            account_id: selected,
            thread_id: snapshot.thread_id.clone(),
            parts: parts.clone(),
        },
    );
    if !stored {
        tracing::info!(
            response_id,
            "omni action refused: session changed while reading"
        );
        return Err(AppError::new(
            ErrorKind::Validation,
            SESSION_CHANGED_MESSAGE,
        ));
    }
    Ok(parts)
}

/// `omni_action_to_drafts`. Reads only: GET the response if it isn't stored, GET an
/// instrument when Omni named it only by UUID.
pub async fn action_to_drafts(
    api: &dyn ClearStreetApi,
    poller: &OmniPoller,
    selected: i64,
    response_id: &str,
    action_id: &str,
) -> Result<ActionResult, AppError> {
    let response_id = id_segment("responseId", response_id)?;
    if action_id.is_empty() || action_id.len() > MAX_ACTION_ID_LEN {
        return Err(unusable("the suggestion id isn't valid"));
    }
    let parts = stored_parts(api, poller, selected, response_id).await?;
    let part = find_action(&parts, action_id)?;
    match convert(&part, selected)? {
        Converted::Ready(result) => Ok(result),
        Converted::Pending(pending) => {
            let mut drafts = Vec::with_capacity(pending.len());
            for p in pending {
                let mut draft = p.draft;
                if let Some(id) = p.resolve {
                    let instrument = fetch_instrument(api, &id).await?;
                    draft.symbol = instrument.symbol;
                }
                drafts.push(draft);
            }
            Ok(ActionResult::Drafts(drafts))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::api::is_order_mutation;
    use crate::omni::fake::OmniFake;
    use serde_json::json;

    const ACCOUNT: i64 = 19816;
    const RESPONSE: &str = "019dbae9-73b4-7760-a947-8b4bcab57c49";
    const AAPL_ID: &str = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";

    fn action(id: &str, action: Value) -> Value {
        json!({ "type": "structured_action", "action_id": id, "clicked": false, "action": action })
    }

    fn new_orders(orders: Value) -> Value {
        json!({ "prefill_order": { "action_type": "NEW", "orders": orders } })
    }

    fn poller() -> OmniPoller {
        OmniPoller::new(std::sync::Arc::new(|_| {}))
    }

    fn store_with(parts: Vec<Value>) -> OmniPoller {
        let store = poller();
        store.store().insert(
            RESPONSE,
            StoredResponse {
                account_id: ACCOUNT,
                thread_id: "t".into(),
                parts,
            },
        );
        store
    }

    async fn run(parts: Vec<Value>, action_id: &str) -> Result<ActionResult, AppError> {
        let fake = OmniFake::new();
        let result =
            action_to_drafts(&fake, &store_with(parts), ACCOUNT, RESPONSE, action_id).await;
        assert!(fake.calls().is_empty(), "stored response: no API call");
        result
    }

    #[tokio::test]
    async fn s13_new_prefill_becomes_omni_drafts() {
        let parts = vec![
            json!({ "type": "text", "text": "Here you go." }),
            action(
                "a1",
                new_orders(json!([{
                    "symbol": "AAPL", "side": "BUY", "quantity": "1", "order_type": "LIMIT",
                    "time_in_force": "DAY", "limit_price": "150.00", "stop_price": "140",
                    "id": "omni-chosen-id", "position_intent": "CLOSE"
                }])),
            ),
        ];
        let ActionResult::Drafts(drafts) = run(parts, "a1").await.expect("drafts") else {
            panic!("drafts")
        };
        assert_eq!(drafts.len(), 1);
        let d = &drafts[0];
        assert_eq!(d.source, DraftSource::Omni);
        assert_eq!(d.symbol, "AAPL");
        assert_eq!(d.side, Side::Buy);
        assert_eq!(d.quantity, "1");
        assert_eq!(d.order_type, OrderType::Limit);
        assert_eq!(d.limit_price.as_deref(), Some("150.00"));
        assert_eq!(
            d.stop_price, None,
            "stripped: LIMIT doesn't use a stop price"
        );
        assert_eq!(d.time_in_force, TimeInForce::Day);
        assert_eq!(d.strategy, StrategyKind::Sor);
        assert!(!d.extended_hours);
        assert!(Uuid::parse_str(&d.draft_id).is_ok());

        // Wire shape: IPC.md OrderDraft, strings for money, no Omni id / intent.
        let v = serde_json::to_value(&drafts).expect("json");
        assert!(v.is_array());
        assert_eq!(v[0]["source"], json!("omni"));
        assert_eq!(v[0]["limitPrice"], json!("150.00"));
        assert_eq!(v[0]["quantity"], json!("1"));
        assert_eq!(v[0]["timeInForce"], json!("DAY"));
        assert!(v[0].get("id").is_none() && v[0].get("positionIntent").is_none());
    }

    #[tokio::test]
    async fn new_prefill_keeps_osi_symbols_byte_exact_and_maps_strategies() {
        let osi = "TSLA  270115C00250000";
        let parts = vec![action(
            "a1",
            new_orders(json!([
                { "symbol": osi, "side": "SELL", "quantity": "2", "order_type": "LIMIT",
                  "time_in_force": "DAY", "limit_price": "3.80",
                  "strategy": { "type": "DMA", "destination": "ARCA" } },
                { "symbol": "XLE", "side": "BUY", "quantity": "0.5", "order_type": "MARKET",
                  "time_in_force": "GOOD_TILL_DATE", "expires_at": "2026-12-18T21:00:00Z",
                  "extended_hours": true,
                  "strategy": { "type": "VWAP", "start_at": "2026-12-08T15:00:00Z" } }
            ])),
        )];
        let ActionResult::Drafts(drafts) = run(parts, "a1").await.expect("drafts") else {
            panic!("drafts")
        };
        assert_eq!(drafts[0].symbol.as_bytes(), osi.as_bytes());
        assert_eq!(drafts[0].strategy, StrategyKind::Dma);
        assert_eq!(drafts[0].dma_destination.as_deref(), Some("ARCA"));
        assert_eq!(drafts[1].quantity, "0.5");
        assert_eq!(
            drafts[1].expires_at.as_deref(),
            Some("2026-12-18T21:00:00Z")
        );
        assert_eq!(drafts[1].strategy, StrategyKind::Vwap);
        assert_eq!(
            drafts[1].strategy_start_at.as_deref(),
            Some("2026-12-08T15:00:00Z")
        );
        assert!(drafts[1].extended_hours);
        assert_ne!(drafts[0].draft_id, drafts[1].draft_id);
    }

    #[tokio::test]
    async fn instrument_uuid_only_is_resolved_to_its_symbol() {
        let store = store_with(vec![action(
            "a1",
            new_orders(
                json!([{ "instrument_id": AAPL_ID, "side": "BUY", "quantity": "1",
                                "order_type": "MARKET", "time_in_force": "DAY" }]),
            ),
        )]);
        let fake = OmniFake::new().get(
            &format!("/v1/instruments/{AAPL_ID}"),
            serde_json::from_str::<Value>(
                &std::fs::read_to_string(format!(
                    "{}/tests/fixtures/instrument.json",
                    env!("CARGO_MANIFEST_DIR")
                ))
                .expect("fixture"),
            )
            .expect("json")["EasyToBorrowInstrument"]["data"]
                .clone(),
        );
        let ActionResult::Drafts(drafts) = action_to_drafts(&fake, &store, ACCOUNT, RESPONSE, "a1")
            .await
            .expect("ok")
        else {
            panic!("drafts")
        };
        assert!(!drafts[0].symbol.is_empty());
        assert_eq!(drafts[0].instrument_id.as_deref(), Some(AAPL_ID));
        // A non-UUID instrument_id is a symbol.
        let pending = new_order_draft(
            &serde_json::from_value(json!({ "instrument_id": "MSFT", "side": "BUY",
                "quantity": "1", "order_type": "MARKET", "time_in_force": "DAY" }))
            .expect("parse"),
        )
        .expect("ok");
        assert_eq!(pending.draft.symbol, "MSFT");
        assert_eq!(pending.resolve, None);
    }

    #[tokio::test]
    async fn modify_returns_the_replace_target() {
        let parts = vec![action(
            "m1",
            json!({ "prefill_order": { "action_type": "MODIFY", "orders": [
                { "account_id": ACCOUNT, "order_id": "019d-abc", "limit_price": "178.00" }
            ]}}),
        )];
        let result = run(parts, "m1").await.expect("ok");
        assert_eq!(
            result,
            ActionResult::Targets(OrderTargets {
                kind: TargetKind::Modify,
                order_ids: vec!["019d-abc".into()]
            })
        );
        assert_eq!(
            serde_json::to_value(&result).expect("json"),
            json!({ "kind": "modify", "orderIds": ["019d-abc"] })
        );
    }

    #[tokio::test]
    async fn cancel_returns_order_ids_deduplicated() {
        let parts = vec![action(
            "c1",
            json!({ "prefill_order": { "action_type": "CANCEL", "orders": [
                { "account_id": ACCOUNT, "order_id": "ip-0193aaaa" },
                { "account_id": ACCOUNT, "order_id": "019dbbbb" },
                { "account_id": ACCOUNT, "order_id": "ip-0193aaaa" }
            ]}}),
        )];
        assert_eq!(
            serde_json::to_value(run(parts, "c1").await.expect("ok")).expect("json"),
            json!({ "kind": "cancel", "orderIds": ["ip-0193aaaa", "019dbbbb"] })
        );
    }

    #[tokio::test]
    async fn modify_or_cancel_for_another_account_is_refused() {
        let parts = vec![action(
            "c1",
            json!({ "prefill_order": { "action_type": "CANCEL", "orders": [
                { "account_id": 22070, "order_id": "019dbbbb" }
            ]}}),
        )];
        let err = run(parts, "c1").await.expect_err("other account");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(err.message.contains("22070"));
    }

    #[tokio::test]
    async fn non_prefill_unknown_and_malformed_actions_are_errors_not_panics() {
        let parts = vec![
            action(
                "chart",
                json!({ "open_chart": { "symbol": "AAPL", "timeframe": "1D" } }),
            ),
            action(
                "consent",
                json!({ "open_entitlement_consent": {
                "account_ids": [ACCOUNT], "agreement_key": "k", "entitlement_codes": [], "reason": "r" } }),
            ),
            action("future", json!({ "place_rocket": { "to": "moon" } })),
            action(
                "float",
                new_orders(json!([{ "symbol": "AAPL", "side": "BUY", "quantity": 1.5,
                "order_type": "LIMIT", "time_in_force": "DAY", "limit_price": "1" }])),
            ),
            action(
                "zero",
                new_orders(json!([{ "symbol": "AAPL", "side": "BUY", "quantity": "0",
                "order_type": "MARKET", "time_in_force": "DAY" }])),
            ),
            action(
                "neg",
                new_orders(json!([{ "symbol": "AAPL", "side": "BUY", "quantity": "1",
                "order_type": "LIMIT", "time_in_force": "DAY", "limit_price": "-1" }])),
            ),
            action(
                "side",
                new_orders(json!([{ "symbol": "AAPL", "side": "SHORT", "quantity": "1",
                "order_type": "MARKET", "time_in_force": "DAY" }])),
            ),
            action(
                "nosym",
                new_orders(json!([{ "side": "BUY", "quantity": "1",
                "order_type": "MARKET", "time_in_force": "DAY" }])),
            ),
            action("empty", new_orders(json!([]))),
            action(
                "badid",
                json!({ "prefill_order": { "action_type": "CANCEL", "orders": [
                { "account_id": ACCOUNT, "order_id": "../../orders" } ]}}),
            ),
            action(
                "noids",
                json!({ "prefill_order": { "action_type": "MODIFY", "orders": [] }}),
            ),
            json!({ "type": "structured_action", "action_id": "junk" }),
        ];
        for id in [
            "chart", "consent", "future", "float", "zero", "neg", "side", "nosym", "empty",
            "badid", "noids", "junk", "missing",
        ] {
            let err = run(parts.clone(), id).await.expect_err(id);
            assert_eq!(err.kind, ErrorKind::Validation, "{id}: {}", err.message);
        }
        let too_many: Vec<Value> = (0..51)
            .map(|_| {
                json!({ "symbol": "AAPL", "side": "BUY", "quantity": "1",
                             "order_type": "MARKET", "time_in_force": "DAY" })
            })
            .collect();
        let err = run(
            vec![action("big", new_orders(Value::Array(too_many)))],
            "big",
        )
        .await
        .expect_err("51");
        assert!(err.message.contains("50"));
    }

    #[tokio::test]
    async fn bad_ids_are_refused_before_any_call() {
        let fake = OmniFake::new();
        let store = poller();
        for (resp, act) in [("../x", "a"), (RESPONSE, ""), (RESPONSE, &*"a".repeat(129))] {
            assert!(
                action_to_drafts(&fake, &store, ACCOUNT, resp, act)
                    .await
                    .is_err()
            );
        }
        assert!(fake.calls().is_empty());
    }

    const THREAD: &str = "019dbae9-73b3-7fe0-bd14-25fe57e91475";

    /// A store miss: the response lives in `thread`; the selected account owns [`THREAD`].
    fn miss_fake(thread: &str) -> OmniFake {
        OmniFake::new()
            .get(
                &format!("/v1/omni-ai/responses/{RESPONSE}"),
                json!({ "id": RESPONSE, "thread_id": thread, "status": "succeeded", "content": { "parts": [
                    action("a1", new_orders(json!([{ "symbol": "AAPL", "side": "BUY", "quantity": "1",
                        "order_type": "LIMIT", "time_in_force": "DAY", "limit_price": "150" }])))
                ]}}),
            )
            .get(
                "/v1/omni-ai/threads",
                json!([{ "id": THREAD, "title": "t", "created_at": "2026-12-08T10:00:00Z",
                         "updated_at": "2026-12-08T10:00:00Z" }]),
            )
    }

    #[tokio::test]
    async fn a_response_stored_under_another_account_is_refused() {
        let store = store_with(vec![action(
            "a1",
            new_orders(json!([{ "symbol": "AAPL", "side": "BUY", "quantity": "1",
                "order_type": "MARKET", "time_in_force": "DAY" }])),
        )]);
        let fake = OmniFake::new();
        let err = action_to_drafts(&fake, &store, 22070, RESPONSE, "a1")
            .await
            .expect_err("other account");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(err.message, OTHER_ACCOUNT_MESSAGE);
        assert!(fake.calls().is_empty());
    }

    /// Clears the poller when the thread list is read (mid store miss).
    struct ClearingApi {
        inner: OmniFake,
        poller: std::sync::Arc<OmniPoller>,
    }

    #[async_trait::async_trait]
    impl ClearStreetApi for ClearingApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<crate::clearstreet::envelope::Envelope<Value>, AppError> {
            if path.ends_with("/threads") {
                self.poller.clear();
            }
            self.inner.get_json(path, query).await
        }

        async fn send_json(
            &self,
            method: reqwest::Method,
            path: &str,
            body: Option<Value>,
            guard: Option<&crate::safety::TradingGuard<'_>>,
            timeout: std::time::Duration,
        ) -> Result<crate::clearstreet::envelope::Envelope<Value>, AppError> {
            self.inner
                .send_json(method, path, body, guard, timeout)
                .await
        }
    }

    #[tokio::test]
    async fn a_store_miss_across_a_clear_is_refused_and_not_stored() {
        let poller = std::sync::Arc::new(poller());
        let api = ClearingApi {
            inner: miss_fake(THREAD),
            poller: poller.clone(),
        };
        let err = action_to_drafts(&api, &poller, ACCOUNT, RESPONSE, "a1")
            .await
            .expect_err("session changed");
        assert_eq!(err.message, SESSION_CHANGED_MESSAGE);
        assert!(poller.store().is_empty(), "not cached after the clear");
    }

    #[tokio::test]
    async fn a_store_miss_for_a_thread_of_another_account_is_refused() {
        let fake = miss_fake("019dbae9-0000-7000-8000-000000000000");
        let store = poller();
        let err = action_to_drafts(&fake, &store, ACCOUNT, RESPONSE, "a1")
            .await
            .expect_err("thread not listed for the account");
        assert_eq!(err.message, OTHER_ACCOUNT_MESSAGE);
        assert!(store.store().is_empty(), "not stored");
        for c in fake.calls() {
            assert_eq!(c.method, reqwest::Method::GET);
        }
    }

    #[tokio::test]
    async fn s13_missing_response_is_fetched_read_only_and_stored() {
        let fake = miss_fake(THREAD);
        let store = poller();
        action_to_drafts(&fake, &store, ACCOUNT, RESPONSE, "a1")
            .await
            .expect("ok");
        action_to_drafts(&fake, &store, ACCOUNT, RESPONSE, "a1")
            .await
            .expect("ok");
        let calls = fake.calls();
        assert_eq!(
            calls.len(),
            2,
            "response + thread list once; the second lookup uses the store"
        );
        assert_eq!(
            calls[1].query,
            vec![
                ("account_id".to_string(), ACCOUNT.to_string()),
                ("page_size".to_string(), "100".to_string())
            ]
        );
        assert_eq!(
            store.store().get(RESPONSE).expect("stored").account_id,
            ACCOUNT
        );
        for c in calls {
            assert_eq!(c.method, reqwest::Method::GET);
            assert!(!is_order_mutation(&c.method, &c.path));
            assert!(!c.guarded);
        }
    }

    /// Hard rule 4 / SAFETY.md S-1, S-13: nothing in the Omni code may reach the trading
    /// module or name an order-changing endpoint. Only the non-test part of each file is
    /// checked (test fakes implement the API trait, which mentions the guard type).
    #[test]
    fn s13_nothing_in_omni_calls_safety_trading_or_order_endpoints() {
        let sources = [
            ("omni/mod.rs", include_str!("mod.rs")),
            ("omni/poller.rs", include_str!("poller.rs")),
            ("omni/actions.rs", include_str!("actions.rs")),
            ("pollers/omni.rs", include_str!("../pollers/omni.rs")),
            ("commands/omni.rs", include_str!("../commands/omni.rs")),
        ];
        // Built at runtime so this test's own text doesn't match.
        let banned: Vec<String> = [
            ["safe", "ty"].concat(),
            ["Trading", "Guard"].concat(),
            ["trading", "::"].concat(),
            ["submit", "_batch"].concat(),
            ["submit", "_replace"].concat(),
            ["cancel", "_order"].concat(),
            ["/", "orders"].concat(),
            ["positions/", "instructions"].concat(),
            ["Method::", "PATCH"].concat(),
            ["Method::", "PUT"].concat(),
        ]
        .into();
        for (name, src) in sources {
            let code = src.split("#[cfg(test)]").next().unwrap_or(src);
            for b in &banned {
                assert!(!code.contains(b.as_str()), "{name} mentions `{b}`");
            }
        }
    }
}
