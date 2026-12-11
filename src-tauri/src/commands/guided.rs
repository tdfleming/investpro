//! `commands/guided.rs` group (docs/IPC.md). N1-05: `guided_broad_funds`; N3-03:
//! `guided_plan_order`. Read-only: nothing here touches an order endpoint. Every request
//! `guided_plan_order` makes is a `GET`; it never previews and never sends.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Duration, NaiveDate, SecondsFormat, Utc};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::{Deserialize, Serialize};
use tauri::State;

use crate::alerts::snapshot_change_pct;
use crate::checked;
use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{
    AccountSubtype, Execution, Instrument, MarketDataSnapshot, Order, OrderType, Position,
    PositionType, Side, TimeInForce,
};
use crate::clearstreet::pagination::fetch_all;
use crate::clearstreet::read_only::ReadOnlyClient;
use crate::commands::accounts::{fetch_balances, fetch_positions, new_york_date};
use crate::commands::market::fetch_instrument;
use crate::db::Db;
use crate::error::AppError;
use crate::guided::convert::{self, field_error};
use crate::guided::facts::{self, FactLimits, FactsInput, PretradeFact, TradeMark};
use crate::guided::health::is_core;
use crate::guided::plan::{self, GuidedLimits, PlanNumbers};
use crate::history::TradingCalendar;
use crate::learn::{BroadFundEntry, BroadFunds};
use crate::mode::{Mode, Money};
use crate::orders::draft::{DraftSource, OrderDraft, StrategyKind, parse_decimal, present};
use crate::paper::engine::practice_portfolio;
use crate::paper::ledger::{self, PaperOrderType, PaperSide};
use crate::pollers::orders::fetch_open_orders;
use crate::pollers::quotes::fetch_snapshots;
use crate::research::{Research, fetch_research, validate_instrument_uuid};
use crate::safety::live::SelectedAccount;
use crate::state::AppState;

/// `guided_broad_funds()`: the shipped broad-fund list with instrument ids resolved once
/// per run (`learn::BroadFunds`). Unknown symbols come back with `instrumentId: null`.
#[tauri::command]
pub async fn guided_broad_funds(
    state: State<'_, AppState>,
) -> Result<Vec<BroadFundEntry>, AppError> {
    state.broad_funds.list(state.api.as_ref()).await
}

// ---------------------------------------------------------------------------------------
// guided_plan_order (N3-03)
// ---------------------------------------------------------------------------------------

/// `blocked` outside Guided mode.
pub const GUIDED_ONLY_MESSAGE: &str = "Guided trades are only available in Guided mode.";
/// `validation` for a `reasonNote` over [`REASON_NOTE_MAX_CHARS`].
pub const REASON_NOTE_MAX_CHARS: usize = 280;
/// How long a plan stays in memory (IPC.md: 10 minutes).
pub const PLAN_TTL_MINUTES: i64 = 10;
/// Most plans kept at once (the UI re-plans on every amount change); oldest dropped first.
pub const MAX_STORED_PLANS: usize = 200;
/// N-3: a MARKET BUY (and an open MARKET BUY order) is estimated at ask (last price) × 1.01.
pub const MARKET_BUY_FACTOR: Decimal = dec!(1.01);
/// N-7: the day-trade count applies below this equity.
pub const DAY_TRADE_EQUITY: Decimal = dec!(25000);
/// Earnings further out than this many calendar days can't be within 3 trading days (the
/// longest closure since 1933 is 4 weekdays), so the calendar isn't asked.
const EARNINGS_LOOKAHEAD_DAYS: i64 = 10;
/// Practice fills read per page when looking back 30 days.
const FILLS_PAGE: u32 = 200;
/// How far back the calendar is searched for the day-trade window.
const MAX_CALENDAR_STEPS: i64 = 20;

/// IPC.md `TradeReason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TradeReason {
    CorePlan,
    LongTermBelief,
    Rebalancing,
    Recommended,
    GoingUpFast,
    NeedCash,
    ThesisChanged,
    Other,
    /// Anything else from the UI; refused by validation.
    #[serde(other, skip_serializing)]
    Unrecognized,
}

