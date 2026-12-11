//! Guided mode N-rules N-1…N-7 (SAFETY.md §9.2), as one pure function:
//! [`check`]`(ctx, drafts)`.
//!
//! The same function serves real money (`preview_batch`, after the V-rules and the short
//! analysis, before `POST /orders/preview`) and practice (`paper_preview`), so the rules
//! can't drift. It reads nothing itself: the caller (N3-02) gathers **fresh** inputs into a
//! [`RuleContext`] (positions, open orders, balances or paper cash, quotes, a fresh
//! market-hours read, executions for N-7, the accepted plan's limits and the broad-fund
//! list) and passes the Rust clock's `now`. All maths is `Decimal` through
//! [`crate::checked`]: an overflow is `validation` "That amount is too large.", never a
//! panic.
//!
//! Result: `Ok(`[`GuidedCheck`]`)` (cool-off, acknowledgment, warnings for the stored
//! batch) or `Err(`[`GuidedRefusal`]`)`: a rule block (reason code + exact message; the
//! whole preview fails with `blocked`, no token is stored) or an error.
//!
//! Wired in by N3-02: `safety::guided` gathers the fresh real-money inputs for
//! `preview_batch` (Guided mode) and `paper::engine` the practice ones for `paper_preview`;
//! `safety::replace` / `safety::instruction` refuse with [`MSG_REPLACE`] /
//! [`MSG_OPTION_INSTRUCTION`]; `submit_batch` / `paper_submit` raise the acknowledgment
//! dialog ([`ACK_TITLE`]) and refuse before the cool-off ([`cool_off_refusal`]).

use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, Utc, Weekday};
use rust_decimal::{Decimal, RoundingStrategy};
use rust_decimal_macros::dec;
use serde::Serialize;

use crate::checked;
use crate::clearstreet::models::{
    AccountSubtype, Execution, Instrument, MarginType, MarketDataSnapshot, MarketHoursDetail,
    MarketSessionType, Order, OrderType, Position, PositionType, SecurityType, Side, TimeInForce,
};
use crate::commands::accounts::new_york_date;
use crate::error::AppError;
use crate::guided::plan::{
    COOL_OFF_MAX, GuidedLimits, HARD_CEILING_MAX, POSITION_LIMIT_MAX, POSITION_LIMIT_MIN, PlanInput,
};
use crate::learn::BroadFundEntry;
use crate::mode::Money;
use crate::orders::draft::{OrderDraft, StrategyKind, parse_decimal};
use crate::orders::summary::fmt_money;
use crate::orders::validate::{is_otc_venue, looks_like_osi};
use crate::paper::engine::new_york_to_utc;

// ---------------------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------------------

/// OQ-8 (FINRA Rule 4210 values, which FINRA has proposed to change; re-verify before
/// release): N-7 only counts day trades below this equity …
pub const PDT_EQUITY_THRESHOLD: Decimal = dec!(25000);
/// … over this many trading days, including today.
pub const PDT_WINDOW_TRADING_DAYS: usize = 5;
/// The `count` (day trades already made in the window) at which a new day trade is
/// blocked (it would be the 4th); one less only warns (`day_trade_third`).
pub const PDT_BLOCK_AT_COUNT: usize = 3;
/// N-7 when the market calendar couldn't be read: the window reaches this many extra
/// weekdays further back (the stricter answer; more days can only count more day trades).
/// Two holidays fall in one 5-trading-day window at most (Christmas and New Year's Day);
/// one more covers an unscheduled closure.
pub const PDT_CALENDAR_FALLBACK_EXTRA_WEEKDAYS: usize = 3;

/// N-6 cool-off length (fixed, SAFETY.md §9.1).
pub const COOL_OFF_SECONDS: i64 = 30;
/// N-3 / N-6: a MARKET BUY (or an open MARKET BUY order) is estimated at this × the price.
pub const MARKET_BUY_BUFFER: Decimal = dec!(1.01);
/// §9.1: core funds may reach `corePct` + this many points before the extra
/// acknowledgment (`guided_core_over_target`; never a block).
pub const CORE_OVER_TARGET_POINTS: Decimal = dec!(10);

// Exact messages (SAFETY.md §9.2).
pub const MSG_INSTRUMENT: &str = "Guided mode trades stocks and funds only.";
pub const MSG_OTC: &str = "Guided mode doesn't trade over-the-counter stocks.";
pub const MSG_ORDER_TYPE: &str = "Guided mode uses limit or market orders only.";
pub const MSG_MARKET_CLOSED: &str =
    "Market orders are only placed while the market is open. Use a limit order.";
pub const MSG_TIF: &str = "Guided mode uses Day or Good-till-cancel orders only.";
pub const MSG_STRATEGY: &str = "Guided mode uses smart routing (SOR) only.";
pub const MSG_EXTENDED_HOURS: &str = "Guided mode doesn't trade outside regular hours.";
pub const MSG_REPLACE: &str =
    "Changing an order isn't available in Guided mode. Cancel it and place a new one.";
pub const MSG_CASH_UNKNOWN: &str =
    "Couldn't read your settled cash, so nothing was previewed. Try again.";
pub const MSG_OPTION: &str = "Options are view-only in Guided mode.";
pub const MSG_OPTION_INSTRUCTION: &str =
    "Option instructions are off in Guided mode. Switch to Pro mode to use them.";
