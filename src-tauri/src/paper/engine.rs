//! The practice fill engine (TASKS.md N2-02; IPC.md `commands/paper.rs`, `paper-update`).
//!
//! - **Preview** ([`PaperEngine::preview`]): fresh instruments (read-only GETs), the
//!   V-rules (`orders::validate_fields`, the same function `preview_batch` uses), the shapes
//!   a practice order can take (LIMIT/MARKET, DAY/GTC, SOR, regular hours, stocks and funds;
//!   the same messages as SAFETY.md N-1/N-4), "never more than you own", then the N-rules
//!   hook ([`GuidedRules`], a no-op until N3 wires `guided::rules::check` in), then entries
//!   computed locally from a fresh snapshot (no ClearStreet preview call). The batch is
//!   stored under a **paper token** (`pt-…`, 60 s, single use) in this engine's own map:
//!   `submit_batch` can't use it, and `paper_submit` can't use a real `pv-…` token.
//! - **Submit** ([`PaperEngine::begin_submit`] → dialogs in `commands/paper.rs` →
//!   [`PaperEngine::consume`] → [`PaperEngine::execute`]): a **fresh** snapshot, then MARKET
//!   BUY at the ask / SELL at the bid; a marketable LIMIT fills at once (at the ask / bid);
//!   otherwise it rests `open`. No snapshot → `rejected` "No live price right now." No
//!   partial fills, no fees.
//! - **Resting orders** ([`PaperEngine::process_quotes`]): the quote poller polls the
//!   instruments of open paper orders and paper positions under the owner
//!   [`QUOTE_OWNER`]; each `market-data` poll fills a resting LIMIT whose quote crosses,
//!   but only from a quote timestamped at or after the order was placed (ask time for a
//!   buy, bid time for a sell); a snapshot without that time is skipped.
//!   Cash isn't reserved for open limit buys: it is checked again at the fill (the ledger
//!   rejects a buy the cash no longer covers, so cash never goes negative).
//! - **DAY expiry** ([`day_order_expiry`]): a DAY order ends at the first 16:00 New York
//!   time on a weekday after it was placed (DST-safe, the same US rule as the rest of the
//!   app). Holidays aren't skipped: a DAY order placed on a market holiday ends at 16:00
//!   that day. Checked on every quote poll and by a once-a-minute sweep.
//! - Every change emits `paper-update` (through [`EngineHooks`]); fills and resets also
//!   tell plan health (practice money) that holdings changed. A submit or poll that fails
//!   part-way still does this for what already happened, then returns the error.
//! - A preview stores its token only if no reset or mode/money change happened while it
//!   ran ([`PaperEngine::preview_checked`]).
//! - Amounts use checked arithmetic ([`crate::checked`]): an overflow is `validation`
//!   "That amount is too large.", never a panic. Quantities are capped at
//!   [`ledger::MAX_QUANTITY`].
//!
//! Reads only through [`ReadOnlyApi`] (SAFETY.md N-9): this file must stay free of the
//! names `n9_paper_never_references_trading_guard` looks for.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeZone, Utc, Weekday};
use rust_decimal::{Decimal, RoundingStrategy};
use rust_decimal_macros::dec;
use serde::Serialize;

use crate::checked;
use crate::clearstreet::envelope::Envelope;
use crate::clearstreet::models::{
    Instrument, MarketDataSnapshot, OrderType, Position, PositionIntent, PositionType,
    SecurityType, Side, TimeInForce,
};
use crate::clearstreet::read_only::ReadOnlyApi;
use crate::commands::accounts::new_york_local;
use crate::commands::market::instrument_path_segment;
use crate::db::Db;
use crate::error::{AppError, ErrorKind};
use crate::orders::draft::{parse_decimal, present};
use crate::orders::summary::{LineStyle, fmt_money, order_line};
use crate::orders::validate::looks_like_osi;
use crate::orders::{OrderDraft, StrategyKind, ValidationContext, validate_fields};
use crate::paper::fills::{NO_LIVE_PRICE_MESSAGE, PaperQuote, SNAPSHOT_PATH, fill_price};
use crate::paper::ledger::{
    self, FillOutcome, NewPaperOrder, PaperAccount, PaperFill, PaperOrder, PaperOrderStatus,
    PaperOrderType, PaperPosition, PaperSide, PaperTimeInForce,
};

/// The quote poller owner for practice instruments (open paper orders and positions).
/// Reserved: only this engine sets it (`set_quote_subscriptions` refuses it).
pub const QUOTE_OWNER: &str = "paper";
/// A paper token lives this long (same as a real preview token, S-6).
pub const TOKEN_TTL: Duration = Duration::seconds(60);
/// Most orders in one paper batch (same as S-14).
pub const MAX_BATCH: usize = 50;
/// `paper_create_account` / `paper_reset_account` bounds, whole dollars.
pub const MIN_STARTING_CASH: Decimal = dec!(1000);
pub const MAX_STARTING_CASH: Decimal = dec!(1000000);
/// `paper_list_orders`: newest first, at most this many.
pub const ORDERS_LIMIT: u32 = 200;
/// `paper_list_fills` page size.
pub const FILLS_PAGE: u32 = 50;
/// Fills carried by `paper-update`.
pub const RECENT_FILLS: u32 = 20;
/// Open orders looked at per sweep (far more than anyone keeps open).
const OPEN_ORDERS_SCAN: u32 = 10_000;
/// DAY orders end at this New York wall-clock time.
pub const DAY_CLOSE: NaiveTime = match NaiveTime::from_hms_opt(16, 0, 0) {
    Some(t) => t,
    None => panic!("16:00 is a valid time"),
};

pub const MSG_BATCH_EMPTY: &str = "Add at least one order to the batch.";
pub const MSG_BATCH_LIMIT: &str = "Batches are limited to 50 orders.";
pub const MSG_DRAFTS_INVALID: &str = "Some orders need attention.";
pub const MSG_TOKEN_EXPIRED: &str = "Preview expired. Preview again.";
/// `blocked` when a reset or a mode/money change happened while a preview ran (L1).
pub const MSG_STATE_CHANGED: &str = "Your practice account or mode changed. Preview again.";
pub const MSG_ALREADY_CONFIRMING: &str = "This batch is already waiting for your confirmation.";
pub const MSG_NOTHING_READY: &str =
    "Nothing to send: every order in this preview was rejected. Fix them and preview again.";
pub const MSG_STARTING_CASH: &str = "Use a whole-dollar amount from $1,000 to $1,000,000.";
pub const MSG_PAGE_TOKEN: &str = "That page token isn't valid.";
pub const MSG_ORDER_FILTER: &str = "Use \"open\" or \"all\".";
// What a practice order can be (the ledger holds only these). Same texts as SAFETY.md
// N-1/N-4, so the user sees one message whichever check stops the draft.
pub const MSG_INSTRUMENT: &str = "Guided mode trades stocks and funds only.";
pub const MSG_OPTION: &str = "Options are view-only in Guided mode.";
pub const MSG_ORDER_TYPE: &str = "Guided mode uses limit or market orders only.";
pub const MSG_TIF: &str = "Guided mode uses Day or Good-till-cancel orders only.";
pub const MSG_STRATEGY: &str = "Guided mode uses smart routing (SOR) only.";
pub const MSG_EXTENDED_HOURS: &str = "Guided mode doesn't trade outside regular hours.";
/// `error_type` of a preview entry without a price to estimate from.
pub const NO_PRICE_TYPE: &str = "NO_PRICE";

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;

// ---------------------------------------------------------------------------------------
// IPC views (IPC.md `commands/paper.rs`)
// ---------------------------------------------------------------------------------------