/// IPC.md `GuidedOrderRequest.amount`: exactly one of the three.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidedAmount {
    #[serde(default)]
    pub dollars: Option<String>,
    #[serde(default)]
    pub quantity: Option<String>,
    #[serde(default)]
    pub all: Option<bool>,
}

/// IPC.md `GuidedOrderRequest`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidedOrderRequest {
    pub instrument_id: String,
    pub side: Side,
    pub amount: GuidedAmount,
    #[serde(default)]
    pub order_type: Option<OrderType>,
    #[serde(default)]
    pub limit_price: Option<String>,
    #[serde(default)]
    pub time_in_force: Option<TimeInForce>,
    pub reason: TradeReason,
    #[serde(default)]
    pub reason_note: Option<String>,
}

/// One N-rule block (`guided::rules::check`): `code` is a `GuidedBlockReason`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidedBlock {
    pub code: String,
    pub message: String,
}

/// IPC.md `GuidedOrderPlan`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidedOrderPlan {
    pub plan_id: String,
    pub draft: OrderDraft,
    pub price: String,
    pub limit_price: String,
    pub quantity: String,
    pub estimated_amount: String,
    /// Absent when the portfolio value is unknown (zero, negative or unreadable).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight_before_pct: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight_after_pct: Option<String>,
    pub cash_after: String,
    pub facts: Vec<PretradeFact>,
    pub blocks: Vec<GuidedBlock>,
}

/// What is kept for a plan id (journal and `preview_batch(…, guidedPlanId)` later).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredPlan {
    pub plan: GuidedOrderPlan,
    pub money: Money,
    pub reason: TradeReason,
    pub reason_note: Option<String>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
}

/// In-memory Guided order plans (10 minutes, keyed by `planId`) and the trading calendar
/// the facts use. Nothing is persisted.
#[derive(Default)]
pub struct GuidedPlanner {
    plans: Mutex<HashMap<String, StoredPlan>>,
    calendar: TradingCalendar,
}

impl GuidedPlanner {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<String, StoredPlan>> {
        self.plans.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Stores `plan` until `now + 10 min`; drops expired plans and, past
    /// [`MAX_STORED_PLANS`], the oldest.
    pub fn insert(
        &self,
        plan: GuidedOrderPlan,
        money: Money,
        reason: TradeReason,
        reason_note: Option<String>,
        now: DateTime<Utc>,
    ) {
        let mut plans = self.lock();
        plans.retain(|_, p| p.expires_at > now);
        while plans.len() >= MAX_STORED_PLANS {
            let oldest = plans
                .iter()
                .min_by_key(|(_, p)| p.created_at)
                .map(|(id, _)| id.clone());
            match oldest {
                Some(id) => plans.remove(&id),
                None => break,
            };
        }
        plans.insert(
            plan.plan_id.clone(),
            StoredPlan {
                plan,
                money,
                reason,
                reason_note,
                created_at: now,
                expires_at: now + Duration::minutes(PLAN_TTL_MINUTES),
            },
        );
    }

    /// The plan with `id` while it hasn't expired.
    pub fn get(&self, id: &str, now: DateTime<Utc>) -> Option<StoredPlan> {
        let mut plans = self.lock();
        match plans.get(id) {
            Some(p) if p.expires_at > now => Some(p.clone()),
            Some(_) => {
                plans.remove(id);
                None
            }
            None => None,
        }
    }

    /// Plans currently held (tests).
    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Is `date` a trading day? The calendar, else (a failed read) weekdays.
    async fn is_trading_day(&self, api: &dyn ClearStreetApi, date: NaiveDate) -> bool {
        use chrono::Datelike;
        match self.calendar.is_trading_day(api, date).await {
            Ok(t) => t,
            Err(e) => {
                tracing::warn!(kind = ?e.kind, error = %e.message, request_id = ?e.request_id, "guided plan: market calendar unreadable; using weekdays");
                !matches!(date.weekday(), chrono::Weekday::Sat | chrono::Weekday::Sun)
            }
        }
    }