pub const MSG_PORTFOLIO_UNKNOWN: &str =
    "Couldn't read your portfolio value, so nothing was previewed. Try again.";
pub const MSG_DAY_TRADE_LIMIT: &str = "This would be your 4th day trade in 5 trading days. \
     Guided mode stops here to avoid pattern-day-trader limits.";
pub const MSG_DAY_TRADES_UNKNOWN: &str =
    "Couldn't check your recent trades, so nothing was previewed. Try again.";

// UI_SPEC §10.11 "Go above your plan's limit?" (N-5), raised before the submit dialog.
pub const ACK_TITLE: &str = "Go above your plan's limit?";
pub const ACK_FOOTER: &str = "You can change your limits in your plan.";
pub const ACK_SAFE_LABEL: &str = "Keep within plan";
pub const ACK_CONFIRM_LABEL: &str = "Go above limit";

// ---------------------------------------------------------------------------------------
// Result types
// ---------------------------------------------------------------------------------------

/// IPC.md `GuidedBlockReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GuidedBlockReason {
    GuidedInstrument,
    GuidedOtc,
    GuidedOrderType,
    GuidedMarketClosed,
    GuidedTif,
    GuidedStrategy,
    GuidedExtendedHours,
    GuidedReplace,
    GuidedNoShort,
    GuidedMargin,
    GuidedCashUnknown,
    GuidedOption,
    GuidedConcentrationCeiling,
    GuidedPortfolioUnknown,
    GuidedDayTradeLimit,
    GuidedDayTradesUnknown,
}

impl GuidedBlockReason {
    /// The wire code, e.g. `"guided_margin"`.
    pub fn code(self) -> &'static str {
        match self {
            Self::GuidedInstrument => "guided_instrument",
            Self::GuidedOtc => "guided_otc",
            Self::GuidedOrderType => "guided_order_type",
            Self::GuidedMarketClosed => "guided_market_closed",
            Self::GuidedTif => "guided_tif",
            Self::GuidedStrategy => "guided_strategy",
            Self::GuidedExtendedHours => "guided_extended_hours",
            Self::GuidedReplace => "guided_replace",
            Self::GuidedNoShort => "guided_no_short",
            Self::GuidedMargin => "guided_margin",
            Self::GuidedCashUnknown => "guided_cash_unknown",
            Self::GuidedOption => "guided_option",
            Self::GuidedConcentrationCeiling => "guided_concentration_ceiling",
            Self::GuidedPortfolioUnknown => "guided_portfolio_unknown",
            Self::GuidedDayTradeLimit => "guided_day_trade_limit",
            Self::GuidedDayTradesUnknown => "guided_day_trades_unknown",
        }
    }
}

/// One rule block: the reason code, the exact message and the draft it is about (empty
/// for [`refuse_replace`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidedBlock {
    pub code: GuidedBlockReason,
    pub message: String,
    #[serde(skip)]
    pub draft_id: String,
}

impl GuidedBlock {
    fn new(code: GuidedBlockReason, message: impl Into<String>, draft_id: &str) -> Self {
        Self {
            code,
            message: message.into(),
            draft_id: draft_id.to_string(),
        }
    }

    /// The `blocked` error the preview fails with.
    pub fn to_error(&self) -> AppError {
        AppError::blocked(self.message.clone())
    }
}

/// Why [`check`] refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuidedRefusal {
    /// An N-rule blocked a draft (the whole batch fails).
    Blocked(GuidedBlock),
    /// Not a rule: an amount overflowed (`validation`), a price was missing (`blocked`
    /// "No live price for {SYM} right now."), or a caller bug (`internal`).
    Error(AppError),
}

impl GuidedRefusal {
    /// The error the preview returns.
    pub fn into_error(self) -> AppError {
        match self {
            Self::Blocked(b) => b.to_error(),
            Self::Error(e) => e,
        }
    }

    /// The rule block, if this is one.
    pub fn block(&self) -> Option<&GuidedBlock> {
        match self {
            Self::Blocked(b) => Some(b),
            Self::Error(_) => None,
        }
    }
}

impl From<AppError> for GuidedRefusal {
    fn from(e: AppError) -> Self {
        Self::Error(e)
    }
}

impl From<GuidedBlock> for GuidedRefusal {
    fn from(b: GuidedBlock) -> Self {
        Self::Blocked(b)
    }
}

/// N-6: the stored batch can't be submitted before `until` (`previewed_at` + 30 s, Rust
/// clock).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoolOffNeed {
    pub until: DateTime<Utc>,
    /// The largest order's size as a percent of the portfolio.
    pub pct: Decimal,
    /// [`Self::pct`] for the message (one decimal, e.g. `"24.5"`).
    pub pct_text: String,
}

/// IPC.md `GuidedPreviewInfo.acknowledge.kind`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AcknowledgeKind {
    Company,
    Core,
}