/// IPC.md `PaperAccount`. `equity` = cash + `marketValue`; a position without a quote yet
/// counts at its cost.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperAccountView {
    pub id: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub starting_cash: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub cash: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub equity: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub market_value: Decimal,
    pub created_at: String,
    pub reset_count: i64,
}

/// IPC.md `PaperPosition`, valued from the quote cache (owner [`QUOTE_OWNER`]).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperPositionView {
    pub instrument_id: String,
    pub symbol: String,
    pub name: String,
    #[serde(with = "rust_decimal::serde::str")]
    pub quantity: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub avg_price: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub cost_basis: Decimal,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub last_price: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub market_value: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub unrealized_pnl: Option<Decimal>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub unrealized_pnl_pct: Option<Decimal>,
}

/// IPC.md `PaperOrder`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperOrderView {
    pub id: String,
    pub draft: OrderDraft,
    pub status: &'static str,
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "rust_decimal::serde::str_option"
    )]
    pub limit_price: Option<Decimal>,
    #[serde(
        skip_serializing_if = "Option::is_none",
        with = "rust_decimal::serde::str_option"
    )]
    pub filled_price: Option<Decimal>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub filled_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reject_reason: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// IPC.md `PaperFill`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperFillView {
    pub id: String,
    pub order_id: String,
    pub instrument_id: String,
    pub symbol: String,
    pub side: &'static str,
    #[serde(with = "rust_decimal::serde::str")]
    pub quantity: Decimal,
    #[serde(with = "rust_decimal::serde::str")]
    pub price: Decimal,
    pub at: String,
}

/// IPC.md `PaperSubmitResult`.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct PaperSubmitResult {
    pub filled: Vec<PaperOrderView>,
    pub open: Vec<PaperOrderView>,
    pub rejected: Vec<PaperOrderView>,
}

/// `paper_list_fills` result.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperFillsPage {
    pub items: Vec<PaperFillView>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_page_token: Option<String>,
}

/// Payload of `paper-update` (IPC.md § Events).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaperUpdate {
    pub at: String,
    pub account: PaperAccountView,
    pub positions: Vec<PaperPositionView>,
    pub open_orders: Vec<PaperOrderView>,
    pub recent_fills: Vec<PaperFillView>,
}

// ---------------------------------------------------------------------------------------
// Stored paper batches and the N-rules hook
// ---------------------------------------------------------------------------------------

/// What a preview entry said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PaperEntryOutcome {
    Ready {
        net_amount: Decimal,
        gross_amount: Decimal,
        buying_power_before: Decimal,
        buying_power_after: Decimal,
        buying_power_change: Decimal,
        equity_after: Decimal,
    },
    Rejected {
        error_type: String,
        message: String,
    },
}

/// One order of a paper batch, exactly as it will be placed.
#[derive(Debug, Clone, PartialEq)]
pub struct PaperStoredOrder {
    /// The paper order id (`pp-…`) it will be placed under.
    pub id: String,
    pub draft_id: String,
    pub order: NewPaperOrder,
    /// `BUY 10 AAPL LMT 150.00 DAY · OPEN`.
    pub summary: String,
    /// The native dialog line (UI_SPEC §6.3 style).
    pub dialog_line: String,
    pub outcome: PaperEntryOutcome,
}

impl PaperStoredOrder {
    pub fn is_ready(&self) -> bool {
        matches!(self.outcome, PaperEntryOutcome::Ready { .. })
    }
}

/// N-6: the stored batch can't be submitted before `until`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoolOff {
    pub until: DateTime<Utc>,
    /// The order's size as a percent of the portfolio, for the message.
    pub pct: String,
}

/// What the N-rules decided for a paper batch (SAFETY.md §9.2). Empty until N3.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuidedGate {
    pub cool_off: Option<CoolOff>,
    /// N-5: the "Go above your plan's limit?" dialog message, raised before the practice
    /// order dialog.
    pub acknowledge: Option<String>,
}

/// Everything stored under one paper token.
#[derive(Debug, Clone, PartialEq)]
pub struct PaperBatch {
    pub token: String,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    pub orders: Vec<PaperStoredOrder>,
    pub guided: GuidedGate,
}

impl PaperBatch {
    pub fn ready_orders(&self) -> Vec<&PaperStoredOrder> {
        self.orders.iter().filter(|o| o.is_ready()).collect()
    }
}

/// The paper state the N-rules see (fresh at preview).
pub struct RuleContext<'a> {
    pub now: DateTime<Utc>,
    pub account: &'a PaperAccount,
    pub positions: &'a [PaperPosition],
    pub open_orders: &'a [PaperOrder],
    pub drafts: &'a [OrderDraft],
    /// Parallel to `drafts`; every entry resolved (the V-rules passed).
    pub instruments: &'a [Instrument],
    /// Fresh quotes by instrument id (missing when the snapshot had none).
    pub quotes: &'a HashMap<String, PaperQuote>,
}

/// The N-rules hook point: N3 passes a closure that runs the shared
/// `guided::rules::check` against paper state. `Err` blocks the whole preview.
pub type GuidedRules = Arc<dyn Fn(&RuleContext<'_>) -> Result<GuidedGate, AppError> + Send + Sync>;

/// N2: no N-rules yet.
pub fn no_guided_rules() -> GuidedRules {
    Arc::new(|_| Ok(GuidedGate::default()))
}

/// The N-6 message (exact SAFETY.md text).
pub fn cool_off_message(c: &CoolOff, now: DateTime<Utc>) -> String {
    let ms = (c.until - now).num_milliseconds().max(0);
    let secs = (ms + 999) / 1000;
    format!(
        "Take a moment: this order is {}% of your portfolio. You can submit in {secs} s.",
        c.pct
    )
}

// ---------------------------------------------------------------------------------------
// Dialog copy (UI_SPEC §10.11)
// ---------------------------------------------------------------------------------------

/// Title, message and buttons of a native dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogCopy {
    pub title: String,
    pub message: String,
    pub safe_label: String,
    pub confirm_label: String,
}

/// UI_SPEC §10.11 "Practice order": Title `Send {n} practice order(s)?`, message
/// `PRACTICE MONEY: nothing is sent to ClearStreet.`, a blank line, one line per order,
/// a blank line, `Est. cost|proceeds  ${x}`; buttons `Cancel` / `Send practice order(s)`.
/// `validation` "That amount is too large." if the estimate overflows.
pub fn practice_dialog_copy(orders: &[&PaperStoredOrder]) -> Result<DialogCopy, AppError> {
    let n = orders.len();
    let plural = if n == 1 { "" } else { "s" };
    let mut net = Decimal::ZERO;
    for o in orders {
        if let PaperEntryOutcome::Ready { net_amount, .. } = o.outcome {
            net = match o.order.side {
                PaperSide::Buy => checked::add(net, net_amount.abs())?,
                PaperSide::Sell => checked::sub(net, net_amount.abs())?,
            };
        }
    }
    let estimate = if net.is_sign_negative() && !net.is_zero() {
        format!("Est. proceeds  {}", fmt_money(net.abs()))
    } else {
        format!("Est. cost  {}", fmt_money(net))
    };
    let lines: Vec<&str> = orders.iter().map(|o| o.dialog_line.as_str()).collect();
    Ok(DialogCopy {
        title: format!("Send {n} practice order{plural}?"),
        message: format!(
            "PRACTICE MONEY: nothing is sent to ClearStreet.\n\n{}\n\n{estimate}",
            lines.join("\n")
        ),
        safe_label: "Cancel".to_string(),
        confirm_label: format!("Send practice order{plural}"),
    })
}