    /// The `n`-th trading day after `today`.
    async fn nth_trading_day_after(
        &self,
        api: &dyn ClearStreetApi,
        today: NaiveDate,
        n: usize,
    ) -> Option<NaiveDate> {
        let mut found = 0;
        for step in 1..=MAX_CALENDAR_STEPS {
            let d = today + Duration::days(step);
            if self.is_trading_day(api, d).await {
                found += 1;
                if found == n {
                    return Some(d);
                }
            }
        }
        None
    }

    /// Today and the trading days before it, [`facts::DAY_TRADE_WINDOW`] in all.
    async fn day_trade_window(&self, api: &dyn ClearStreetApi, today: NaiveDate) -> Vec<NaiveDate> {
        let mut days = vec![today];
        for step in 1..=MAX_CALENDAR_STEPS {
            if days.len() >= facts::DAY_TRADE_WINDOW {
                break;
            }
            let d = today - Duration::days(step);
            if self.is_trading_day(api, d).await {
                days.push(d);
            }
        }
        days
    }
}

/// The request, checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Amount {
    Dollars(Decimal),
    Quantity(Decimal),
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Checked {
    side: Side,
    amount: Amount,
    order_type: OrderType,
    user_limit: Option<Decimal>,
    time_in_force: TimeInForce,
    reason: TradeReason,
    reason_note: Option<String>,
}

fn positive(raw: &str) -> Option<Decimal> {
    parse_decimal(raw).filter(|d| *d > Decimal::ZERO)
}

fn check_request(req: &GuidedOrderRequest) -> Result<Checked, AppError> {
    validate_instrument_uuid("instrumentId", &req.instrument_id)?;
    let mut errors = BTreeMap::new();
    if !matches!(req.side, Side::Buy | Side::Sell) {
        errors.insert("side".to_string(), "Choose Buy or Sell.".to_string());
    }
    let order_type = req.order_type.unwrap_or(OrderType::Limit);
    if !matches!(order_type, OrderType::Limit | OrderType::Market) {
        errors.insert(
            "orderType".to_string(),
            "Guided mode uses limit or market orders only.".to_string(),
        );
    }
    let time_in_force = req.time_in_force.unwrap_or(TimeInForce::Day);
    if !matches!(
        time_in_force,
        TimeInForce::Day | TimeInForce::GoodTillCancel
    ) {
        errors.insert(
            "timeInForce".to_string(),
            "Guided mode uses Day or Good-till-cancel orders only.".to_string(),
        );
    }
    let user_limit = match (order_type, present(&req.limit_price)) {
        (OrderType::Limit, Some(raw)) => match positive(raw) {
            Some(p) => Some(p),
            None => {
                errors.insert(
                    "limitPrice".to_string(),
                    "Enter a price above zero.".to_string(),
                );
                None
            }
        },
        // A MARKET order ignores a limit price (removed from the draft, like V-9).
        _ => None,
    };
    let a = &req.amount;
    let given = [a.dollars.is_some(), a.quantity.is_some(), a.all.is_some()]
        .iter()
        .filter(|g| **g)
        .count();
    let amount = if given != 1 {
        errors.insert("amount".to_string(), "Enter an amount.".to_string());
        None
    } else if let Some(raw) = &a.dollars {
        let d = positive(raw).map(Amount::Dollars);
        if d.is_none() {
            errors.insert(
                "amount".to_string(),
                "Enter an amount above zero.".to_string(),
            );
        }
        d
    } else if let Some(raw) = &a.quantity {
        let q = positive(raw).map(Amount::Quantity);
        if q.is_none() {
            errors.insert(
                "amount".to_string(),
                "Enter a quantity above zero.".to_string(),
            );
        }
        q
    } else if a.all == Some(true) && req.side == Side::Sell {
        Some(Amount::All)
    } else {
        errors.insert(
            "amount".to_string(),
            "\"Everything I own\" is for sells only.".to_string(),
        );
        None
    };
    if req.reason == TradeReason::Unrecognized {
        errors.insert("reason".to_string(), "Choose a reason.".to_string());
    }
    let reason_note = present(&req.reason_note).map(|s| s.trim().to_string());
    if reason_note
        .as_ref()
        .is_some_and(|n| n.chars().count() > REASON_NOTE_MAX_CHARS)
    {
        errors.insert(
            "reasonNote".to_string(),
            format!("Use {REASON_NOTE_MAX_CHARS} characters or fewer."),
        );
    }
    match amount {
        Some(amount) if errors.is_empty() => Ok(Checked {
            side: req.side,
            amount,
            order_type,
            user_limit,
            time_in_force,
            reason: req.reason,
            reason_note,
        }),
        _ => Err(AppError::validation(errors)),
    }
}

/// The account's fresh holdings for one plan (real or practice).
#[derive(Debug, Clone, Default)]
pub struct PlanPortfolio {
    /// Portfolio value; `None` when unknown.
    pub equity: Option<Decimal>,
    pub positions: Vec<Position>,
    /// Settled cash (real) or practice cash.
    pub cash: Decimal,
    /// Open BUY orders: (instrument id, leaves quantity, limit price or `None` = MARKET).
    pub open_buys: Vec<(String, Decimal, Option<Decimal>)>,
    /// Fills of the last 30 days; `None` = unreadable.
    pub trades: Option<Vec<TradeMark>>,
    /// N-7 applies (real margin account under 25,000).
    pub day_trade_limit_applies: bool,
}

/// Everything [`build_plan`] needs besides the portfolio. Pure inputs.
#[derive(Debug, Clone)]
pub struct PlanContext<'a> {
    pub now: DateTime<Utc>,
    pub instrument: &'a Instrument,
    /// Fresh snapshots: the instrument's and those of open MARKET BUY orders.
    pub snapshots: &'a [MarketDataSnapshot],
    pub portfolio: &'a PlanPortfolio,
    pub limits: FactLimits,
    pub core_funds: &'a [BroadFundEntry],
    pub earnings: &'a [NaiveDate],
    pub earnings_window_end: Option<NaiveDate>,
    pub day_trade_window: &'a [NaiveDate],
}