/// N-5: the extra "Go above your plan's limit?" acknowledgment (IPC.md
/// `GuidedPreviewInfo.acknowledge`; `message` is the dialog's first paragraph, UI_SPEC
/// §10.11).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Acknowledgment {
    /// The company's symbol, or the core fund being bought (kind `core`).
    pub symbol: String,
    pub weight_after_pct: String,
    /// The limit crossed: `positionLimitPct` (company) or `corePct + 10` (core).
    pub limit_pct: String,
    pub kind: AcknowledgeKind,
    #[serde(skip)]
    pub message: String,
    /// For choosing the largest when several drafts need one.
    #[serde(skip)]
    pub weight_after: Decimal,
}

impl Acknowledgment {
    /// The "Go above your plan's limit?" dialog message (UI_SPEC §10.11): the rule's
    /// sentence, a blank line, [`ACK_FOOTER`].
    pub fn dialog_message(&self) -> String {
        format!("{}\n\n{ACK_FOOTER}", self.message)
    }
}

/// IPC.md `GuidedPreviewInfo.warnings[]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GuidedWarning {
    /// N-7: this would be the 3rd day trade in 5 trading days.
    DayTradeThird,
}

/// What the N-rules decided for an allowed batch.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GuidedCheck {
    pub cool_off: Option<CoolOffNeed>,
    /// When several drafts cross a limit, the one with the largest weight after.
    pub acknowledge: Option<Acknowledgment>,
    pub warnings: Vec<GuidedWarning>,
}

// ---------------------------------------------------------------------------------------
// Inputs
// ---------------------------------------------------------------------------------------

/// The plan limits as numbers (SAFETY.md §9.1). No accepted plan → D-N5 defaults and no
/// core target (so no `guided_core_over_target` check).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RuleLimits {
    pub position_limit_pct: Decimal,
    pub hard_ceiling_pct: Decimal,
    pub cool_off_over_pct: Decimal,
    /// The plan's `targetMix.corePct`.
    pub core_pct: Option<Decimal>,
}

impl Default for RuleLimits {
    fn default() -> Self {
        // `GuidedLimits::default()` is the one place the D-N5 numbers are written.
        Self::parse(&GuidedLimits::default(), None).unwrap_or(Self {
            position_limit_pct: dec!(10),
            hard_ceiling_pct: dec!(35),
            cool_off_over_pct: dec!(20),
            core_pct: None,
        })
    }
}

impl RuleLimits {
    fn parse(l: &GuidedLimits, core_pct: Option<&str>) -> Result<Self, AppError> {
        let num = |s: &str| {
            parse_decimal(s).ok_or_else(|| AppError::internal("The saved plan has a bad limit."))
        };
        Ok(Self {
            position_limit_pct: num(&l.position_limit_pct)?,
            hard_ceiling_pct: num(&l.hard_ceiling_pct)?,
            cool_off_over_pct: num(&l.cool_off_over_pct)?,
            core_pct: core_pct.map(num).transpose()?,
        })
    }

    /// From the accepted plan (validated on save), or the defaults without one. Defence
    /// in depth against a corrupted or hand-edited database row: the limits are clamped
    /// to SAFETY.md §9.1's bounds (`positionLimitPct` 2–20, `hardCeilingPct` ≤ 35,
    /// `coolOffOverPct` ≤ 20; lower ceilings and cool-off thresholds are stricter and are
    /// kept), and a clamp is logged.
    pub fn from_plan(plan: Option<&PlanInput>) -> Result<Self, AppError> {
        match plan {
            Some(p) => Ok(Self::parse(&p.limits, Some(&p.target_mix.core_pct))?.clamped()),
            None => Ok(Self::default()),
        }
    }

    fn clamped(self) -> Self {
        let out = Self {
            position_limit_pct: self
                .position_limit_pct
                .clamp(POSITION_LIMIT_MIN, POSITION_LIMIT_MAX),
            hard_ceiling_pct: self.hard_ceiling_pct.min(HARD_CEILING_MAX),
            cool_off_over_pct: self.cool_off_over_pct.min(COOL_OFF_MAX),
            core_pct: self.core_pct,
        };
        if out != self {
            tracing::warn!(
                position_limit_pct = %self.position_limit_pct,
                hard_ceiling_pct = %self.hard_ceiling_pct,
                cool_off_over_pct = %self.cool_off_over_pct,
                "the accepted plan's limits are out of bounds; clamped to the allowed range"
            );
        }
        out
    }
}

/// What the account holds in one instrument (real positions or paper positions).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldingFacts {
    pub instrument_id: String,
    pub symbol: String,
    /// Sum of long quantities.
    pub long_qty: Decimal,
    /// Absolute sum of short quantities.
    pub short_qty: Decimal,
    /// Current market value (N-5 weight; core sum).
    pub market_value: Decimal,
}

impl HoldingFacts {
    /// Real positions, merged per instrument.
    pub fn from_positions(positions: &[Position]) -> Result<Vec<Self>, AppError> {
        let mut out: Vec<Self> = Vec::new();
        for p in positions {
            let idx = match out.iter().position(|h| h.instrument_id == p.instrument_id) {
                Some(i) => i,
                None => {
                    out.push(Self {
                        instrument_id: p.instrument_id.clone(),
                        symbol: p.symbol.clone(),
                        long_qty: Decimal::ZERO,
                        short_qty: Decimal::ZERO,
                        market_value: Decimal::ZERO,
                    });
                    out.len() - 1
                }
            };
            let h = &mut out[idx];
            match p.position_type {
                PositionType::Long => h.long_qty = checked::add(h.long_qty, p.quantity.abs())?,
                PositionType::Short => h.short_qty = checked::add(h.short_qty, p.quantity.abs())?,
                PositionType::Other => {}
            }
            h.market_value = checked::add(h.market_value, p.market_value)?;
        }
        Ok(out)
    }
}