/// UI_SPEC §10.11 "Reset practice account".
pub fn reset_dialog_copy() -> DialogCopy {
    DialogCopy {
        title: "Reset practice account?".to_string(),
        message: "All practice orders and holdings will be deleted and your practice cash set \
                  back. Your journal is kept."
            .to_string(),
        safe_label: "Keep account".to_string(),
        confirm_label: "Reset".to_string(),
    }
}

/// UI_SPEC §10.11 "Go above your plan's limit?" (N-5), with the gate's message.
pub fn acknowledge_dialog_copy(message: &str) -> DialogCopy {
    DialogCopy {
        title: "Go above your plan's limit?".to_string(),
        message: format!("{message}\n\nYou can change your limits in your plan."),
        safe_label: "Keep within plan".to_string(),
        confirm_label: "Go above limit".to_string(),
    }
}

// ---------------------------------------------------------------------------------------
// Time: DAY expiry
// ---------------------------------------------------------------------------------------

/// UTC instant of a New York wall-clock time on `date` (DST-safe: tries EDT, then EST,
/// and keeps the one that maps back to the same wall-clock time).
pub fn new_york_to_utc(date: NaiveDate, time: NaiveTime) -> DateTime<Utc> {
    let local = date.and_time(time);
    for offset in [4, 5] {
        let candidate = Utc.from_utc_datetime(&(local + Duration::hours(offset)));
        if new_york_local(candidate) == local {
            return candidate;
        }
    }
    // A wall-clock time inside the spring-forward gap (02:00–03:00) doesn't exist; never
    // the case for 16:00.
    Utc.from_utc_datetime(&(local + Duration::hours(5)))
}

/// When a DAY order placed at `created_at` expires: 16:00 New York time that day if it
/// was placed before 16:00 on a weekday, else 16:00 on the next weekday.
pub fn day_order_expiry(created_at: DateTime<Utc>) -> DateTime<Utc> {
    let local = new_york_local(created_at);
    let mut date = local.date();
    if local.time() >= DAY_CLOSE {
        date = date.succ_opt().unwrap_or(date);
    }
    while matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
        date = date.succ_opt().unwrap_or(date);
    }
    new_york_to_utc(date, DAY_CLOSE)
}

fn is_expired(order: &PaperOrder, now: DateTime<Utc>) -> bool {
    order.time_in_force == PaperTimeInForce::Day && now >= day_order_expiry(order.created_at)
}

// ---------------------------------------------------------------------------------------
// Validation helpers
// ---------------------------------------------------------------------------------------

/// `startingCash` (IPC.md): whole dollars, 1,000–1,000,000 → `validation`
/// `details.startingCash`.
pub fn validate_starting_cash(input: &str) -> Result<Decimal, AppError> {
    match parse_decimal(input) {
        Some(d) if d.fract().is_zero() && (MIN_STARTING_CASH..=MAX_STARTING_CASH).contains(&d) => {
            Ok(d.trunc())
        }
        _ => {
            let mut details = std::collections::BTreeMap::new();
            details.insert("startingCash".to_string(), MSG_STARTING_CASH.to_string());
            Err(AppError::validation(details))
        }
    }
}

/// The page token of `paper_list_fills` is the offset of the page's first fill.
pub fn parse_page_token(token: Option<&str>) -> Result<u32, AppError> {
    match token {
        None => Ok(0),
        Some(t) => t.parse::<u32>().map_err(|_| {
            let mut details = std::collections::BTreeMap::new();
            details.insert("pageToken".to_string(), MSG_PAGE_TOKEN.to_string());
            AppError::validation(details)
        }),
    }
}

/// The shapes a practice order can take; `blocked` with the N-1/N-4 message otherwise.
fn paper_shape(
    draft: &OrderDraft,
    inst: &Instrument,
) -> Result<(PaperSide, PaperOrderType, PaperTimeInForce), AppError> {
    if inst.instrument_type == Some(SecurityType::Option) || looks_like_osi(&draft.symbol) {
        return Err(AppError::blocked(MSG_OPTION));
    }
    if inst.instrument_type != Some(SecurityType::CommonStock) {
        return Err(AppError::blocked(MSG_INSTRUMENT));
    }
    let order_type = match draft.order_type {
        OrderType::Limit => PaperOrderType::Limit,
        OrderType::Market => PaperOrderType::Market,
        _ => return Err(AppError::blocked(MSG_ORDER_TYPE)),
    };
    let tif = match draft.time_in_force {
        TimeInForce::Day => PaperTimeInForce::Day,
        TimeInForce::GoodTillCancel => PaperTimeInForce::GoodTillCancel,
        _ => return Err(AppError::blocked(MSG_TIF)),
    };
    if draft.strategy != StrategyKind::Sor {
        return Err(AppError::blocked(MSG_STRATEGY));
    }
    if draft.extended_hours {
        return Err(AppError::blocked(MSG_EXTENDED_HOURS));
    }
    let side = match draft.side {
        Side::Buy => PaperSide::Buy,
        Side::Sell => PaperSide::Sell,
        // Validation already refused it (MSG_SIDE).
        Side::Other => return Err(AppError::internal("Validated draft without a side.")),
    };
    Ok((side, order_type, tif))
}

/// The instrument a draft trades (read-only GET): by `instrumentId` when given, else by
/// symbol. `None` when it doesn't resolve or resolves to another symbol (V-1 then fails).
async fn resolve_instrument(
    api: &dyn ReadOnlyApi,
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
    let Ok(segment) = instrument_path_segment(key) else {
        return Ok(None);
    };
    match api
        .get_json(&format!("/v1/instruments/{segment}"), &[])
        .await
    {
        Ok(env) if env.http_status < 400 => match env.data {
            Some(data) if !data.is_null() => {
                let inst: Instrument = serde_json::from_value(data)?;
                Ok((inst.symbol == draft.symbol).then_some(inst))
            }
            _ => Ok(None),
        },
        Ok(_) => Ok(None),
        Err(e) if matches!(e.kind, ErrorKind::Api | ErrorKind::Validation) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Fresh snapshots for `ids` (one read-only GET; at most 50 ids per batch).
async fn fetch_snapshots(
    api: &dyn ReadOnlyApi,
    ids: &[String],
) -> Result<Vec<MarketDataSnapshot>, AppError> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let env: Envelope<serde_json::Value> = api
        .get_json(SNAPSHOT_PATH, &[("instrument_ids", ids.join(","))])
        .await?;
    Ok(match env.data {
        Some(data) if !data.is_null() => serde_json::from_value(data)?,
        _ => Vec::new(),
    })
}

fn unique_ids<'a>(ids: impl Iterator<Item = &'a str>) -> Vec<String> {
    let set: BTreeSet<&str> = ids.collect();
    set.into_iter().map(str::to_string).collect()
}

fn money2(d: Decimal) -> Decimal {
    d.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero)
}

/// L2: the snapshot's quote on `side` (ask for a buy, bid for a sell) carries a timestamp
/// at or after `since`. `false` without a timestamp (not usable for a resting fill).
fn quote_is_after(s: &MarketDataSnapshot, side: PaperSide, since: DateTime<Utc>) -> bool {
    let at = s.last_quote.as_ref().and_then(|q| match side {
        PaperSide::Buy => q.ask_timestamp,
        PaperSide::Sell => q.bid_timestamp,
    });
    at.is_some_and(|t| t >= since)
}