/// Plan limits from the accepted plan, else the D-N5 defaults (no core target).
pub fn fact_limits(numbers: Option<PlanNumbers>) -> Result<FactLimits, AppError> {
    Ok(match numbers {
        Some(n) => FactLimits {
            position_limit_pct: n.position_limit_pct,
            hard_ceiling_pct: n.hard_ceiling_pct,
            cool_off_over_pct: n.cool_off_over_pct,
            core_target_pct: Some(n.core_pct),
        },
        None => {
            let d = GuidedLimits::default();
            let p = |s: &str| {
                parse_decimal(s).ok_or_else(|| AppError::bug(format_args!("bad default {s:?}")))
            };
            FactLimits {
                position_limit_pct: p(&d.position_limit_pct)?,
                hard_ceiling_pct: p(&d.hard_ceiling_pct)?,
                cool_off_over_pct: p(&d.cool_off_over_pct)?,
                core_target_pct: None,
            }
        }
    })
}

fn long_position<'a>(positions: &'a [Position], instrument_id: &str) -> Option<&'a Position> {
    positions
        .iter()
        .find(|p| p.instrument_id == instrument_id && p.position_type == PositionType::Long)
}

fn last_price(s: &MarketDataSnapshot) -> Option<Decimal> {
    crate::alerts::snapshot_price(s).filter(|p| *p > Decimal::ZERO)
}

/// N-3 `cash_left`: cash − Σ(open BUY leaves × limit; MARKET at last price × 1.01). An
/// open MARKET BUY without a price counts at nothing it can be valued at: it is skipped
/// and logged (the rule itself decides at preview).
fn cash_left(p: &PlanPortfolio, snapshots: &[MarketDataSnapshot]) -> Result<Decimal, AppError> {
    let mut reserved = Decimal::ZERO;
    for (id, qty, limit) in &p.open_buys {
        let px = match limit {
            Some(l) => Some(*l),
            None => snapshots
                .iter()
                .find(|s| &s.instrument_id == id)
                .and_then(last_price)
                .map(|px| checked::mul(px, MARKET_BUY_FACTOR))
                .transpose()?,
        };
        match px {
            Some(px) => reserved = checked::add(reserved, checked::mul(*qty, px)?)?,
            None => {
                tracing::warn!(instrument_id = %id, "guided plan: open market buy without a price")
            }
        }
    }
    checked::sub(p.cash, reserved)
}

