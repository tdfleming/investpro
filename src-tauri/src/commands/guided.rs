//! `commands/guided.rs` group (docs/IPC.md). N1-05: `guided_broad_funds`; N3-03:
//! `guided_plan_order`. Read-only: nothing here touches an order endpoint. Every request
//! `guided_plan_order` makes is a `GET`; it never previews and never sends.
//!
//! N3 integration: the plan runs the same N-rules (`guided::rules::check`) as
//! `preview_batch` / `paper_preview`, so `GuidedOrderPlan.blocks` shows a block before
//! the preview does (the preview stays authoritative, from fresh reads). Because the UI
//! re-plans as the user types, the plan path keeps the last 30 days of executions (per
//! account) and an instrument's events for [`READ_CACHE_SECONDS`]; `preview_batch` never
//! uses this cache. N3-04: a stored plan is the journal entry's source ([`TradeSeed`]).
//!
//! N4-05: `guided_instrument_fit`, the "How it fits your plan" card: the same holdings,
//! limits and weight maths, with nothing stored.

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
    AccountSubtype, Execution, Instrument, MarketDataSnapshot, MarketHoursDetail, Order, OrderType,
    Position, PositionType, SecurityType, Side, TimeInForce,
};
use crate::clearstreet::pagination::fetch_all;
use crate::clearstreet::read_only::ReadOnlyClient;
use crate::coach::routes::pretrade::KeptReview;
use crate::commands::accounts::{fetch_balances, fetch_positions, new_york_date};
use crate::commands::market::fetch_instrument;
use crate::db::Db;
use crate::error::AppError;
use crate::guided::convert::{self, field_error};
use crate::guided::facts::{self, FactLimits, FactsInput, PretradeFact, TradeMark};
use crate::guided::health::is_core;
use crate::guided::journal::{self, TradeSeed};
use crate::guided::plan::{self, GuidedLimits, PlanNumbers};
use crate::guided::rules::{
    self, AccountFacts, GuidedBlockReason, GuidedRefusal, HoldingFacts, OpenOrderFacts,
    RuleContext, RuleDraft, RuleLimits, RuleQuote,
};
use crate::history::TradingCalendar;
use crate::learn::{BroadFundEntry, BroadFunds};
use crate::mode::{Mode, Money};
use crate::orders::draft::{DraftSource, OrderDraft, StrategyKind, parse_decimal, present};
use crate::orders::validate::looks_like_osi;
use crate::paper::engine::{paper_open_order_facts, practice_portfolio};
use crate::paper::ledger::{self, PaperOrderType, PaperSide};
use crate::pollers::orders::fetch_open_orders;
use crate::pollers::quotes::fetch_snapshots;
use crate::research::{Research, fetch_research, validate_instrument_uuid};
use crate::safety::guided::{market_hours_now, recent_holidays};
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
/// The plan path's read cache (executions per account, events per instrument): how long
/// a successful read is reused. `preview_batch` never reads this cache.
pub const READ_CACHE_SECONDS: i64 = 20;

pub use crate::guided::journal::TradeReason;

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

/// One N-rule block (`guided::rules::check`): `code` is the rule's reason
/// (`GuidedBlockReason::code()` on the wire, e.g. `"guided_concentration_ceiling"`) and
/// `message` its exact text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GuidedBlock {
    pub code: GuidedBlockReason,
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
#[derive(Debug, Clone)]
pub struct StoredPlan {
    pub plan: GuidedOrderPlan,
    pub money: Money,
    /// The account selected when the plan was made (real money: a preview for another
    /// account refuses the plan link, [`journal::MSG_PLAN_OTHER_ACCOUNT`]).
    pub account_id: Option<i64>,
    pub reason: TradeReason,
    pub reason_note: Option<String>,
    /// The accepted plan's version when the plan was made (`None` without one).
    pub plan_version: Option<i64>,
    pub created_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    /// The coach's answer about this plan (N5-01), shared by every copy of it.
    pub review: Arc<KeptReview>,
}