/// The price a holding is valued at: last trade, else bid, else ask (all > 0).
fn mark_price(s: &MarketDataSnapshot) -> Option<Decimal> {
    let positive = |p: Option<Decimal>| p.filter(|p| *p > Decimal::ZERO);
    positive(s.last_trade.as_ref().map(|t| t.price))
        .or_else(|| positive(s.last_quote.as_ref().and_then(|q| q.bid)))
        .or_else(|| positive(s.last_quote.as_ref().and_then(|q| q.ask)))
}

// ---------------------------------------------------------------------------------------
// The engine
// ---------------------------------------------------------------------------------------

/// Emits `paper-update`.
pub type PaperEmitter = Arc<dyn Fn(&PaperUpdate) + Send + Sync>;
/// Points the quote poller's [`QUOTE_OWNER`] subscription at these instrument ids.
pub type WatchSetter = Arc<dyn Fn(Vec<String>) + Send + Sync>;
/// Practice holdings or cash changed (a fill or a reset): plan health may have changed.
pub type HoldingsChanged = Arc<dyn Fn() + Send + Sync>;

/// Set once at startup (the engine is built before the event plumbing exists in tests).
pub struct EngineHooks {
    pub emit: PaperEmitter,
    pub watch: WatchSetter,
    pub holdings_changed: HoldingsChanged,
}

#[derive(Debug, Clone, Default)]
struct CachedQuote {
    mark: Option<Decimal>,
    name: Option<String>,
}

struct TokenSlot {
    batch: Arc<PaperBatch>,
    confirming: bool,
}

/// The practice engine, shared through `AppState.paper`.
pub struct PaperEngine {
    db: Arc<Db>,
    api: Arc<dyn ReadOnlyApi>,
    clock: Clock,
    rules: GuidedRules,
    /// Paper tokens: this engine's own map, never the real `PreviewStore`.
    tokens: Mutex<HashMap<String, TokenSlot>>,
    /// Latest mark price and name per instrument (from polls and fresh reads).
    quotes: Mutex<HashMap<String, CachedQuote>>,
    /// Instruments of open orders and positions (what [`QUOTE_OWNER`] polls).
    watched: Mutex<Vec<String>>,
    /// Instruments of positions only (daily closes recorder).
    position_ids: Mutex<Vec<String>>,
    /// One state change at a time: a poll fill can't interleave with a submit, cancel,
    /// expiry or reset.
    work: tokio::sync::Mutex<()>,
    hooks: OnceLock<EngineHooks>,
    /// Bumped (under the `tokens` lock) every time the paper tokens are dropped: a reset
    /// or a mode/money change. A preview that started before a bump never stores (L1).
    token_epoch: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Plain maps: a poisoned lock still holds consistent data.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl PaperEngine {
    pub fn new(db: Arc<Db>, api: Arc<dyn ReadOnlyApi>, clock: Clock, rules: GuidedRules) -> Self {
        Self {
            db,
            api,
            clock,
            rules,
            tokens: Mutex::new(HashMap::new()),
            quotes: Mutex::new(HashMap::new()),
            watched: Mutex::new(Vec::new()),
            position_ids: Mutex::new(Vec::new()),
            work: tokio::sync::Mutex::new(()),
            hooks: OnceLock::new(),
            token_epoch: AtomicU64::new(0),
        }
    }

    /// Installs the event hooks. Only the first call takes effect.
    pub fn set_hooks(&self, hooks: EngineHooks) {
        if self.hooks.set(hooks).is_err() {
            tracing::warn!("paper engine hooks already set; ignored");
        }
    }

    fn now(&self) -> DateTime<Utc> {
        (self.clock)()
    }

    async fn blocking<T, F>(&self, f: F) -> Result<T, AppError>
    where
        T: Send + 'static,
        F: FnOnce(&Db) -> Result<T, AppError> + Send + 'static,
    {
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || f(&db))
            .await
            .map_err(AppError::from)?
    }

    // ---- quotes ----------------------------------------------------------------------

    fn remember(&self, snapshots: &[MarketDataSnapshot], only_watched: bool) {
        let watched: BTreeSet<String> = if only_watched {
            lock(&self.watched).iter().cloned().collect()
        } else {
            BTreeSet::new()
        };
        let mut cache = lock(&self.quotes);
        for s in snapshots {
            if only_watched && !watched.contains(&s.instrument_id) {
                continue;
            }
            let entry = cache.entry(s.instrument_id.clone()).or_default();
            if let Some(mark) = mark_price(s) {
                entry.mark = Some(mark);
            }
            if let Some(name) = s.name.as_ref().filter(|n| !n.trim().is_empty()) {
                entry.name = Some(name.clone());
            }
        }
    }

    fn remember_name(&self, inst: &Instrument) {
        if let Some(name) = inst.name.as_ref().filter(|n| !n.trim().is_empty()) {
            lock(&self.quotes).entry(inst.id.clone()).or_default().name = Some(name.clone());
        }
    }

    /// Fresh quotes by instrument id; a failed read is logged and gives none (the caller
    /// treats a missing quote as "no live price").
    async fn fresh_quotes(&self, ids: &[String]) -> HashMap<String, PaperQuote> {
        match fetch_snapshots(self.api.as_ref(), ids).await {
            Ok(list) => {
                self.remember(&list, false);
                list.iter()
                    .filter(|s| ids.contains(&s.instrument_id))
                    .map(|s| (s.instrument_id.clone(), PaperQuote::from_snapshot(s)))
                    .collect()
            }
            Err(e) => {
                tracing::warn!(kind = ?e.kind, error = %e.message, request_id = ?e.request_id, "practice quote read failed");
                HashMap::new()
            }
        }
    }

    /// Instrument ids the quote poller should poll for practice (open orders and
    /// positions), as last refreshed.
    pub fn watched_ids(&self) -> Vec<String> {
        lock(&self.watched).clone()
    }

    /// Instrument ids of practice positions, as last refreshed (daily closes recorder).
    pub fn position_ids(&self) -> Vec<String> {
        lock(&self.position_ids).clone()
    }

    /// Re-reads open orders and positions and points the [`QUOTE_OWNER`] subscription at
    /// their instruments. Failures are logged (the old subscription stays).
    pub async fn refresh_watch(&self) {
        let read = self
            .blocking(|db| {
                Ok((
                    ledger::list_orders(db, true, OPEN_ORDERS_SCAN)?,
                    ledger::list_positions(db)?,
                ))
            })
            .await;
        let (open, positions) = match read {
            Ok(r) => r,
            Err(e) => {
                tracing::warn!(error = %e.message, "couldn't read practice orders to watch");
                return;
            }
        };
        let pos_ids = unique_ids(positions.iter().map(|p| p.instrument_id.as_str()));
        let ids = unique_ids(
            open.iter()
                .map(|o| o.instrument_id.as_str())
                .chain(pos_ids.iter().map(String::as_str)),
        );
        *lock(&self.position_ids) = pos_ids;
        *lock(&self.watched) = ids.clone();
        lock(&self.quotes).retain(|id, _| ids.contains(id));
        if let Some(h) = self.hooks.get() {
            (h.watch)(ids);
        }
    }

    // ---- views -----------------------------------------------------------------------