/// Builds the plan (without id/blocks storage) from fresh data. Pure.
pub fn build_plan(
    req: &GuidedOrderRequest,
    ctx: &PlanContext<'_>,
    plan_id: String,
) -> Result<GuidedOrderPlan, AppError> {
    let c = check_request(req)?;
    let inst = ctx.instrument;
    let symbol = inst.symbol.as_str();
    let snapshot = ctx.snapshots.iter().find(|s| s.instrument_id == inst.id);
    let price =
        convert::reference_price(c.side, snapshot.and_then(|s| s.last_quote.as_ref()), symbol)?;
    let protected = convert::protected_limit(c.side, price, &inst.tick_rules)?;
    let limit = c.user_limit.unwrap_or(protected);
    // The price a quantity is converted and estimated at: the limit (LIMIT), N-3's
    // ask × 1.01 (MARKET BUY), the bid (MARKET SELL).
    let estimate_px = match (c.order_type, c.side) {
        (OrderType::Market, Side::Buy) => checked::mul(price, MARKET_BUY_FACTOR)?,
        (OrderType::Market, _) => price,
        _ => limit,
    };
    let held = long_position(&ctx.portfolio.positions, &inst.id);
    let quantity = match c.amount {
        Amount::Dollars(d) => {
            convert::quantity_for_dollars(d, estimate_px, inst.is_fractionable, symbol)?
        }
        Amount::Quantity(q) => q.normalize(),
        Amount::All => match held
            .map(|p| p.available_quantity)
            .filter(|q| *q > Decimal::ZERO)
        {
            Some(q) => q.normalize(),
            None => {
                return Err(field_error(
                    "amount",
                    format!("Guided mode can't sell more than you own. You own 0 of {symbol}."),
                ));
            }
        },
    };
    let estimated = checked::mul(quantity, estimate_px)?;

    let equity = ctx.portfolio.equity.filter(|e| *e > Decimal::ZERO);
    let mv = held.map_or(Decimal::ZERO, |p| p.market_value);
    let after_mv = match c.side {
        Side::Buy => checked::add(mv, estimated)?,
        _ => checked::sub(mv, estimated)?.max(Decimal::ZERO),
    };
    let core = is_core_instrument(inst, ctx.core_funds);
    let (weight_before, weight_after, core_after) = match equity {
        Some(e) => {
            let core_now = checked::sum(
                ctx.portfolio
                    .positions
                    .iter()
                    .filter(|p| p.position_type == PositionType::Long && is_core(p, ctx.core_funds))
                    .map(|p| p.market_value),
            )?;
            let core_after = if core && c.side == Side::Buy {
                Some(facts::pct_of(checked::add(core_now, estimated)?, e)?)
            } else {
                None
            };
            (
                Some(facts::pct_of(mv, e)?),
                Some(facts::pct_of(after_mv, e)?),
                core_after,
            )
        }
        None => (None, None, None),
    };
    let left = cash_left(ctx.portfolio, ctx.snapshots)?;
    let cash_after = match c.side {
        Side::Buy => checked::sub(left, estimated)?,
        _ => checked::add(left, estimated)?,
    };

    let change_pct = snapshot.and_then(snapshot_change_pct);
    let list = facts::compute(&FactsInput {
        now: ctx.now,
        side: c.side,
        instrument_id: &inst.id,
        is_core: core,
        limits: ctx.limits,
        portfolio_value: equity,
        weight_after_pct: weight_after,
        core_after_pct: core_after,
        estimated_amount: estimated,
        cash_after: Some(cash_after),
        change_pct,
        unrealized_pnl: held.and_then(|p| p.unrealized_pnl),
        earnings: ctx.earnings,
        earnings_window_end: ctx.earnings_window_end,
        trades: ctx.portfolio.trades.as_deref(),
        day_trade_window: ctx.day_trade_window,
        day_trade_limit_applies: ctx.portfolio.day_trade_limit_applies,
    })?;

    let limit_text = limit.normalize().to_string();
    let quantity_text = quantity.to_string();
    let draft = OrderDraft {
        draft_id: uuid::Uuid::now_v7().to_string(),
        symbol: inst.symbol.clone(),
        instrument_id: Some(inst.id.clone()),
        side: c.side,
        quantity: quantity_text.clone(),
        order_type: c.order_type,
        limit_price: (c.order_type == OrderType::Limit).then(|| limit_text.clone()),
        stop_price: None,
        trailing_offset: None,
        trailing_offset_type: None,
        limit_offset: None,
        time_in_force: c.time_in_force,
        expires_at: None,
        strategy: StrategyKind::Sor,
        dma_destination: None,
        strategy_start_at: None,
        strategy_end_at: None,
        extended_hours: false,
        source: DraftSource::Ticket,
    };
    Ok(GuidedOrderPlan {
        plan_id,
        draft,
        price: price.normalize().to_string(),
        limit_price: limit_text,
        quantity: quantity_text,
        estimated_amount: facts::money2(estimated),
        weight_before_pct: weight_before.map(facts::pct1),
        weight_after_pct: weight_after.map(facts::pct1),
        cash_after: facts::money2(cash_after),
        facts: list,
        // TODO(N3 integration): fill from `guided::rules::check` (N-1…N-7, built
        // separately). Until then `preview_batch` / `paper_preview` stay authoritative.
        blocks: Vec::new(),
    })
}