impl StoredPlan {
    /// Practice has one local account, whatever account is selected.
    pub fn is_for(&self, money: Money, account_id: Option<i64>) -> bool {
        self.money == money && (money == Money::Practice || self.account_id == account_id)
    }

    /// What the journal entry of this plan's submit carries (N3-04).
    pub fn journal_seed(&self) -> TradeSeed {
        let p = &self.plan;
        TradeSeed {
            plan_id: p.plan_id.clone(),
            money: self.money,
            instrument_id: p.draft.instrument_id.clone().unwrap_or_default(),
            symbol: p.draft.symbol.clone(),
            side: p.draft.side,
            reason: self.reason,
            reason_note: self.reason_note.clone(),
            facts: p.facts.clone(),
            price_at_time: p.price.clone(),
            quantity: p.quantity.clone(),
            estimated_amount: p.estimated_amount.clone(),
            plan_version: self.plan_version,
            draft: p.draft.clone(),
            coach_summary: self.review.summary(),
            sent: journal::SentMark::default(),
        }
    }
}

/// The plan path's cached reads ([`READ_CACHE_SECONDS`]).
#[derive(Default)]
struct ReadCache {
    /// Real money, by account id: the last 30 days of executions.
    executions: HashMap<i64, (DateTime<Utc>, Vec<Execution>)>,
    /// By instrument id: its earnings dates.
    events: HashMap<String, (DateTime<Utc>, Vec<NaiveDate>)>,
    /// By instrument id: its sector, `None` when ClearStreet has none ([`SECTOR_HOURS`]).
    sectors: HashMap<String, (DateTime<Utc>, Option<String>)>,
}

fn fresh_enough(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    now >= at && now - at < Duration::seconds(READ_CACHE_SECONDS)
}