    fn position_view(&self, p: &PaperPosition) -> Result<PaperPositionView, AppError> {
        let cached = lock(&self.quotes).get(&p.instrument_id).cloned();
        let last = cached.as_ref().and_then(|c| c.mark);
        let cost_basis = money2(checked::mul(p.quantity, p.avg_price)?);
        let market_value = last
            .map(|px| checked::mul(p.quantity, px).map(money2))
            .transpose()?;
        let unrealized = market_value
            .map(|mv| checked::sub(mv, cost_basis))
            .transpose()?;
        let pct = unrealized
            .filter(|_| cost_basis > Decimal::ZERO)
            .map(|u| checked::mul(checked::div(u, cost_basis)?, dec!(100)).map(money2))
            .transpose()?;
        Ok(PaperPositionView {
            instrument_id: p.instrument_id.clone(),
            symbol: p.symbol.clone(),
            name: cached
                .and_then(|c| c.name)
                .unwrap_or_else(|| p.symbol.clone()),
            quantity: p.quantity.normalize(),
            avg_price: p.avg_price.normalize(),
            cost_basis,
            last_price: last,
            market_value,
            unrealized_pnl: unrealized,
            unrealized_pnl_pct: pct,
        })
    }

    fn account_view(
        &self,
        a: &PaperAccount,
        positions: &[PaperPosition],
    ) -> Result<PaperAccountView, AppError> {
        let mut market_value = Decimal::ZERO;
        for p in positions {
            let v = self.position_view(p)?;
            market_value = checked::add(market_value, v.market_value.unwrap_or(v.cost_basis))?;
        }
        Ok(PaperAccountView {
            id: a.id.clone(),
            starting_cash: a.starting_cash.normalize(),
            cash: a.cash,
            equity: checked::add(a.cash, market_value)?,
            market_value,
            created_at: a.created_at.to_rfc3339(),
            reset_count: a.reset_count,
        })
    }

    fn order_view(o: &PaperOrder, fill: Option<&PaperFill>) -> Result<PaperOrderView, AppError> {
        let draft: OrderDraft = serde_json::from_str(&o.draft_json).map_err(|e| {
            AppError::bug(format_args!("paper order {} has a bad draft: {e}", o.id))
        })?;
        Ok(PaperOrderView {
            id: o.id.clone(),
            draft,
            status: o.status.as_str(),
            limit_price: o.limit_price,
            filled_price: fill.map(|f| f.price),
            filled_at: fill.map(|f| f.at.to_rfc3339()),
            reject_reason: o.reject_reason.clone(),
            created_at: o.created_at.to_rfc3339(),
            updated_at: o.updated_at.to_rfc3339(),
        })
    }

    fn fill_view(f: &PaperFill) -> PaperFillView {
        PaperFillView {
            id: f.id.clone(),
            order_id: f.order_id.clone(),
            instrument_id: f.instrument_id.clone(),
            symbol: f.symbol.clone(),
            side: f.side.as_str(),
            quantity: f.quantity.normalize(),
            price: f.price,
            at: f.at.to_rfc3339(),
        }
    }

    /// Builds and emits `paper-update` (nothing without an account or hooks). Failures
    /// are logged: the change already happened.
    async fn emit_update(&self) {
        let Some(hooks) = self.hooks.get() else {
            return;
        };
        match self.update().await {
            Ok(Some(update)) => (hooks.emit)(&update),
            Ok(None) => {}
            Err(e) => tracing::warn!(error = %e.message, "couldn't build paper-update"),
        }
    }

    /// The `paper-update` payload for the current state (`None` without an account).
    pub async fn update(&self) -> Result<Option<PaperUpdate>, AppError> {
        let (account, positions, open, fills) = self
            .blocking(|db| {
                Ok((
                    ledger::get_account(db)?,
                    ledger::list_positions(db)?,
                    ledger::list_orders(db, true, ORDERS_LIMIT)?,
                    ledger::list_fills(db, 0, RECENT_FILLS)?,
                ))
            })
            .await?;
        let Some(account) = account else {
            return Ok(None);
        };
        Ok(Some(PaperUpdate {
            at: self.now().to_rfc3339(),
            account: self.account_view(&account, &positions)?,
            positions: positions
                .iter()
                .map(|p| self.position_view(p))
                .collect::<Result<_, _>>()?,
            open_orders: open
                .iter()
                .map(|o| Self::order_view(o, None))
                .collect::<Result<_, _>>()?,
            recent_fills: fills.iter().map(Self::fill_view).collect(),
        }))
    }

    fn holdings_changed(&self) {
        if let Some(h) = self.hooks.get() {
            (h.holdings_changed)();
        }
    }

    // ---- account ---------------------------------------------------------------------

    pub async fn get_account(&self) -> Result<Option<PaperAccountView>, AppError> {
        let (account, positions) = self
            .blocking(|db| Ok((ledger::get_account(db)?, ledger::list_positions(db)?)))
            .await?;
        account
            .map(|a| self.account_view(&a, &positions))
            .transpose()
    }

    /// `startingCash` already validated ([`validate_starting_cash`]).
    pub async fn create_account(
        &self,
        starting_cash: Decimal,
    ) -> Result<PaperAccountView, AppError> {
        let now = self.now();
        let account = self
            .blocking(move |db| ledger::create_account(db, starting_cash, now))
            .await?;
        self.emit_update().await;
        self.holdings_changed();
        self.account_view(&account, &[])
    }

    /// `blocked` "Create a practice account first." without one (checked before the reset
    /// dialog).
    pub async fn require_account(&self) -> Result<PaperAccount, AppError> {
        self.blocking(ledger::get_account)
            .await?
            .ok_or_else(|| AppError::blocked(ledger::NO_ACCOUNT_MESSAGE))
    }

    /// Reset (after the dialog): one transaction in the ledger; paper tokens dropped.
    pub async fn reset_account(
        &self,
        starting_cash: Decimal,
    ) -> Result<PaperAccountView, AppError> {
        let _work = self.work.lock().await;
        let now = self.now();
        let account = self
            .blocking(move |db| ledger::reset_account(db, starting_cash, now))
            .await?;
        self.invalidate_tokens();
        self.refresh_watch().await;
        self.emit_update().await;
        self.holdings_changed();
        self.account_view(&account, &[])
    }

    pub async fn positions(&self) -> Result<Vec<PaperPositionView>, AppError> {
        let positions = self.blocking(ledger::list_positions).await?;
        positions.iter().map(|p| self.position_view(p)).collect()
    }

    /// Newest first, at most [`ORDERS_LIMIT`]. Expired DAY orders are swept first.
    pub async fn list_orders(&self, open_only: bool) -> Result<Vec<PaperOrderView>, AppError> {
        if let Err(e) = self.expire_due().await {
            tracing::warn!(error = %e.message, "couldn't expire practice DAY orders");
        }
        let rows = self
            .blocking(move |db| {
                let orders = ledger::list_orders(db, open_only, ORDERS_LIMIT)?;
                orders
                    .into_iter()
                    .map(|o| {
                        let fill = if o.status == PaperOrderStatus::Filled {
                            ledger::fill_for_order(db, &o.id)?
                        } else {
                            None
                        };
                        Ok((o, fill))
                    })
                    .collect::<Result<Vec<_>, AppError>>()
            })
            .await?;
        rows.iter()
            .map(|(o, f)| Self::order_view(o, f.as_ref()))
            .collect()
    }

    pub async fn list_fills(&self, page_token: Option<&str>) -> Result<PaperFillsPage, AppError> {
        let offset = parse_page_token(page_token)?;
        let mut fills = self
            .blocking(move |db| ledger::list_fills(db, offset, FILLS_PAGE + 1))
            .await?;
        let more = fills.len() > FILLS_PAGE as usize;
        fills.truncate(FILLS_PAGE as usize);
        Ok(PaperFillsPage {
            items: fills.iter().map(Self::fill_view).collect(),
            next_page_token: more.then(|| offset.saturating_add(FILLS_PAGE).to_string()),
        })
    }