/// SAFETY.md §9.1: on the broad-fund list by exact symbol **and** resolved id.
fn is_core_instrument(inst: &Instrument, core_funds: &[BroadFundEntry]) -> bool {
    core_funds
        .iter()
        .any(|f| f.symbol == inst.symbol && f.instrument_id.as_deref() == Some(inst.id.as_str()))
}

fn rfc3339(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

fn trade_mark(e: &Execution) -> Option<TradeMark> {
    Some(TradeMark {
        instrument_id: e.instrument_id.clone()?,
        side: e.side,
        at: e.transaction_time,
    })
}

fn log_soft(what: &str, e: &AppError) {
    tracing::warn!(kind = ?e.kind, error = %e.message, request_id = ?e.request_id, "guided plan: {what} unreadable");
}

/// Real money: balances, positions and open orders must be read (else the error); the
/// last 30 days of executions are optional (`trades: None`).
async fn real_portfolio(
    api: &dyn ClearStreetApi,
    account: SelectedAccount,
    now: DateTime<Utc>,
) -> Result<PlanPortfolio, AppError> {
    let (balances, positions, open) = tokio::try_join!(
        fetch_balances(api, account.id),
        fetch_positions(api, account.id),
        fetch_open_orders(api, account.id)
    )?;
    let from = now - Duration::days(facts::RECENT_DAYS);
    let trades = match fetch_all::<Execution>(
        api,
        &format!("/v1/accounts/{}/executions", account.id),
        &[("from", rfc3339(from))],
        crate::commands::accounts::MAX_PAGE_SIZE,
    )
    .await
    {
        Ok(execs) => Some(execs.iter().filter_map(trade_mark).collect()),
        Err(e) => {
            log_soft("executions", &e);
            None
        }
    };
    let margin =
        balances.margin_type.allows_shorting() || account.subtype == Some(AccountSubtype::Margin);
    Ok(PlanPortfolio {
        equity: Some(balances.equity),
        positions,
        cash: balances.settled_cash,
        open_buys: open_buys(&open),
        trades,
        day_trade_limit_applies: margin && balances.equity < DAY_TRADE_EQUITY,
    })
}

fn open_buys(open: &[Order]) -> Vec<(String, Decimal, Option<Decimal>)> {
    open.iter()
        .filter(|o| o.side == Side::Buy)
        .filter_map(|o| {
            let id = o.instrument_id.clone()?;
            let limit = match o.order_type {
                OrderType::Market => None,
                _ => Some(o.limit_price.or(o.stop_price)?),
            };
            Some((id, o.leaves_quantity, limit))
        })
        .collect()
}

/// Practice money: the paper account (none → `blocked` "Create a practice account
/// first."), valued at a fresh snapshot; the last 30 days of practice fills. N-7 never
/// applies to practice.
async fn practice(
    db: &Arc<Db>,
    api: Arc<dyn ClearStreetApi>,
    now: DateTime<Utc>,
) -> Result<PlanPortfolio, AppError> {
    let since = now - Duration::days(facts::RECENT_DAYS);
    let db2 = db.clone();
    let (account, orders, fills) = tokio::task::spawn_blocking(move || {
        let account = ledger::get_account(&db2)?;
        let orders = ledger::list_orders(&db2, true, 1000)?;
        let mut fills = Vec::new();
        let mut offset = 0;
        loop {
            let page = ledger::list_fills(&db2, offset, FILLS_PAGE)?;
            let n = page.len();
            let done = n < FILLS_PAGE as usize || page.last().is_some_and(|f| f.at < since);
            fills.extend(page.into_iter().filter(|f| f.at >= since));
            if done {
                break;
            }
            offset += FILLS_PAGE;
        }
        Ok::<_, AppError>((account, orders, fills))
    })
    .await
    .map_err(AppError::from)??;
    let Some(account) = account else {
        return Err(AppError::blocked(ledger::NO_ACCOUNT_MESSAGE));
    };
    let ro = ReadOnlyClient::new(api);
    let valued = practice_portfolio(db, &ro).await?;
    let positions = match &valued {
        Some(p) => p.positions.clone(),
        None => {
            // A held instrument without a price: positions without values; weights unknown.
            let db3 = db.clone();
            tokio::task::spawn_blocking(move || ledger::list_positions(&db3))
                .await
                .map_err(AppError::from)??
                .into_iter()
                .map(|p| Position {
                    account_id: 0,
                    instrument_id: p.instrument_id,
                    instrument_type: crate::clearstreet::models::SecurityType::CommonStock,
                    symbol: p.symbol,
                    position_type: PositionType::Long,
                    quantity: p.quantity,
                    available_quantity: p.quantity,
                    market_value: Decimal::ZERO,
                    avg_price: Some(p.avg_price),
                    closing_price: None,
                    closing_price_date: None,
                    cost_basis: None,
                    daily_realized_pnl: None,
                    daily_unrealized_pnl: None,
                    daily_unrealized_pnl_pct: None,
                    instrument_price: None,
                    unrealized_pnl: None,
                    unrealized_pnl_pct: None,
                    underlying_instrument_id: None,
                    underlying_instrument_type: None,
                })
                .collect()
        }
    };
    Ok(PlanPortfolio {
        equity: valued.map(|p| p.equity),
        positions,
        cash: account.cash,
        open_buys: orders
            .iter()
            .filter(|o| o.side == PaperSide::Buy)
            .map(|o| {
                let limit = match o.order_type {
                    PaperOrderType::Limit => o.limit_price,
                    PaperOrderType::Market => None,
                };
                (o.instrument_id.clone(), o.quantity, limit)
            })
            .collect(),
        trades: Some(
            fills
                .iter()
                .map(|f| TradeMark {
                    instrument_id: f.instrument_id.clone(),
                    side: match f.side {
                        PaperSide::Buy => Side::Buy,
                        PaperSide::Sell => Side::Sell,
                    },
                    at: f.at,
                })
                .collect(),
        ),
        day_trade_limit_applies: false,
    })
}

/// What [`plan_order`] needs from the app.
pub struct PlanDeps<'a> {
    pub api: Arc<dyn ClearStreetApi>,
    pub db: &'a Arc<Db>,
    pub broad_funds: &'a BroadFunds,
    pub planner: &'a GuidedPlanner,
    pub mode: (Mode, Money),
    pub account: Option<SelectedAccount>,
    pub now: DateTime<Utc>,
}