/// One open order (real or paper), as N-2 and N-3 need it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenOrderFacts {
    pub instrument_id: Option<String>,
    pub symbol: String,
    pub side: Side,
    pub order_type: OrderType,
    pub leaves_quantity: Decimal,
    pub limit_price: Option<Decimal>,
}

impl OpenOrderFacts {
    /// Real orders whose status is open (the rest are skipped).
    pub fn from_orders(orders: &[Order]) -> Vec<Self> {
        orders
            .iter()
            .filter(|o| o.status.is_open())
            .map(|o| Self {
                instrument_id: o.instrument_id.clone(),
                symbol: o.symbol.clone().unwrap_or_default(),
                side: o.side,
                order_type: o.order_type,
                leaves_quantity: o.leaves_quantity.max(Decimal::ZERO),
                limit_price: o.limit_price,
            })
            .collect()
    }

    fn is_for(&self, inst: &Instrument) -> bool {
        match &self.instrument_id {
            Some(id) => *id == inst.id,
            None => self.symbol == inst.symbol,
        }
    }
}

/// A fresh quote for one instrument.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct RuleQuote {
    pub bid: Option<Decimal>,
    pub ask: Option<Decimal>,
    pub last: Option<Decimal>,
}

impl RuleQuote {
    /// Bid and ask from the snapshot's last quote, last from its last trade (each only
    /// when positive).
    pub fn from_snapshot(s: &MarketDataSnapshot) -> Self {
        let positive = |p: Option<Decimal>| p.filter(|p| *p > Decimal::ZERO);
        let q = s.last_quote.as_ref();
        Self {
            bid: positive(q.and_then(|q| q.bid)),
            ask: positive(q.and_then(|q| q.ask)),
            last: positive(s.last_trade.as_ref().map(|t| t.price)),
        }
    }
}

/// The account facts N-7 needs (real money only).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AccountFacts {
    /// From balances; `None` when unknown.
    pub margin_type: Option<MarginType>,
    /// From the selected `Account`; `None` when unknown.
    pub subtype: Option<AccountSubtype>,
}

impl AccountFacts {
    /// N-7: `margin_type ∉ {NONE, OTHER}` or `subtype == MARGIN`. Unknown counts as
    /// margin (the stricter answer).
    pub fn is_margin(&self) -> bool {
        let by_type = !matches!(self.margin_type, Some(MarginType::None | MarginType::Other));
        by_type || self.subtype == Some(AccountSubtype::Margin)
    }
}

/// Everything [`check`] reads. The caller fills it from **fresh** reads at preview time.
#[derive(Debug, Clone, Copy)]
pub struct RuleContext<'a> {
    /// The Rust clock (`previewed_at`; N-6's cool-off starts here).
    pub now: DateTime<Utc>,
    /// Real or practice (N-7 never counts in practice).
    pub money: Money,
    /// A fresh `GET /v1/calendars/market-hours` (not the poller cache); `None` when it
    /// couldn't be read (MARKET orders are then blocked, N-1).
    pub market: Option<&'a MarketHoursDetail>,
    /// `AccountBalances.equity` (real) or paper equity; `None` when unknown.
    pub portfolio_value: Option<Decimal>,
    /// `AccountBalances.settled_cash` (real) or paper cash (practice). Never
    /// `buying_power`. `None` when unknown.
    pub settled_cash: Option<Decimal>,
    pub account: AccountFacts,
    pub limits: RuleLimits,
    /// The broad-fund list (core funds: exact symbol **and** resolved instrument id).
    pub core_funds: &'a [BroadFundEntry],
    pub holdings: &'a [HoldingFacts],
    pub open_orders: &'a [OpenOrderFacts],
    /// Fresh quotes by instrument id: every draft's instrument (MARKET estimates) **and**
    /// every instrument with an open MARKET (or unpriced) BUY order (N-3 prices it at
    /// last × 1.01; no quote → `guided_cash_unknown`).
    pub quotes: &'a HashMap<String, RuleQuote>,
    /// N-7 (real only): executions since [`day_trade_window_start`], all pages; `None`
    /// when they couldn't be read.
    pub executions: Option<&'a [Execution]>,
    /// Weekdays the market is closed (holidays) as far as the calendar told us.
    pub holidays: &'a [NaiveDate],
    /// The calendar couldn't be read (`holidays` is then empty): N-7's window counts
    /// weekdays and reaches [`PDT_CALENDAR_FALLBACK_EXTRA_WEEKDAYS`] further back.
    pub holidays_unknown: bool,
}

/// One draft and its resolved instrument (the V-rules passed).
#[derive(Debug, Clone, Copy)]
pub struct RuleDraft<'a> {
    pub draft: &'a OrderDraft,
    pub instrument: &'a Instrument,
}

// ---------------------------------------------------------------------------------------
// Helpers for callers
// ---------------------------------------------------------------------------------------