    // ---- tokens ----------------------------------------------------------------------

    /// Drops every paper token (mode or money change, reset) and bumps the token epoch, so
    /// a preview already running can't store its batch afterwards.
    pub fn invalidate_tokens(&self) {
        let mut tokens = lock(&self.tokens);
        tokens.clear();
        self.token_epoch.fetch_add(1, Ordering::SeqCst);
    }

    /// Live paper tokens (tests, diagnostics).
    pub fn token_count(&self) -> usize {
        lock(&self.tokens).len()
    }

    /// Stores `batch` unless the tokens were dropped (reset, mode or money change) since
    /// `epoch` was read, or `unchanged` says the mode changed: then `blocked`
    /// [`MSG_STATE_CHANGED`] and nothing is stored (L1). Checked under the `tokens` lock,
    /// which [`Self::invalidate_tokens`] also takes.
    fn store(
        &self,
        batch: PaperBatch,
        epoch: u64,
        unchanged: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Arc<PaperBatch>, AppError> {
        let batch = Arc::new(batch);
        let mut tokens = lock(&self.tokens);
        if self.token_epoch.load(Ordering::SeqCst) != epoch || !unchanged() {
            return Err(AppError::blocked(MSG_STATE_CHANGED));
        }
        // One live paper preview at a time, like real previews.
        tokens.clear();
        tokens.insert(
            batch.token.clone(),
            TokenSlot {
                batch: batch.clone(),
                confirming: false,
            },
        );
        Ok(batch)
    }

    /// Before the dialogs: the token exists, is unused and unexpired, its cool-off (N-6)
    /// has passed, and something in it can be placed. Marks it "confirming".
    pub fn begin_submit(&self, token: &str) -> Result<Arc<PaperBatch>, AppError> {
        let now = self.now();
        let mut tokens = lock(&self.tokens);
        let Some(slot) = tokens.get_mut(token) else {
            return Err(AppError::blocked(MSG_TOKEN_EXPIRED));
        };
        if now >= slot.batch.expires_at {
            tokens.remove(token);
            return Err(AppError::blocked(MSG_TOKEN_EXPIRED));
        }
        if slot.confirming {
            return Err(AppError::blocked(MSG_ALREADY_CONFIRMING));
        }
        if let Some(c) = &slot.batch.guided.cool_off
            && now < c.until
        {
            // N-6: refused, the token is kept.
            return Err(AppError::blocked(cool_off_message(c, now)));
        }
        if slot.batch.ready_orders().is_empty() {
            return Err(AppError::blocked(MSG_NOTHING_READY));
        }
        slot.confirming = true;
        Ok(slot.batch.clone())
    }

    /// A safe button: the token stays usable until it expires.
    pub fn cancel_submit(&self, token: &str) {
        if let Some(slot) = lock(&self.tokens).get_mut(token) {
            slot.confirming = false;
        }
    }

    /// After the confirm button: removes the token (single use) and returns its batch.
    /// Fails if it expired or was dropped while the dialog was open.
    pub fn consume(&self, token: &str) -> Result<Arc<PaperBatch>, AppError> {
        let now = self.now();
        let mut tokens = lock(&self.tokens);
        let ok = tokens
            .get(token)
            .is_some_and(|s| s.confirming && now < s.batch.expires_at);
        let slot = tokens.remove(token);
        match slot {
            Some(s) if ok => Ok(s.batch),
            _ => Err(AppError::blocked(MSG_TOKEN_EXPIRED)),
        }
    }

    // ---- preview ---------------------------------------------------------------------

    /// IPC.md `paper_preview` (see the module docs). Errors: `validation` (empty batch, more
    /// than 50 drafts, field errors keyed `"<draftId>.<field>"`), `blocked` (no account, a
    /// shape practice can't hold, selling more than you own, an N-rule).
    ///
    /// Without a mode check: [`Self::preview_checked`] is what `paper_preview` uses.
    pub async fn preview(
        &self,
        drafts: &[OrderDraft],
        guided_plan_id: Option<String>,
    ) -> Result<Arc<PaperBatch>, AppError> {
        self.preview_checked(drafts, guided_plan_id, &|| true).await
    }

    /// [`Self::preview`], refusing to store the batch (`blocked` [`MSG_STATE_CHANGED`]) if,
    /// while it read the account, instruments and quotes, the paper tokens were dropped
    /// (a reset, or a mode/money change) or `unchanged` (the caller's check of the mode
    /// epoch and money it captured before calling) returns false (L1).
    pub async fn preview_checked(
        &self,
        drafts: &[OrderDraft],
        guided_plan_id: Option<String>,
        unchanged: &(dyn Fn() -> bool + Send + Sync),
    ) -> Result<Arc<PaperBatch>, AppError> {
        // Before any await: a reset or mode change from here on refuses the store.
        let epoch = self.token_epoch.load(Ordering::SeqCst);
        let now = self.now();
        if drafts.is_empty() {
            return Err(AppError::new(ErrorKind::Validation, MSG_BATCH_EMPTY));
        }
        if drafts.len() > MAX_BATCH {
            return Err(AppError::new(ErrorKind::Validation, MSG_BATCH_LIMIT));
        }
        let (account, positions, open_orders) = self
            .blocking(|db| {
                Ok((
                    ledger::get_account(db)?,
                    ledger::list_positions(db)?,
                    ledger::list_orders(db, true, OPEN_ORDERS_SCAN)?,
                ))
            })
            .await?;
        let account = account.ok_or_else(|| AppError::blocked(ledger::NO_ACCOUNT_MESSAGE))?;

        // Fresh instruments (read-only).
        let mut resolved: HashMap<(Option<String>, String), Option<Instrument>> = HashMap::new();
        for d in drafts {
            let key = (d.instrument_id.clone(), d.symbol.clone());
            if let std::collections::hash_map::Entry::Vacant(slot) = resolved.entry(key) {
                slot.insert(resolve_instrument(self.api.as_ref(), d).await?);
            }
        }
        let instrument_of = |d: &OrderDraft| -> Option<&Instrument> {
            resolved
                .get(&(d.instrument_id.clone(), d.symbol.clone()))
                .and_then(Option::as_ref)
        };

        // V-rules: every draft, every field error.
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
            return Err(
                AppError::new(ErrorKind::Validation, MSG_DRAFTS_INVALID).with_details(details)
            );
        }

        // What practice can hold, and never more than you own (earlier drafts count).
        let mut instruments = Vec::with_capacity(drafts.len());
        let mut shapes = Vec::with_capacity(drafts.len());
        let mut selling: HashMap<String, Decimal> = HashMap::new();
        for d in drafts {
            let inst = instrument_of(d)
                .ok_or_else(|| AppError::internal("Validated draft without an instrument."))?
                .clone();
            let (side, order_type, tif) = paper_shape(d, &inst)?;
            let qty = parse_decimal(&d.quantity)
                .filter(|q| *q > Decimal::ZERO)
                .ok_or_else(|| AppError::internal("Validated draft without a quantity."))?;
            // M1: a sane cap keeps every amount below far from `Decimal`'s limit.
            if qty > ledger::MAX_QUANTITY {
                let mut details = std::collections::BTreeMap::new();
                details.insert(
                    format!("{}.quantity", d.draft_id),
                    ledger::MSG_QUANTITY_TOO_LARGE.to_string(),
                );
                return Err(
                    AppError::new(ErrorKind::Validation, MSG_DRAFTS_INVALID).with_details(details)
                );
            }
            if side == PaperSide::Sell {
                let held = positions
                    .iter()
                    .find(|p| p.instrument_id == inst.id)
                    .map_or(Decimal::ZERO, |p| p.quantity);
                let waiting = checked::sum(
                    open_orders
                        .iter()
                        .filter(|o| o.instrument_id == inst.id && o.side == PaperSide::Sell)
                        .map(|o| o.quantity),
                )?;
                let earlier = selling.entry(inst.id.clone()).or_default();
                let left = checked::sub(checked::sub(held, waiting)?, *earlier)?;
                if qty > left {
                    return Err(AppError::blocked(format!(
                        "You can't sell more than you own. You own {} of {}.",
                        left.max(Decimal::ZERO).normalize(),
                        d.symbol
                    )));
                }
                *earlier = checked::add(*earlier, qty)?;
            }
            self.remember_name(&inst);
            shapes.push((side, order_type, tif, qty));
            instruments.push(inst);
        }

        // A fresh snapshot for the estimates (and the N-rules).
        let ids = unique_ids(instruments.iter().map(|i| i.id.as_str()));
        let quotes = self.fresh_quotes(&ids).await;

        // N-rules hook (N3; a no-op in N2).
        // TODO(N3-01/N3-02, L5): N-3 for practice: a BUY batch must fit the practice cash
        // (no margin) at preview, the same check `guided::rules::check` makes for real
        // money. Until then only the ledger refuses a buy the cash doesn't cover, at the
        // fill.
        // TODO(N3-01/N3-02, L3): `RuleContext` needs a fresh market-hours read (market
        // closed, early close, holidays) so N-1 works in practice, and so DAY expiry can
        // follow early closes and holidays instead of a fixed 16:00 ET on weekdays.
        let guided = (self.rules)(&RuleContext {
            now,
            account: &account,
            positions: &positions,
            open_orders: &open_orders,
            drafts,
            instruments: &instruments,
            quotes: &quotes,
        })?;

        let equity = self.account_view(&account, &positions)?.equity;
        let mut orders = Vec::with_capacity(drafts.len());
        for ((d, inst), (side, order_type, tif, qty)) in drafts.iter().zip(&instruments).zip(shapes)
        {
            let id = ledger::new_order_id();
            let limit = match order_type {
                PaperOrderType::Limit => present(&d.limit_price).and_then(parse_decimal),
                PaperOrderType::Market => None,
            };
            let intent = match side {
                PaperSide::Buy => PositionIntent::Open,
                PaperSide::Sell => PositionIntent::Close,
            };
            let request = d.to_request(&id, qty, intent)?;
            let stripped = d.stripped();
            let quote = quotes.get(&inst.id);
            let price = limit.or_else(|| {
                quote.and_then(|q| match side {
                    PaperSide::Buy => q.ask,
                    PaperSide::Sell => q.bid,
                })
            });
            let outcome = match price {
                None => PaperEntryOutcome::Rejected {
                    error_type: NO_PRICE_TYPE.to_string(),
                    message: NO_LIVE_PRICE_MESSAGE.to_string(),
                },
                Some(px) => {
                    // M1: checked; an overflow fails the preview with `validation`.
                    let (net, change) = match side {
                        PaperSide::Buy => {
                            let cost = ledger::buy_cost(qty, px)?;
                            (cost, -cost)
                        }
                        PaperSide::Sell => {
                            let proceeds = ledger::sell_proceeds(qty, px)?;
                            (proceeds, proceeds)
                        }
                    };
                    PaperEntryOutcome::Ready {
                        net_amount: net,
                        gross_amount: money2(checked::mul(qty, px)?),
                        buying_power_before: account.cash,
                        buying_power_after: checked::add(account.cash, change)?,
                        buying_power_change: change,
                        equity_after: equity,
                    }
                }
            };
            orders.push(PaperStoredOrder {
                id,
                draft_id: d.draft_id.clone(),
                order: NewPaperOrder {
                    draft_json: serde_json::to_string(&stripped)?,
                    instrument_id: inst.id.clone(),
                    symbol: d.symbol.clone(),
                    side,
                    quantity: qty,
                    order_type,
                    limit_price: limit,
                    time_in_force: tif,
                    guided_plan_id: guided_plan_id.clone(),
                },
                summary: order_line(&request, d.source, LineStyle::Summary),
                dialog_line: order_line(&request, d.source, LineStyle::Dialog),
                outcome,
            });
        }

        self.store(
            PaperBatch {
                token: format!("pt-{}", uuid::Uuid::now_v7()),
                created_at: now,
                expires_at: now + TOKEN_TTL,
                orders,
                guided,
            },
            epoch,
            unchanged,
        )
    }