/// In-memory Guided order plans (10 minutes, keyed by `planId`) and the trading calendar
/// the facts use. Nothing is persisted.
#[derive(Default)]
pub struct GuidedPlanner {
    plans: Mutex<HashMap<String, StoredPlan>>,
    calendar: TradingCalendar,
    reads: Mutex<ReadCache>,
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
        self.insert_with_version(plan, money, None, reason, reason_note, None, now);
    }

    /// [`Self::insert`] with the plan's account and the accepted plan's version (for the
    /// journal).
    #[allow(clippy::too_many_arguments)]
    pub fn insert_with_version(
        &self,
        plan: GuidedOrderPlan,
        money: Money,
        account_id: Option<i64>,
        reason: TradeReason,
        reason_note: Option<String>,
        plan_version: Option<i64>,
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
                account_id,
                reason,
                reason_note,
                plan_version,
                created_at: now,
                expires_at: now + Duration::minutes(PLAN_TTL_MINUTES),
                review: Arc::default(),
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

    /// The plan `coach_pretrade_review` is about: still stored, and for the current mode,
    /// money and (real) account. Without an account its facts can still be shown.
    pub fn plan_to_review(
        &self,
        plan_id: &str,
        (mode, money): (Mode, Money),
        account_id: Option<i64>,
        now: DateTime<Utc>,
    ) -> Result<StoredPlan, AppError> {
        if mode != Mode::Guided {
            return Err(AppError::blocked(GUIDED_ONLY_MESSAGE));
        }
        let stored = self
            .get(plan_id, now)
            .ok_or_else(|| AppError::blocked(journal::MSG_PLAN_EXPIRED))?;
        if stored.money != money {
            return Err(AppError::blocked(journal::MSG_PLAN_MISMATCH));
        }
        if account_id.is_some() && !stored.is_for(money, account_id) {
            return Err(AppError::blocked(journal::MSG_PLAN_OTHER_ACCOUNT));
        }
        Ok(stored)
    }

    /// The journal seed for a preview that names `plan_id` (N3-04): the plan must still be
    /// stored (else `blocked` [`journal::MSG_PLAN_EXPIRED`]), be for `money`, and the
    /// drafts must be exactly its one draft (else `blocked` [`journal::MSG_PLAN_MISMATCH`]).
    /// Real money: the preview's account must be the plan's (else `blocked`
    /// [`journal::MSG_PLAN_OTHER_ACCOUNT`]); practice has one local account.
    pub fn seed_for(
        &self,
        plan_id: &str,
        money: Money,
        account_id: Option<i64>,
        drafts: &[OrderDraft],
        now: DateTime<Utc>,
    ) -> Result<TradeSeed, AppError> {
        let stored = self
            .get(plan_id, now)
            .ok_or_else(|| AppError::blocked(journal::MSG_PLAN_EXPIRED))?;
        if money == Money::Real
            && stored.money == Money::Real
            && (account_id.is_none() || stored.account_id != account_id)
        {
            return Err(AppError::blocked(journal::MSG_PLAN_OTHER_ACCOUNT));
        }
        let seed = stored.journal_seed();
        seed.check_drafts(money, drafts)?;
        Ok(seed)
    }

    pub(super) fn calendar(&self) -> &TradingCalendar {
        &self.calendar
    }

    fn reads(&self) -> MutexGuard<'_, ReadCache> {
        self.reads.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The last 30 days of executions of `account_id`: cached for
    /// [`READ_CACHE_SECONDS`], else every page read (`GET`). `None` (logged, not cached)
    /// when they can't be read.
    async fn recent_executions(
        &self,
        api: &dyn ClearStreetApi,
        account_id: i64,
        now: DateTime<Utc>,
    ) -> Option<Vec<Execution>> {
        if let Some((at, list)) = self.reads().executions.get(&account_id)
            && fresh_enough(*at, now)
        {
            return Some(list.clone());
        }
        let from = now - Duration::days(facts::RECENT_DAYS);
        match fetch_all::<Execution>(
            api,
            &format!("/v1/accounts/{account_id}/executions"),
            &[("from", rfc3339(from))],
            crate::commands::accounts::MAX_PAGE_SIZE,
        )
        .await
        {
            Ok(list) => {
                self.reads()
                    .executions
                    .insert(account_id, (now, list.clone()));
                Some(list)
            }
            Err(e) => {
                log_soft("executions", &e);
                None
            }
        }
    }

    /// The instrument's earnings dates (`events`): cached for [`READ_CACHE_SECONDS`].
    /// Unreadable → none (logged, not cached).
    async fn earnings(
        &self,
        api: &dyn ClearStreetApi,
        instrument_id: &str,
        now: DateTime<Utc>,
    ) -> Vec<NaiveDate> {
        if let Some((at, dates)) = self.reads().events.get(instrument_id)
            && fresh_enough(*at, now)
        {
            return dates.clone();
        }
        match fetch_research(api, instrument_id, "events", None).await {
            Ok(r) => {
                let dates: Vec<NaiveDate> = match r {
                    Research::Events(ev) => ev.earnings.iter().map(|e| e.date).collect(),
                    _ => Vec::new(),
                };
                let mut reads = self.reads();
                reads.events.retain(|_, (at, _)| fresh_enough(*at, now));
                reads
                    .events
                    .insert(instrument_id.to_string(), (now, dates.clone()));
                dates
            }
            Err(e) => {
                log_soft("events", &e);
                Vec::new()
            }
        }
    }

    /// The instrument's earnings dates, and the end of the window the earnings fact looks at
    /// when one of them is near.
    pub(super) async fn earnings_facts(
        &self,
        api: &dyn ClearStreetApi,
        instrument_id: &str,
        now: DateTime<Utc>,
    ) -> (Vec<NaiveDate>, Option<NaiveDate>) {
        let today = new_york_date(now);
        let earnings = self.earnings(api, instrument_id, now).await;
        let horizon = today + Duration::days(EARNINGS_LOOKAHEAD_DAYS);
        let end = if earnings.iter().any(|d| *d >= today && *d <= horizon) {
            self.nth_trading_day_after(api, today, facts::EARNINGS_TRADING_DAYS)
                .await
        } else {
            None
        };
        (earnings, end)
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
    pub(super) async fn day_trade_window(
        &self,
        api: &dyn ClearStreetApi,
        today: NaiveDate,
    ) -> Vec<NaiveDate> {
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
    /// The N-rules' view of the open orders (real or practice).
    pub open_orders: Vec<OpenOrderFacts>,
    /// Margin facts (real; default for practice).
    pub account: AccountFacts,
    /// The executions of the last 30 days (real; N-7). `None` = unreadable (or practice).
    pub executions: Option<Vec<Execution>>,
    /// Broad-fund buys earlier in the same batch (a coach rebalance; 0 for one trade).
    pub batch_core: Decimal,
}

/// What the N-rules need besides the plan context: the same inputs
/// `safety::guided::check_batch` gathers for `preview_batch` (SAFETY.md §9.2).
#[derive(Debug, Clone, Copy)]
pub struct PlanRuleInputs<'a> {
    pub money: Money,
    /// A fresh market-hours read (only read for a MARKET order; `None` blocks it, N-1).
    pub market: Option<&'a MarketHoursDetail>,
    pub limits: RuleLimits,
    /// Weekday holidays of the N-7 window.
    pub holidays: &'a [NaiveDate],
    /// The calendar couldn't be read: N-7 counts weekdays over a wider window.
    pub holidays_unknown: bool,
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
    pub rules: PlanRuleInputs<'a>,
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
            let core_now = checked::add(core_now, ctx.portfolio.batch_core)?;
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
    let blocks = rule_blocks(ctx, &draft)?;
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
        blocks,
    })
}