/// N-1: `preview_replace` in Guided mode.
pub fn refuse_replace() -> GuidedBlock {
    GuidedBlock::new(GuidedBlockReason::GuidedReplace, MSG_REPLACE, "")
}

/// N-2: `guided_no_short` "Guided mode can't sell more than you own. You own {H} of
/// {SYM}." (`left` = what is left to sell). Also the real gate's second check on the
/// short analysis (`safety/preview.rs`).
pub fn no_short_block(symbol: &str, left: Decimal, draft_id: &str) -> GuidedBlock {
    GuidedBlock::new(
        GuidedBlockReason::GuidedNoShort,
        format!(
            "Guided mode can't sell more than you own. You own {} of {symbol}.",
            left.max(Decimal::ZERO).normalize()
        ),
        draft_id,
    )
}

/// N-4: `submit_option_instruction` in Guided mode.
pub fn refuse_option_instruction() -> AppError {
    AppError::blocked(MSG_OPTION_INSTRUCTION)
}

/// N-6 message: "Take a moment: this order is {p}% of your portfolio. You can submit in
/// {n} s." (`n` rounded up).
pub fn cool_off_message(pct_text: &str, until: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let ms = (until - now).num_milliseconds().max(0);
    let secs = (ms + 999) / 1000;
    format!(
        "Take a moment: this order is {pct_text}% of your portfolio. You can submit in {secs} s."
    )
}

/// N-6 at submit: `Some(blocked)` before `until` (the token is kept by the caller),
/// `None` from `until` on.
pub fn cool_off_refusal(c: &CoolOffNeed, now: DateTime<Utc>) -> Option<AppError> {
    (now < c.until).then(|| AppError::blocked(cool_off_message(&c.pct_text, c.until, now)))
}

fn is_trading_day(d: NaiveDate, holidays: &[NaiveDate]) -> bool {
    !matches!(d.weekday(), Weekday::Sat | Weekday::Sun) && !holidays.contains(&d)
}

/// The last [`PDT_WINDOW_TRADING_DAYS`] trading days up to and including `today` (if it
/// is one), newest first. Weekends and `holidays` are skipped.
pub fn trading_days_back(today: NaiveDate, holidays: &[NaiveDate]) -> Vec<NaiveDate> {
    days_back(today, holidays, PDT_WINDOW_TRADING_DAYS)
}

/// N-7's window: [`trading_days_back`], or when the calendar couldn't be read
/// (`holidays_unknown`), the last 5 + [`PDT_CALENDAR_FALLBACK_EXTRA_WEEKDAYS`] weekdays.
pub fn pdt_window(
    today: NaiveDate,
    holidays: &[NaiveDate],
    holidays_unknown: bool,
) -> Vec<NaiveDate> {
    if holidays_unknown {
        days_back(
            today,
            &[],
            PDT_WINDOW_TRADING_DAYS + PDT_CALENDAR_FALLBACK_EXTRA_WEEKDAYS,
        )
    } else {
        trading_days_back(today, holidays)
    }
}

fn days_back(today: NaiveDate, holidays: &[NaiveDate], n: usize) -> Vec<NaiveDate> {
    let mut out = Vec::with_capacity(n);
    let mut d = today;
    // A year back is far more than enough; the bound keeps a bad holiday list finite.
    for _ in 0..366 {
        if out.len() == n {
            break;
        }
        if is_trading_day(d, holidays) {
            out.push(d);
        }
        match d.pred_opt() {
            Some(p) => d = p,
            None => break,
        }
    }
    out
}

/// N-7: the executions `from` (start of the oldest day of [`pdt_window`], New York
/// midnight).
pub fn day_trade_window_start(
    now: DateTime<Utc>,
    holidays: &[NaiveDate],
    holidays_unknown: bool,
) -> DateTime<Utc> {
    let today = new_york_date(now);
    let first = pdt_window(today, holidays, holidays_unknown)
        .last()
        .copied()
        .unwrap_or(today);
    new_york_to_utc(first, NaiveTime::MIN)
}

/// Day trades in the window: per instrument and New York day, executions in time order
/// are grouped into runs of the same side; a day's count is `min(buy runs, sell runs)`
/// (buy-sell = 1, buy-buy-sell = 1, buy-sell-buy-sell = 2, as FINRA counts them).
pub fn count_day_trades(executions: &[Execution], window: &[NaiveDate]) -> usize {
    let mut by_day: BTreeMap<(String, NaiveDate), Vec<&Execution>> = BTreeMap::new();
    for e in executions {
        let day = new_york_date(e.transaction_time);
        if !window.contains(&day) || e.side == Side::Other {
            continue;
        }
        by_day.entry((exec_key(e), day)).or_default().push(e);
    }
    by_day
        .into_values()
        .map(|mut list| {
            list.sort_by_key(|e| e.transaction_time);
            let (mut buys, mut sells) = (0usize, 0usize);
            let mut last: Option<Side> = None;
            for e in list {
                if last != Some(e.side) {
                    match e.side {
                        Side::Buy => buys += 1,
                        Side::Sell => sells += 1,
                        Side::Other => {}
                    }
                    last = Some(e.side);
                }
            }
            buys.min(sells)
        })
        .sum()
}

fn exec_key(e: &Execution) -> String {
    e.instrument_id
        .clone()
        .unwrap_or_else(|| format!("sym:{}", e.symbol.as_deref().unwrap_or_default()))
}