    // ---- submit ----------------------------------------------------------------------

    /// Places and fills a consumed batch (after the dialogs). A fresh snapshot first; see
    /// the module docs for the fill rules. Emits `paper-update`.
    pub async fn execute(&self, batch: &PaperBatch) -> Result<PaperSubmitResult, AppError> {
        let _work = self.work.lock().await;
        let now = self.now();
        let ready = batch.ready_orders();
        let ids = unique_ids(ready.iter().map(|o| o.order.instrument_id.as_str()));
        let quotes = self.fresh_quotes(&ids).await;

        let mut result = PaperSubmitResult::default();
        let mut filled_any = false;
        let outcome = self
            .execute_orders(&ready, &quotes, now, &mut result, &mut filled_any)
            .await;
        // L4: even after a mid-batch error, what already happened is watched, emitted and
        // told to plan health before the error is returned.
        self.refresh_watch().await;
        self.emit_update().await;
        if filled_any {
            self.holdings_changed();
        }
        outcome.map(|()| result)
    }

    /// The loop of [`Self::execute`]: places and fills `ready` in order, recording each
    /// outcome in `result` as it happens (so a later error doesn't lose earlier ones).
    async fn execute_orders(
        &self,
        ready: &[&PaperStoredOrder],
        quotes: &HashMap<String, PaperQuote>,
        now: DateTime<Utc>,
        result: &mut PaperSubmitResult,
        filled_any: &mut bool,
    ) -> Result<(), AppError> {
        for stored in ready {
            let (id, new) = (stored.id.clone(), stored.order.clone());
            let placed = self
                .blocking(move |db| ledger::place_order_with_id(db, &id, &new, now))
                .await;
            let order = match placed {
                Ok(o) => o,
                Err(e) if matches!(e.kind, ErrorKind::Blocked | ErrorKind::Validation) => {
                    // E.g. the shares were sold by another order since the preview.
                    let (id, new, reason) = (stored.id.clone(), stored.order.clone(), e.message);
                    let rejected = self
                        .blocking(move |db| {
                            ledger::insert_rejected_order(db, &id, &new, &reason, now)
                        })
                        .await?;
                    result.rejected.push(Self::order_view(&rejected, None)?);
                    continue;
                }
                Err(e) => return Err(e),
            };
            let price = quotes
                .get(&order.instrument_id)
                .and_then(|q| fill_price(order.side, order.order_type, order.limit_price, q));
            let has_quote = quotes.contains_key(&order.instrument_id);
            match price {
                Some(px) => {
                    let id = order.id.clone();
                    match self
                        .blocking(move |db| ledger::fill_order(db, &id, px, now))
                        .await?
                    {
                        FillOutcome::Filled(f) => {
                            *filled_any = true;
                            result
                                .filled
                                .push(Self::order_view(&f.order, Some(&f.fill))?);
                        }
                        FillOutcome::Rejected(o) => {
                            result.rejected.push(Self::order_view(&o, None)?);
                        }
                    }
                }
                // A resting limit (its quote is there but not marketable yet).
                None if has_quote && order.order_type == PaperOrderType::Limit => {
                    result.open.push(Self::order_view(&order, None)?);
                }
                None => {
                    let id = order.id.clone();
                    let closed = self
                        .blocking(move |db| {
                            ledger::close_order(
                                db,
                                &id,
                                PaperOrderStatus::Rejected,
                                Some(NO_LIVE_PRICE_MESSAGE),
                                now,
                            )
                        })
                        .await?;
                    result.rejected.push(Self::order_view(&closed, None)?);
                }
            }
        }
        Ok(())
    }