/// N3 integration: the N-rules (`guided::rules::check`, the one function
/// `preview_batch` and `paper_preview` run) on the plan's draft. A rule block is reported
/// in `blocks` (code and exact message); anything else the rules refuse with (an amount
/// too large, no live price for a MARKET order) fails the plan like it would fail the
/// preview.
fn rule_blocks(ctx: &PlanContext<'_>, draft: &OrderDraft) -> Result<Vec<GuidedBlock>, AppError> {
    let p = ctx.portfolio;
    let holdings = HoldingFacts::from_positions(&p.positions)?;
    let quotes: HashMap<String, RuleQuote> = ctx
        .snapshots
        .iter()
        .map(|s| (s.instrument_id.clone(), RuleQuote::from_snapshot(s)))
        .collect();
    let equity = p.equity.filter(|e| *e > Decimal::ZERO);
    let rule_ctx = RuleContext {
        now: ctx.now,
        money: ctx.rules.money,
        market: ctx.rules.market,
        portfolio_value: equity,
        settled_cash: Some(p.cash),
        account: p.account,
        limits: ctx.rules.limits,
        core_funds: ctx.core_funds,
        holdings: &holdings,
        open_orders: &p.open_orders,
        quotes: &quotes,
        executions: p.executions.as_deref(),
        holidays: ctx.rules.holidays,
        holidays_unknown: ctx.rules.holidays_unknown,
    };
    let rule_drafts = [RuleDraft {
        draft,
        instrument: ctx.instrument,
    }];
    match rules::check(&rule_ctx, &rule_drafts) {
        Ok(_) => Ok(Vec::new()),
        Err(GuidedRefusal::Blocked(b)) => Ok(vec![GuidedBlock {
            code: b.code,
            message: b.message,
        }]),
        Err(GuidedRefusal::Error(e)) => Err(e),
    }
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
    planner: &GuidedPlanner,
    account: SelectedAccount,
    now: DateTime<Utc>,
) -> Result<PlanPortfolio, AppError> {
    let (balances, positions, open) = tokio::try_join!(
        fetch_balances(api, account.id),
        fetch_positions(api, account.id),
        fetch_open_orders(api, account.id)
    )?;
    // Cached for a few seconds (the UI re-plans as the user types).
    let executions = planner.recent_executions(api, account.id, now).await;
    let trades = executions
        .as_ref()
        .map(|execs| execs.iter().filter_map(trade_mark).collect());
    let margin =
        balances.margin_type.allows_shorting() || account.subtype == Some(AccountSubtype::Margin);
    Ok(PlanPortfolio {
        equity: Some(balances.equity),
        positions,
        cash: balances.settled_cash,
        open_buys: open_buys(&open),
        trades,
        day_trade_limit_applies: margin && balances.equity < DAY_TRADE_EQUITY,
        open_orders: OpenOrderFacts::from_orders(&open),
        account: AccountFacts {
            margin_type: Some(balances.margin_type),
            subtype: account.subtype,
        },
        executions,
        batch_core: Decimal::ZERO,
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
                    instrument_type: SecurityType::CommonStock,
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
        open_orders: paper_open_order_facts(&orders),
        account: AccountFacts::default(),
        executions: None,
        batch_core: Decimal::ZERO,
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

/// The holdings a plan or a rebalance is about, read now.
pub(super) async fn portfolio_of(deps: &PlanDeps<'_>) -> Result<PlanPortfolio, AppError> {
    match deps.mode.1 {
        Money::Real => {
            let account = deps.account.ok_or_else(AppError::not_connected)?;
            real_portfolio(deps.api.as_ref(), deps.planner, account, deps.now).await
        }
        Money::Practice => practice(deps.db, deps.api.clone(), deps.now).await,
    }
}

/// Fresh snapshots of `ids`, plus every open BUY priced at the last price (a MARKET order or
/// one without a limit price), as `check_batch` does.
pub(super) async fn snapshots_for(
    api: &dyn ClearStreetApi,
    portfolio: &PlanPortfolio,
    mut ids: Vec<String>,
) -> Result<Vec<MarketDataSnapshot>, AppError> {
    ids.extend(
        portfolio
            .open_buys
            .iter()
            .filter(|(_, _, l)| l.is_none())
            .map(|(id, _, _)| id.clone()),
    );
    ids.extend(
        portfolio
            .open_orders
            .iter()
            .filter(|o| {
                o.side == Side::Buy
                    && (o.order_type == OrderType::Market || o.limit_price.is_none())
            })
            .filter_map(|o| o.instrument_id.clone()),
    );
    ids.sort();
    ids.dedup();
    fetch_snapshots(api, &ids).await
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

    let portfolio = portfolio_of(deps).await?;
    let instrument = fetch_instrument(api, &req.instrument_id).await?;
    let snapshots = snapshots_for(api, &portfolio, vec![instrument.id.clone()]).await?;

    let db = deps.db.clone();
    let accepted = tokio::task::spawn_blocking(move || plan::get_plans(&db))
        .await
        .map_err(AppError::from)??
        .accepted;
    let plan_version = accepted.as_ref().map(|v| v.version);
    let accepted = accepted.map(|v| v.plan);
    let limits = fact_limits(accepted.as_ref().map(PlanNumbers::from_plan).transpose()?)?;
    let rule_limits = RuleLimits::from_plan(accepted.as_ref())?;
    let core_funds = match deps.broad_funds.list_with_status(api).await {
        Ok(l) => l.entries,
        Err(e) => {
            log_soft("broad-fund list", &e);
            Vec::new()
        }
    };

    let today = new_york_date(now);
    let (earnings, earnings_window_end) =
        deps.planner.earnings_facts(api, &instrument.id, now).await;
    let day_trade_window = match &portfolio.trades {
        Some(t) if facts::creates_day_trade(checked_req.side, &instrument.id, t, now) => {
            deps.planner.day_trade_window(api, today).await
        }
        _ => Vec::new(),
    };
    // N-1: a MARKET order needs a fresh market-hours read. N-7: only a real margin
    // account under the PDT equity needs the window's holidays.
    let market = if checked_req.order_type == OrderType::Market {
        market_hours_now(api).await
    } else {
        None
    };
    let (holidays, holidays_unknown) = if money == Money::Real && portfolio.day_trade_limit_applies
    {
        let read = recent_holidays(api, &deps.planner.calendar, today).await;
        (read.clone().unwrap_or_default(), read.is_none())
    } else {
        (Vec::new(), false)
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
            rules: PlanRuleInputs {
                money,
                market: market.as_ref(),
                limits: rule_limits,
                holidays: &holidays,
                holidays_unknown,
            },
        },
        uuid::Uuid::now_v7().to_string(),
    )?;
    deps.planner.insert_with_version(
        plan.clone(),
        money,
        deps.account.as_ref().map(|a| a.id),
        checked_req.reason,
        checked_req.reason_note,
        plan_version,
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

// ---------------------------------------------------------------------------------------
// guided_instrument_fit (N4-05)
// ---------------------------------------------------------------------------------------

/// `blocked` outside Guided mode.
pub const FIT_GUIDED_ONLY_MESSAGE: &str = "How it fits your plan is only available in Guided mode.";
/// `blocked` when the mode, the money or the account changed during the reads.
pub const FIT_CHANGED_MESSAGE: &str = "Your mode or account changed. Try again.";
/// The example purchase.
const FIT_EXAMPLE: Decimal = dec!(1000.00);
/// Other held companies whose sector is looked up (one read each); with more the count is
/// unknown.
const MAX_SECTOR_COMPANIES: usize = 30;
const SECTOR_READS_AT_ONCE: usize = 4;
/// All sector reads of one call together.
const SECTOR_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);
/// How long a sector is remembered; a company rarely changes it.
const SECTOR_HOURS: i64 = 24;
const MAX_CACHED_SECTORS: usize = 500;

/// IPC.md `InstrumentFit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstrumentFit {
    pub money: Money,
    pub instrument_id: String,
    pub symbol: String,
    /// `null`: no shares owned. A short or option position isn't owned shares.
    pub owned: Option<OwnedShares>,
    pub example_amount: String,
    pub weight_after_pct: Option<String>,
    pub limit_pct: Option<String>,
    pub over_limit: bool,
    pub sector: Option<String>,
    pub same_sector_count: Option<u32>,
    pub as_of: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OwnedShares {
    pub value: String,
    pub weight_pct: Option<String>,
}

/// Whose holdings a fit is about. It must be the same before and after the reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FitBasis {
    pub mode: Mode,
    pub money: Money,
    /// Changes with every mode or money change, also there and back.
    pub epoch: u64,
    pub account_id: Option<i64>,
}

/// What [`instrument_fit`] needs from the app.
pub struct FitDeps<'a> {
    pub api: Arc<dyn ClearStreetApi>,
    pub db: &'a Arc<Db>,
    pub broad_funds: &'a BroadFunds,
    pub planner: &'a GuidedPlanner,
    pub basis: &'a (dyn Fn() -> FitBasis + Send + Sync),
    pub now: DateTime<Utc>,
}

impl GuidedPlanner {
    fn cached_sector(&self, id: &str, now: DateTime<Utc>) -> Option<Option<String>> {
        let reads = self.reads();
        let (at, sector) = reads.sectors.get(id)?;
        (now >= *at && now - *at < Duration::hours(SECTOR_HOURS)).then(|| sector.clone())
    }

    fn store_sector(&self, id: String, sector: Option<String>, now: DateTime<Utc>) {
        let mut reads = self.reads();
        let keep = |at: DateTime<Utc>| now >= at && now - at < Duration::hours(SECTOR_HOURS);
        reads.sectors.retain(|_, (at, _)| keep(*at));
        if reads.sectors.len() >= MAX_CACHED_SECTORS {
            reads.sectors.clear();
        }
        reads.sectors.insert(id, (now, sector));
    }

    /// The sector of each instrument (fundamentals, `GET`), a few at a time. `None`: it has
    /// no sector. An id missing from the result couldn't be read in time (logged).
    async fn sectors(
        &self,
        api: &Arc<dyn ClearStreetApi>,
        ids: &[String],
        now: DateTime<Utc>,
    ) -> HashMap<String, Option<String>> {
        let mut found = HashMap::new();
        let mut missing = Vec::new();
        for id in ids {
            match self.cached_sector(id, now) {
                Some(sector) => {
                    found.insert(id.clone(), sector);
                }
                None => missing.push(id.clone()),
            }
        }
        let mut missing = missing.into_iter();
        let mut running = tokio::task::JoinSet::new();
        let mut start = |running: &mut tokio::task::JoinSet<_>| {
            if let Some(id) = missing.next() {
                let api = api.clone();
                running.spawn(async move {
                    let read = fetch_research(api.as_ref(), &id, "fundamentals", None).await;
                    (id, read)
                });
            }
        };
        for _ in 0..SECTOR_READS_AT_ONCE {
            start(&mut running);
        }
        let read_all = async {
            while let Some(done) = running.join_next().await {
                match done {
                    Ok((id, Ok(read))) => {
                        let sector = match read {
                            Research::Fundamentals(Some(f)) => f.sector,
                            _ => None,
                        };
                        let sector = sector
                            .map(|s| s.trim().to_owned())
                            .filter(|s| !s.is_empty());
                        self.store_sector(id.clone(), sector.clone(), now);
                        found.insert(id, sector);
                    }
                    Ok((_, Err(e))) => log_soft("sector", &e),
                    Err(e) => tracing::warn!(error = %e, "guided fit: a sector read failed"),
                }
                start(&mut running);
            }
        };
        if tokio::time::timeout(SECTOR_DEADLINE, read_all)
            .await
            .is_err()
        {
            tracing::warn!("guided fit: the sector reads took too long");
        }
        found
    }
}

/// `guided_instrument_fit`: how this instrument sits next to the current money's holdings
/// and the accepted plan. Reads only (`GET`); stores no plan, draft or order. The weights
/// and the limit come from the same reads and maths as [`plan_order`]. The example is paid
/// with the account's own cash, so the portfolio's value stays the same.
pub async fn instrument_fit(
    deps: &FitDeps<'_>,
    instrument_id: &str,
) -> Result<InstrumentFit, AppError> {
    let basis = (deps.basis)();
    if basis.mode != Mode::Guided {
        return Err(AppError::blocked(FIT_GUIDED_ONLY_MESSAGE));
    }
    validate_instrument_uuid("instrumentId", instrument_id)?;
    let fit = fit_for(deps, basis, instrument_id).await;
    // Checked first: reads that failed because of the switch say so too.
    if (deps.basis)() != basis {
        return Err(AppError::blocked(FIT_CHANGED_MESSAGE));
    }
    fit
}

async fn fit_for(
    deps: &FitDeps<'_>,
    basis: FitBasis,
    instrument_id: &str,
) -> Result<InstrumentFit, AppError> {
    let api = deps.api.as_ref();
    let instrument = fetch_instrument(api, instrument_id).await?;
    if instrument.instrument_type == Some(SecurityType::Option)
        || looks_like_osi(&instrument.symbol)
    {
        return Err(AppError::blocked(rules::MSG_OPTION));
    }
    if instrument.instrument_type != Some(SecurityType::CommonStock) {
        return Err(AppError::blocked(rules::MSG_INSTRUMENT));
    }
    let (equity, positions) = match basis.money {
        Money::Real => {
            let id = basis.account_id.ok_or_else(AppError::not_connected)?;
            let (balances, positions) =
                tokio::try_join!(fetch_balances(api, id), fetch_positions(api, id))?;
            (Some(balances.equity), positions)
        }
        Money::Practice => {
            let p = practice(deps.db, deps.api.clone(), deps.now).await?;
            (p.equity, p.positions)
        }
    };
    let held = long_position(&positions, &instrument.id)
        .filter(|p| p.quantity > Decimal::ZERO && p.instrument_type != SecurityType::Option);
    if basis.money == Money::Practice && equity.is_none() && held.is_some() {
        // `practice` gives unpriced holdings a value of zero, which isn't what they're worth.
        return Err(AppError::blocked(convert::no_price_message(
            &instrument.symbol,
        )));
    }
    let equity = equity.filter(|e| *e > Decimal::ZERO);

    let db = deps.db.clone();
    let accepted = tokio::task::spawn_blocking(move || plan::get_plans(&db))
        .await
        .map_err(AppError::from)??
        .accepted;
    let limits = RuleLimits::from_plan(accepted.as_ref().map(|v| &v.plan))?;
    let core_funds = match deps.broad_funds.list_with_status(api).await {
        Ok(l) => l.entries,
        Err(e) => {
            log_soft("broad-fund list", &e);
            Vec::new()
        }
    };
    let core = is_core_instrument(&instrument, &core_funds);

    let value = held.map_or(Decimal::ZERO, |p| p.market_value);
    let weight = equity.map(|e| facts::pct_of(value, e)).transpose()?;
    let after = checked::add(value, FIT_EXAMPLE)?;
    let weight_after = equity.map(|e| facts::pct_of(after, e)).transpose()?;
    // N-5: a broad fund has no single-position limit.
    let limit = (!core).then_some(limits.position_limit_pct);

    let (sector, same_sector_count) = if core {
        (None, None)
    } else {
        sector_facts(deps, &instrument.id, &positions, &core_funds).await
    };
    Ok(InstrumentFit {
        money: basis.money,
        owned: held.map(|p| OwnedShares {
            value: facts::money2(p.market_value),
            weight_pct: weight.map(facts::pct1),
        }),
        example_amount: facts::money2(FIT_EXAMPLE),
        weight_after_pct: weight_after.map(facts::pct1),
        limit_pct: limit.map(facts::pct1),
        over_limit: matches!((weight_after, limit), (Some(w), Some(l)) if w > l),
        sector,
        same_sector_count,
        as_of: rfc3339(deps.now),
        instrument_id: instrument.id,
        symbol: instrument.symbol,
    })
}

/// The instrument's sector and how many other held companies are in it. The count is
/// unknown unless every one of them has a known sector: a lower count would be wrong.
async fn sector_facts(
    deps: &FitDeps<'_>,
    instrument_id: &str,
    positions: &[Position],
    core_funds: &[BroadFundEntry],
) -> (Option<String>, Option<u32>) {
    let mut others: Vec<String> = positions
        .iter()
        .filter(|p| {
            p.position_type == PositionType::Long
                && p.quantity > Decimal::ZERO
                && p.instrument_type == SecurityType::CommonStock
                && p.instrument_id != instrument_id
                && !is_core(p, core_funds)
        })
        .map(|p| p.instrument_id.clone())
        .collect();
    others.sort();
    others.dedup();
    let too_many = others.len() > MAX_SECTOR_COMPANIES;
    if too_many {
        others.clear();
    }
    let mut ids = vec![instrument_id.to_owned()];
    ids.extend(others.iter().cloned());
    let sectors = deps.planner.sectors(&deps.api, &ids, deps.now).await;
    let Some(sector) = sectors.get(instrument_id).cloned().flatten() else {
        return (None, None);
    };
    let mut count = Some(0);
    for id in &others {
        count = match (count, sectors.get(id)) {
            (Some(n), Some(Some(other))) => Some(n + u32::from(*other == sector)),
            _ => None,
        };
    }
    (Some(sector), if too_many { None } else { count })
}

/// `guided_instrument_fit(instrumentId)`: IPC.md. Thin wrapper over [`instrument_fit`].
#[tauri::command]
pub async fn guided_instrument_fit(
    instrument_id: String,
    state: State<'_, AppState>,
) -> Result<InstrumentFit, AppError> {
    let (mode, session) = (state.mode.clone(), state.session.clone());
    instrument_fit(
        &FitDeps {
            api: state.api.clone(),
            db: &state.db,
            broad_funds: &state.broad_funds,
            planner: &state.guided_plans,
            basis: &move || {
                // The epoch first: a change in between makes the two reads differ.
                let (_, epoch) = mode.money_and_epoch();
                let (mode, money) = mode.current();
                FitBasis {
                    mode,
                    money,
                    epoch,
                    account_id: session.selected_account_id(),
                }
            },
            now: Utc::now(),
        },
        &instrument_id,
    )
    .await
}

#[cfg(test)]
#[path = "guided/fit_tests.rs"]
mod fit_tests;

#[cfg(test)]
mod tests;