fn exec_is_for(e: &Execution, inst: &Instrument) -> bool {
    match &e.instrument_id {
        Some(id) => *id == inst.id,
        None => e.symbol.as_deref() == Some(inst.symbol.as_str()),
    }
}

/// SAFETY.md §9.1: a core fund matches the list by exact symbol **and** resolved id.
pub fn is_core_instrument(inst: &Instrument, core_funds: &[BroadFundEntry]) -> bool {
    core_funds
        .iter()
        .any(|f| f.symbol == inst.symbol && f.instrument_id.as_deref() == Some(inst.id.as_str()))
}

fn is_core_holding(h: &HoldingFacts, core_funds: &[BroadFundEntry]) -> bool {
    core_funds.iter().any(|f| {
        f.symbol == h.symbol && f.instrument_id.as_deref() == Some(h.instrument_id.as_str())
    })
}

/// Percent with one decimal ("14.2", "35", never "-0").
fn pct_text(d: Decimal) -> String {
    let r = d.round_dp_with_strategy(1, RoundingStrategy::MidpointAwayFromZero);
    if r.is_zero() {
        "0".into()
    } else {
        r.normalize().to_string()
    }
}

fn pct_of(amount: Decimal, total: Decimal) -> Result<Decimal, AppError> {
    checked::mul(checked::div(amount, total)?, dec!(100))
}

fn no_price(symbol: &str) -> GuidedRefusal {
    AppError::blocked(format!("No live price for {symbol} right now.")).into()
}

// ---------------------------------------------------------------------------------------
// The rules
// ---------------------------------------------------------------------------------------

/// N-1 (shape) and N-4 for one draft.
fn check_shape(
    ctx: &RuleContext<'_>,
    d: &OrderDraft,
    inst: &Instrument,
) -> Result<(), GuidedBlock> {
    use GuidedBlockReason as R;
    let id = d.draft_id.as_str();
    // N-4 first: an option is also "not a stock", but its own message is clearer.
    if inst.instrument_type == Some(SecurityType::Option)
        || looks_like_osi(&inst.symbol)
        || looks_like_osi(&d.symbol)
    {
        return Err(GuidedBlock::new(R::GuidedOption, MSG_OPTION, id));
    }
    if inst.instrument_type != Some(SecurityType::CommonStock)
        || !inst.is_tradable
        || !matches!(d.side, Side::Buy | Side::Sell)
    {
        return Err(GuidedBlock::new(R::GuidedInstrument, MSG_INSTRUMENT, id));
    }
    if is_otc_venue(&inst.venue) {
        return Err(GuidedBlock::new(R::GuidedOtc, MSG_OTC, id));
    }
    if !matches!(d.order_type, OrderType::Limit | OrderType::Market) {
        return Err(GuidedBlock::new(R::GuidedOrderType, MSG_ORDER_TYPE, id));
    }
    if !matches!(
        d.time_in_force,
        TimeInForce::Day | TimeInForce::GoodTillCancel
    ) {
        return Err(GuidedBlock::new(R::GuidedTif, MSG_TIF, id));
    }
    if d.strategy != StrategyKind::Sor {
        return Err(GuidedBlock::new(R::GuidedStrategy, MSG_STRATEGY, id));
    }
    if d.extended_hours {
        return Err(GuidedBlock::new(
            R::GuidedExtendedHours,
            MSG_EXTENDED_HOURS,
            id,
        ));
    }
    if d.order_type == OrderType::Market && !regular_session(ctx) {
        return Err(GuidedBlock::new(
            R::GuidedMarketClosed,
            MSG_MARKET_CLOSED,
            id,
        ));
    }
    Ok(())
}

/// N-1: the fresh market-hours read says the regular session is on now (and, when it
/// gives today's regular schedule, `now` is inside it: early closes and holidays).
fn regular_session(ctx: &RuleContext<'_>) -> bool {
    let Some(m) = ctx.market else {
        return false;
    };
    let session_on =
        m.status.is_open && m.status.current_session == Some(MarketSessionType::Regular);
    let in_window = m
        .today_sessions
        .regular
        .as_ref()
        .is_none_or(|s| ctx.now >= s.open && ctx.now < s.close);
    session_on && in_window
}

/// Estimated cost (BUY) or proceeds (SELL) of one draft: quantity × limit (LIMIT);
/// MARKET BUY quantity × ask × 1.01, MARKET SELL quantity × bid (last if no bid).
fn estimate(
    ctx: &RuleContext<'_>,
    d: &OrderDraft,
    inst: &Instrument,
    qty: Decimal,
) -> Result<Decimal, GuidedRefusal> {
    match d.order_type {
        OrderType::Limit => {
            let px = d
                .limit_price
                .as_deref()
                .and_then(parse_decimal)
                .ok_or_else(|| AppError::internal("Validated LIMIT draft without a price."))?;
            Ok(checked::mul(qty, px)?)
        }
        _ => {
            let q = ctx.quotes.get(&inst.id).copied().unwrap_or_default();
            match d.side {
                Side::Buy => {
                    let ask = q.ask.ok_or_else(|| no_price(&inst.symbol))?;
                    Ok(checked::mul(checked::mul(qty, ask)?, MARKET_BUY_BUFFER)?)
                }
                _ => {
                    let bid = q.bid.or(q.last).ok_or_else(|| no_price(&inst.symbol))?;
                    Ok(checked::mul(qty, bid)?)
                }
            }
        }
    }
}