    /// `paper_cancel_order`: only `open` orders (`blocked` otherwise). Emits `paper-update`.
    pub async fn cancel_order(&self, order_id: &str) -> Result<(), AppError> {
        let _work = self.work.lock().await;
        let now = self.now();
        let id = order_id.to_string();
        self.blocking(move |db| {
            ledger::close_order(db, &id, PaperOrderStatus::Cancelled, None, now)
        })
        .await?;
        self.refresh_watch().await;
        self.emit_update().await;
        Ok(())
    }

    // ---- quote polls and expiry --------------------------------------------------------

    /// Called with every `market-data` poll. Cheap when no snapshot is for a practice
    /// instrument; otherwise the work runs on a task.
    pub fn on_market_data(self: &Arc<Self>, snapshots: &[MarketDataSnapshot]) {
        let watched: BTreeSet<String> = lock(&self.watched).iter().cloned().collect();
        let mine: Vec<MarketDataSnapshot> = snapshots
            .iter()
            .filter(|s| watched.contains(&s.instrument_id))
            .cloned()
            .collect();
        if mine.is_empty() {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let engine = self.clone();
        handle.spawn(async move {
            if let Err(e) = engine.process_quotes(&mine).await {
                tracing::warn!(error = %e.message, "practice fills from a quote poll failed");
            }
        });
    }

    /// One quote poll: expires DAY orders past 16:00 ET, then fills each open order whose
    /// quote crosses (oldest first, so earlier orders get the cash first). Returns true
    /// when anything changed (then `paper-update` was emitted).
    pub async fn process_quotes(&self, snapshots: &[MarketDataSnapshot]) -> Result<bool, AppError> {
        self.remember(snapshots, true);
        self.sweep(Some(snapshots)).await
    }

    /// Expires DAY orders past 16:00 ET (the once-a-minute sweep and before listing).
    pub async fn expire_due(&self) -> Result<bool, AppError> {
        self.sweep(None).await
    }

    async fn sweep(&self, snapshots: Option<&[MarketDataSnapshot]>) -> Result<bool, AppError> {
        let _work = self.work.lock().await;
        let now = self.now();
        let mut open = self
            .blocking(|db| ledger::list_orders(db, true, OPEN_ORDERS_SCAN))
            .await?;
        open.reverse();
        let mut changed = false;
        let mut filled_any = false;
        let outcome = self
            .sweep_orders(open, snapshots, now, &mut changed, &mut filled_any)
            .await;
        // L4: even after a mid-sweep error, what already happened is watched, emitted and
        // told to plan health before the error is returned.
        if changed {
            self.refresh_watch().await;
            self.emit_update().await;
        }
        if filled_any {
            self.holdings_changed();
        }
        outcome.map(|()| changed)
    }

    /// The loop of [`Self::sweep`] (oldest first).
    ///
    /// L2: a resting order fills only from a snapshot whose quote on the order's side
    /// (`ask_timestamp` for a buy, `bid_timestamp` for a sell) is **at or after** the
    /// order's `created_at`: a quote older than the order (e.g. a poll that started before
    /// the order was placed) never fills it. A snapshot without that timestamp isn't
    /// usable for a resting fill and is skipped (the order keeps resting; the immediate
    /// fill at submit uses its own fresh snapshot).
    async fn sweep_orders(
        &self,
        open: Vec<PaperOrder>,
        snapshots: Option<&[MarketDataSnapshot]>,
        now: DateTime<Utc>,
        changed: &mut bool,
        filled_any: &mut bool,
    ) -> Result<(), AppError> {
        for order in open {
            if is_expired(&order, now) {
                let id = order.id.clone();
                self.blocking(move |db| {
                    ledger::close_order(db, &id, PaperOrderStatus::Expired, None, now)
                })
                .await?;
                *changed = true;
                continue;
            }
            let Some(snapshot) = snapshots
                .and_then(|list| list.iter().find(|s| s.instrument_id == order.instrument_id))
            else {
                continue;
            };
            if !quote_is_after(snapshot, order.side, order.created_at) {
                continue;
            }
            let quote = PaperQuote::from_snapshot(snapshot);
            let Some(px) = fill_price(order.side, order.order_type, order.limit_price, &quote)
            else {
                continue;
            };
            let id = order.id.clone();
            let outcome = self
                .blocking(move |db| ledger::fill_order(db, &id, px, now))
                .await?;
            *changed = true;
            if matches!(outcome, FillOutcome::Filled(_)) {
                *filled_any = true;
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------------------
// Plan health in practice
// ---------------------------------------------------------------------------------------

/// The practice account as plan health reads it: equity and positions in the API's
/// `Position` shape (stocks and funds only, long only), valued from a **fresh** snapshot.
#[derive(Debug, Clone, PartialEq)]
pub struct PracticePortfolio {
    pub equity: Decimal,
    pub positions: Vec<Position>,
}

/// `None` when there's no practice account or a held instrument has no price right now
/// (plan health then says `unknown`). Read errors propagate.
pub async fn practice_portfolio(
    db: &Arc<Db>,
    api: &dyn ReadOnlyApi,
) -> Result<Option<PracticePortfolio>, AppError> {
    let db2 = db.clone();
    let (account, held) = tokio::task::spawn_blocking(move || {
        Ok::<_, AppError>((ledger::get_account(&db2)?, ledger::list_positions(&db2)?))
    })
    .await
    .map_err(AppError::from)??;
    let Some(account) = account else {
        return Ok(None);
    };
    let ids = unique_ids(held.iter().map(|p| p.instrument_id.as_str()));
    let snapshots = fetch_snapshots(api, &ids).await?;
    let mut positions = Vec::with_capacity(held.len());
    let mut value = Decimal::ZERO;
    for p in &held {
        let Some(snapshot) = snapshots
            .iter()
            .find(|s| s.instrument_id == p.instrument_id)
        else {
            return Ok(None);
        };
        let Some(price) = mark_price(snapshot) else {
            return Ok(None);
        };
        let market_value = money2(checked::mul(p.quantity, price)?);
        let cost_basis = money2(checked::mul(p.quantity, p.avg_price)?);
        value = checked::add(value, market_value)?;
        positions.push(Position {
            account_id: 0,
            instrument_id: p.instrument_id.clone(),
            instrument_type: SecurityType::CommonStock,
            symbol: p.symbol.clone(),
            position_type: PositionType::Long,
            quantity: p.quantity,
            available_quantity: p.quantity,
            market_value,
            avg_price: Some(p.avg_price),
            closing_price: snapshot.session.previous_close,
            closing_price_date: None,
            cost_basis: Some(cost_basis),
            daily_realized_pnl: None,
            daily_unrealized_pnl: None,
            daily_unrealized_pnl_pct: None,
            instrument_price: Some(price),
            unrealized_pnl: Some(checked::sub(market_value, cost_basis)?),
            unrealized_pnl_pct: None,
            underlying_instrument_id: None,
            underlying_instrument_type: None,
        });
    }
    Ok(Some(PracticePortfolio {
        equity: checked::add(account.cash, value)?,
        positions,
    }))
}

#[cfg(test)]
mod tests;