/// `guided_plan_order`: Guided mode only. Reads (GET only) the instrument, a fresh
/// snapshot, the holdings (real or practice), events, executions and the calendar, then
/// converts and computes the facts, stores the plan for 10 minutes and returns it.
/// Sends nothing; previews nothing.
pub async fn plan_order(
    deps: &PlanDeps<'_>,
    req: &GuidedOrderRequest,
) -> Result<GuidedOrderPlan, AppError> {
    let (mode, money) = deps.mode;
    if mode != Mode::Guided {
        return Err(AppError::blocked(GUIDED_ONLY_MESSAGE));
    }
    let checked_req = check_request(req)?;
    let api = deps.api.as_ref();
    let now = deps.now;

    let portfolio = match money {
        Money::Real => {
            let account = deps.account.ok_or_else(AppError::not_connected)?;
            real_portfolio(api, account, now).await?
        }
        Money::Practice => practice(deps.db, deps.api.clone(), now).await?,
    };
    let instrument = fetch_instrument(api, &req.instrument_id).await?;
    let mut ids = vec![instrument.id.clone()];
    ids.extend(
        portfolio
            .open_buys
            .iter()
            .filter(|(_, _, l)| l.is_none())
            .map(|(id, _, _)| id.clone()),
    );
    let snapshots = fetch_snapshots(api, &ids).await?;

    let db = deps.db.clone();
    let accepted = tokio::task::spawn_blocking(move || plan::accepted_plan(&db))
        .await
        .map_err(AppError::from)??;
    let limits = fact_limits(accepted.as_ref().map(PlanNumbers::from_plan).transpose()?)?;
    let core_funds = match deps.broad_funds.list_with_status(api).await {
        Ok(l) => l.entries,
        Err(e) => {
            log_soft("broad-fund list", &e);
            Vec::new()
        }
    };

    let today = new_york_date(now);
    let earnings: Vec<NaiveDate> = match fetch_research(api, &instrument.id, "events", None).await {
        Ok(Research::Events(ev)) => ev.earnings.iter().map(|e| e.date).collect(),
        Ok(_) => Vec::new(),
        Err(e) => {
            log_soft("events", &e);
            Vec::new()
        }
    };
    let horizon = today + Duration::days(EARNINGS_LOOKAHEAD_DAYS);
    let earnings_window_end = if earnings.iter().any(|d| *d >= today && *d <= horizon) {
        deps.planner
            .nth_trading_day_after(api, today, facts::EARNINGS_TRADING_DAYS)
            .await
    } else {
        None
    };
    let day_trade_window = match &portfolio.trades {
        Some(t) if facts::creates_day_trade(checked_req.side, &instrument.id, t, now) => {
            deps.planner.day_trade_window(api, today).await
        }
        _ => Vec::new(),
    };

    let plan = build_plan(
        req,
        &PlanContext {
            now,
            instrument: &instrument,
            snapshots: &snapshots,
            portfolio: &portfolio,
            limits,
            core_funds: &core_funds,
            earnings: &earnings,
            earnings_window_end,
            day_trade_window: &day_trade_window,
        },
        uuid::Uuid::now_v7().to_string(),
    )?;
    deps.planner.insert(
        plan.clone(),
        money,
        checked_req.reason,
        checked_req.reason_note,
        now,
    );
    Ok(plan)
}

/// `guided_plan_order(req)`: IPC.md. Thin wrapper over [`plan_order`].
#[tauri::command]
pub async fn guided_plan_order(
    req: GuidedOrderRequest,
    state: State<'_, AppState>,
) -> Result<GuidedOrderPlan, AppError> {
    let api: Arc<dyn ClearStreetApi> = state.api.clone();
    plan_order(
        &PlanDeps {
            api,
            db: &state.db,
            broad_funds: &state.broad_funds,
            planner: &state.guided_plans,
            mode: state.mode.current(),
            account: crate::commands::live::selected_account(&state.session),
            now: Utc::now(),
        },
        &req,
    )
    .await
}

#[cfg(test)]
mod tests;