/// N-3: settled cash less open BUY orders (limit price; MARKET at last × 1.01). `None`
/// when settled cash is unknown or an open BUY can't be priced.
fn cash_left_before_batch(ctx: &RuleContext<'_>) -> Result<Option<Decimal>, AppError> {
    let Some(cash) = ctx.settled_cash else {
        return Ok(None);
    };
    let mut left = cash;
    for o in ctx.open_orders.iter().filter(|o| o.side == Side::Buy) {
        let last = o
            .instrument_id
            .as_ref()
            .and_then(|id| ctx.quotes.get(id))
            .and_then(|q| q.last);
        let cost = match (o.order_type, o.limit_price) {
            (OrderType::Market, _) => match last {
                Some(px) => checked::mul(checked::mul(o.leaves_quantity, px)?, MARKET_BUY_BUFFER)?,
                None => return Ok(None),
            },
            (_, Some(px)) => checked::mul(o.leaves_quantity, px)?,
            (_, None) => match last {
                Some(px) => checked::mul(checked::mul(o.leaves_quantity, px)?, MARKET_BUY_BUFFER)?,
                None => return Ok(None),
            },
        };
        left = checked::sub(left, cost)?;
    }
    Ok(Some(left))
}

/// Applies N-1…N-7 to `drafts` (batch order; earlier drafts count against later ones).
/// Pro mode never calls this (D-N4).
pub fn check(
    ctx: &RuleContext<'_>,
    drafts: &[RuleDraft<'_>],
) -> Result<GuidedCheck, GuidedRefusal> {
    use GuidedBlockReason as R;
    let mut out = GuidedCheck::default();

    // N-1 / N-4 for every draft first: a shape problem is reported before any amount.
    for rd in drafts {
        check_shape(ctx, rd.draft, rd.instrument)?;
    }

    let pv = ctx.portfolio_value.filter(|v| *v > Decimal::ZERO);
    let cash_left_start = if drafts.iter().any(|rd| rd.draft.side == Side::Buy) {
        cash_left_before_batch(ctx)?
    } else {
        None
    };
    let mut batch_buy_cost = Decimal::ZERO;
    // Per instrument id: earlier SELL quantities and BUY costs in this batch.
    let mut batch_sells: HashMap<&str, Decimal> = HashMap::new();
    let mut batch_buys: HashMap<&str, Decimal> = HashMap::new();
    let mut batch_core_buys = Decimal::ZERO;
    let mut max_cool: Option<Decimal> = None;

    // N-7 inputs (real margin accounts under the PDT equity only).
    let today = new_york_date(ctx.now);
    let pdt_applies = ctx.money == Money::Real
        && ctx.account.is_margin()
        && ctx.portfolio_value.is_none_or(|e| e < PDT_EQUITY_THRESHOLD);
    let mut day_trades = if pdt_applies {
        let window = pdt_window(today, ctx.holidays, ctx.holidays_unknown);
        ctx.executions.map(|ex| count_day_trades(ex, &window))
    } else {
        None
    };
    // Sides already traded today per instrument by earlier drafts in this batch.
    let mut batch_sides: HashMap<&str, Vec<Side>> = HashMap::new();

    let core_now = checked::sum(
        ctx.holdings
            .iter()
            .filter(|h| is_core_holding(h, ctx.core_funds))
            .map(|h| h.market_value),
    )?;

    for rd in drafts {
        let (d, inst) = (rd.draft, rd.instrument);
        let id = d.draft_id.as_str();
        let qty = parse_decimal(&d.quantity)
            .filter(|q| *q > Decimal::ZERO)
            .ok_or_else(|| AppError::internal("Validated draft without a quantity."))?;
        let held = ctx.holdings.iter().find(|h| h.instrument_id == inst.id);
        // Estimated cost or proceeds (N-3, N-5, N-6).
        let mut amount: Option<Decimal> = None;

        match d.side {
            Side::Sell => {
                // N-2: never more than you own (open sells and earlier drafts count).
                let long = held.map_or(Decimal::ZERO, |h| h.long_qty);
                let working = checked::sum(
                    ctx.open_orders
                        .iter()
                        .filter(|o| o.side == Side::Sell && o.is_for(inst))
                        .map(|o| o.leaves_quantity),
                )?;
                let earlier = batch_sells.entry(inst.id.as_str()).or_default();
                let left = checked::sub(checked::sub(long, working)?, *earlier)?.max(Decimal::ZERO);
                if qty > left {
                    return Err(no_short_block(&d.symbol, left, id).into());
                }
                *earlier = checked::add(*earlier, qty)?;
            }
            Side::Buy => {
                let Some(pv) = pv else {
                    return Err(GuidedBlock::new(
                        R::GuidedPortfolioUnknown,
                        MSG_PORTFOLIO_UNKNOWN,
                        id,
                    )
                    .into());
                };
                // N-3: no margin.
                let Some(cash_start) = cash_left_start else {
                    return Err(GuidedBlock::new(R::GuidedCashUnknown, MSG_CASH_UNKNOWN, id).into());
                };
                let cost = estimate(ctx, d, inst, qty)?;
                amount = Some(cost);
                let cash_left = checked::sub(cash_start, batch_buy_cost)?;
                if cost > cash_left {
                    return Err(GuidedBlock::new(
                        R::GuidedMargin,
                        format!(
                            "This costs more than your settled cash ({}). Guided mode never \
                             borrows money.",
                            fmt_money(cash_left.max(Decimal::ZERO))
                        ),
                        id,
                    )
                    .into());
                }
                batch_buy_cost = checked::add(batch_buy_cost, cost)?;

                // N-5: concentration.
                if is_core_instrument(inst, ctx.core_funds) {
                    batch_core_buys = checked::add(batch_core_buys, cost)?;
                    if let Some(core_pct) = ctx.limits.core_pct {
                        let limit = checked::add(core_pct, CORE_OVER_TARGET_POINTS)?;
                        let w = pct_of(checked::add(core_now, batch_core_buys)?, pv)?;
                        if w > limit {
                            offer_ack(
                                &mut out,
                                Acknowledgment {
                                    symbol: d.symbol.clone(),
                                    weight_after_pct: pct_text(w),
                                    limit_pct: pct_text(limit),
                                    kind: AcknowledgeKind::Core,
                                    message: format!(
                                        "Broad funds would be {}% of your portfolio. Your \
                                         plan's target is {}%.",
                                        pct_text(w),
                                        pct_text(core_pct)
                                    ),
                                    weight_after: w,
                                },
                            );
                        }
                    }
                } else {
                    let earlier = batch_buys.entry(inst.id.as_str()).or_default();
                    *earlier = checked::add(*earlier, cost)?;
                    let mv = held.map_or(Decimal::ZERO, |h| h.market_value);
                    let w = pct_of(checked::add(mv, *earlier)?, pv)?;
                    if w > ctx.limits.hard_ceiling_pct {
                        return Err(GuidedBlock::new(
                            R::GuidedConcentrationCeiling,
                            format!(
                                "This would make {} {}% of your portfolio. Guided mode stops \
                                 at {}%.",
                                d.symbol,
                                pct_text(w),
                                pct_text(ctx.limits.hard_ceiling_pct)
                            ),
                            id,
                        )
                        .into());
                    }
                    if w > ctx.limits.position_limit_pct {
                        offer_ack(
                            &mut out,
                            Acknowledgment {
                                symbol: d.symbol.clone(),
                                weight_after_pct: pct_text(w),
                                limit_pct: pct_text(ctx.limits.position_limit_pct),
                                kind: AcknowledgeKind::Company,
                                message: format!(
                                    "This makes {} {}% of your portfolio. Your plan's limit \
                                     is {}%.",
                                    d.symbol,
                                    pct_text(w),
                                    pct_text(ctx.limits.position_limit_pct)
                                ),
                                weight_after: w,
                            },
                        );
                    }
                }
            }
            // `check_shape` refused anything else.
            Side::Other => {}
        }

        // N-6: size cool-off (needs a portfolio value; a SELL without one gets none).
        if let Some(pv) = pv {
            let amount = match amount {
                Some(a) => a,
                None => estimate(ctx, d, inst, qty)?,
            };
            let p = pct_of(amount, pv)?;
            if p > ctx.limits.cool_off_over_pct && max_cool.is_none_or(|m| p > m) {
                max_cool = Some(p);
            }
        }

        // N-7: day trades.
        if pdt_applies {
            let Some(count) = day_trades else {
                return Err(GuidedBlock::new(
                    R::GuidedDayTradesUnknown,
                    MSG_DAY_TRADES_UNKNOWN,
                    id,
                )
                .into());
            };
            let opposite = match d.side {
                Side::Buy => Side::Sell,
                _ => Side::Buy,
            };
            let traded_today = ctx.executions.unwrap_or_default().iter().any(|e| {
                e.side == opposite
                    && exec_is_for(e, inst)
                    && new_york_date(e.transaction_time) == today
            });
            let sides = batch_sides.entry(inst.id.as_str()).or_default();
            let creates = traded_today || sides.contains(&opposite);
            sides.push(d.side);
            if creates {
                if count >= PDT_BLOCK_AT_COUNT {
                    return Err(
                        GuidedBlock::new(R::GuidedDayTradeLimit, MSG_DAY_TRADE_LIMIT, id).into(),
                    );
                }
                if count + 1 == PDT_BLOCK_AT_COUNT
                    && !out.warnings.contains(&GuidedWarning::DayTradeThird)
                {
                    out.warnings.push(GuidedWarning::DayTradeThird);
                }
                day_trades = Some(count + 1);
            }
        }
    }

    out.cool_off = max_cool.map(|p| CoolOffNeed {
        until: ctx.now + Duration::seconds(COOL_OFF_SECONDS),
        pct: p,
        pct_text: pct_text(p),
    });
    Ok(out)
}

/// Keeps the acknowledgment with the largest weight after.
fn offer_ack(out: &mut GuidedCheck, ack: Acknowledgment) {
    if out
        .acknowledge
        .as_ref()
        .is_none_or(|a| ack.weight_after > a.weight_after)
    {
        out.acknowledge = Some(ack);
    }
}

#[cfg(test)]
mod tests;
