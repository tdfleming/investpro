//! `coach_proposal_to_drafts` (SAFETY.md N-10, C-4; IPC.md `commands/coach.rs`): a coach
//! rebalance → order drafts for one batch preview. It lives outside `coach/`, which may not
//! name the gate; everything here only reads.
//!
//! The account, its open orders, the prices and the instruments are read again. Each order
//! becomes the draft `guided_plan_order` would make (a LIMIT order at the protected price),
//! with the same facts, and is added when
//! - it moves the mix (holdings and open orders) toward the accepted plan, stays inside its
//!   limit for one company, buys only what is held or a broad fund, and its instrument has no
//!   open order,
//! - the field checks pass and
//! - the Guided rules (`guided::rules::check`) pass for it together with every draft added
//!   before it.
//!
//! The rest comes back in `notAdded` with the reason. A preview of the drafts checks the plan
//! part again ([`preview_seeds`]), and the Guided rules too, from fresh data.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde::Serialize;
use tauri::State;

use super::guided::{
    GUIDED_ONLY_MESSAGE, GuidedAmount, GuidedOrderRequest, GuidedPlanner, PlanContext, PlanDeps,
    PlanPortfolio, PlanRuleInputs, build_plan, fact_limits, portfolio_of, snapshots_for,
};
use crate::checked;
use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{Instrument, MarketDataSnapshot, OrderType, SecurityType, Side};
use crate::coach::chat::Chats;
use crate::coach::proposals::{self, ProposedOrder, instrument_name};
use crate::coach::routes::rebalance::MSG_NO_PLAN;
use crate::commands::accounts::new_york_date;
use crate::commands::market::fetch_instrument;
use crate::error::{AppError, ErrorKind};
use crate::guided::facts::PretradeFact;
use crate::guided::health::{is_core, is_unclassified};
use crate::guided::journal::{TradeReason, TradeSeed};
use crate::guided::plan::{self, PlanNumbers, PlanVersion};
use crate::guided::rules::{
    self, GuidedRefusal, HoldingFacts, OpenOrderFacts, RuleContext, RuleDraft, RuleLimits,
    RuleQuote,
};
use crate::learn::{BroadFundEntry, BroadFundList};
use crate::mode::{Mode, Money};
use crate::orders::OrderDraft;
use crate::orders::validate::{ValidationContext, looks_like_osi, validate_fields};
use crate::safety::guided::recent_holidays;
use crate::state::AppState;

pub const MSG_WRONG_WAY: &str = "This trade wouldn't bring you closer to your plan.";
pub const MSG_FUNDS_UNKNOWN: &str =
    "Couldn't check which of your holdings are broad funds. Try again.";

/// An order for an instrument that already has one may double it (M1).
pub fn msg_open_order(symbol: &str) -> String {
    format!("You already have an open order for {symbol}. Wait until it fills, or cancel it first.")
}

/// L1: a rebalance buys more of what is held, or a broad fund.
pub fn msg_not_held(symbol: &str) -> String {
    format!(
        "You don't own {symbol}, and it isn't on the broad-fund list. A rebalance only buys those."
    )
}

const MSG_OPEN_ORDER_UNKNOWN: &str =
    "Couldn't tell which instrument one of your open orders is for. Try again.";

fn msg_open_order_price(symbol: &str) -> String {
    format!("Couldn't value your open order for {symbol}. Try again.")
}

/// IPC.md `ProposalDrafts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalDrafts {
    pub drafts: Vec<OrderDraft>,
    pub not_added: Vec<NotAdded>,
    /// By draft id: the facts the journal will record, as for a Guided trade.
    pub facts: BTreeMap<String, Vec<PretradeFact>>,
    /// By draft id: ClearStreet's name of the instrument.
    pub names: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NotAdded {
    pub symbol: String,
    pub message: String,
}

#[tauri::command]
pub async fn coach_proposal_to_drafts(
    proposal_id: String,
    state: State<'_, AppState>,
) -> Result<ProposalDrafts, AppError> {
    proposal_to_drafts(&plan_deps(&state), &state.coach_answers.chats, &proposal_id).await
}

/// The reads of the current mode, money and account.
pub fn plan_deps(state: &AppState) -> PlanDeps<'_> {
    PlanDeps {
        api: state.api.clone(),
        db: &state.db,
        broad_funds: &state.broad_funds,
        planner: &state.guided_plans,
        mode: state.mode.current(),
        account: crate::commands::live::selected_account(&state.session),
        now: Utc::now(),
    }
}

/// The journal part of a preview (`guidedPlanId`): a coach rebalance's, or a trade plan's.
pub fn journal_seeds(
    planner: &GuidedPlanner,
    chats: &Chats,
    id: &str,
    money: Money,
    account_id: Option<i64>,
    drafts: &[OrderDraft],
    now: DateTime<Utc>,
) -> Result<Vec<TradeSeed>, AppError> {
    if proposals::is_proposal_id(id) {
        chats.proposal_seeds(id, money, account_id, drafts, now)
    } else {
        Ok(vec![planner.seed_for(id, money, account_id, drafts, now)?])
    }
}

/// [`journal_seeds`] for `preview_batch` and `paper_preview`, with the money and account of
/// `deps`. A rebalance's drafts are held to the plan again, from fresh reads: an order may
/// have been placed since they were made. A trade plan's id reads nothing.
pub async fn preview_seeds(
    deps: &PlanDeps<'_>,
    chats: &Chats,
    id: &str,
    drafts: &[OrderDraft],
) -> Result<Vec<TradeSeed>, AppError> {
    let money = deps.mode.1;
    let account_id = match money {
        Money::Real => deps.account.map(|a| a.id),
        Money::Practice => None,
    };
    let seeds = journal_seeds(deps.planner, chats, id, money, account_id, drafts, deps.now)?;
    if proposals::is_proposal_id(id) {
        recheck(deps, &seeds).await?;
    }
    Ok(seeds)
}

/// What both steps read: the accepted plan, the broad funds and the holdings, fresh.
struct Reads {
    accepted: PlanVersion,
    numbers: PlanNumbers,
    funds: BroadFundList,
    portfolio: PlanPortfolio,
}

async fn read_all(deps: &PlanDeps<'_>) -> Result<Reads, AppError> {
    let db = deps.db.clone();
    let accepted = tokio::task::spawn_blocking(move || plan::get_plans(&db))
        .await
        .map_err(AppError::from)??
        .accepted
        .ok_or_else(|| AppError::blocked(MSG_NO_PLAN))?;
    let numbers = PlanNumbers::from_plan(&accepted.plan)?;
    let funds = deps.broad_funds.list_with_status(deps.api.as_ref()).await?;
    // A planner of its own: the app's keeps reads for a few seconds.
    let fresh = GuidedPlanner::new();
    let portfolio = portfolio_of(&PlanDeps {
        planner: &fresh,
        api: deps.api.clone(),
        ..*deps
    })
    .await?;
    Ok(Reads {
        accepted,
        numbers,
        funds,
        portfolio,
    })
}

/// Refuses when a holding, or one of `symbols`, may be a broad fund whose id isn't known.
fn require_known_funds(r: &Reads, symbols: &[&str]) -> Result<(), AppError> {
    let funds = &r.funds;
    let unknown_position = |p| is_unclassified(p, &funds.entries, funds.complete);
    let unknown_symbol = |s: &&str| {
        let mut entries = funds.entries.iter();
        !funds.complete && entries.any(|f| f.symbol == *s && f.instrument_id.is_none())
    };
    if r.portfolio.positions.iter().any(unknown_position) || symbols.iter().any(unknown_symbol) {
        return Err(AppError::blocked(MSG_FUNDS_UNKNOWN));
    }
    Ok(())
}

/// Snapshots of `ids` and of every open order that has no limit price.
async fn snapshots(
    api: &dyn ClearStreetApi,
    p: &PlanPortfolio,
    mut ids: Vec<String>,
) -> Result<Vec<MarketDataSnapshot>, AppError> {
    let unpriced = p.open_orders.iter();
    let unpriced =
        unpriced.filter(|o| o.limit_price.is_none() || o.order_type == OrderType::Market);
    ids.extend(unpriced.filter_map(|o| o.instrument_id.clone()));
    snapshots_for(api, p, ids).await
}

/// The plan part of a preview of a rebalance's drafts. Sells first, as when they were made.
async fn recheck(deps: &PlanDeps<'_>, seeds: &[TradeSeed]) -> Result<(), AppError> {
    let reads = read_all(deps).await?;
    let symbols: Vec<&str> = seeds.iter().map(|s| s.symbol.as_str()).collect();
    require_known_funds(&reads, &symbols)?;
    let ids = seeds.iter().map(|s| s.instrument_id.clone()).collect();
    let snaps = snapshots(deps.api.as_ref(), &reads.portfolio, ids).await?;
    let mut check = PlanCheck::new(
        &reads.portfolio,
        reads.numbers,
        &reads.funds.entries,
        &snaps,
    )?;
    let mut ordered: Vec<&TradeSeed> = seeds.iter().collect();
    ordered.sort_by_key(|s| s.side != Side::Sell);
    for seed in ordered {
        let limit = seed
            .draft
            .limit_price
            .as_deref()
            .and_then(|p| p.parse().ok());
        let limit: Decimal =
            limit.ok_or_else(|| AppError::bug("a rebalance draft without a price"))?;
        let quantity: Decimal = seed
            .draft
            .quantity
            .parse()
            .map_err(|_| AppError::bug("a rebalance draft without a quantity"))?;
        let amount = checked::mul(quantity, limit)?;
        check
            .add(&seed.instrument_id, &seed.symbol, seed.side, amount)
            .map_err(|e| match e.message.as_str() {
                MSG_WRONG_WAY => AppError::blocked(format!("{}: {MSG_WRONG_WAY}", seed.symbol)),
                _ => e,
            })?;
    }
    Ok(())
}

/// Service behind `coach_proposal_to_drafts`.
pub async fn proposal_to_drafts(
    deps: &PlanDeps<'_>,
    chats: &Chats,
    proposal_id: &str,
) -> Result<ProposalDrafts, AppError> {
    let (mode, money) = deps.mode;
    if mode != Mode::Guided {
        return Err(AppError::blocked(GUIDED_ONLY_MESSAGE));
    }
    let now = deps.now;
    let (basis, orders) = chats.proposed_orders(proposal_id, now)?;
    let account_matches = deps.account.is_some_and(|a| a.id == basis.account_id);
    if money != basis.money || !account_matches {
        return Err(proposals::expired());
    }
    let api = deps.api.as_ref();

    let reads = read_all(deps).await?;
    let symbols: Vec<&str> = orders.iter().map(|o| o.symbol.as_str()).collect();
    require_known_funds(&reads, &symbols)?;
    let portfolio = &reads.portfolio;

    let mut instruments = Vec::with_capacity(orders.len());
    let mut earnings = Vec::with_capacity(orders.len());
    for order in &orders {
        let instrument = fetch_instrument(api, &order.instrument_id).await?;
        // The symbol the user saw on the card.
        if instrument.id != order.instrument_id || instrument.symbol != order.symbol {
            return Err(proposals::unsupported());
        }
        earnings.push(deps.planner.earnings_facts(api, &instrument.id, now).await);
        instruments.push(instrument);
    }
    let ids = instruments.iter().map(|i| i.id.clone()).collect();
    let snaps = snapshots(api, portfolio, ids).await?;
    let today = new_york_date(now);
    let (holidays, holidays_unknown) = if portfolio.day_trade_limit_applies {
        let read = recent_holidays(api, deps.planner.calendar(), today).await;
        (read.clone().unwrap_or_default(), read.is_none())
    } else {
        (Vec::new(), false)
    };
    let day_trade_window = match &portfolio.trades {
        Some(_) => deps.planner.day_trade_window(api, today).await,
        None => Vec::new(),
    };

    let mut batch = Batch {
        now,
        portfolio: portfolio.clone(),
        numbers: reads.numbers,
        rules: PlanRuleInputs {
            money,
            market: None,
            limits: RuleLimits::from_plan(Some(&reads.accepted.plan))?,
            holidays: &holidays,
            holidays_unknown,
        },
        core_funds: &reads.funds.entries,
        snapshots: &snaps,
        day_trade_window: &day_trade_window,
        check: PlanCheck::new(portfolio, reads.numbers, &reads.funds.entries, &snaps)?,
        added: Vec::new(),
    };
    let mut out = ProposalDrafts {
        drafts: Vec::new(),
        not_added: Vec::new(),
        facts: BTreeMap::new(),
        names: BTreeMap::new(),
    };
    let mut seeds: Vec<TradeSeed> = Vec::new();
    for ((order, instrument), (dates, window_end)) in orders.iter().zip(&instruments).zip(&earnings)
    {
        match batch.add(order, instrument, dates, *window_end) {
            Ok(mut seed) => {
                seed.plan_id = proposal_id.to_owned();
                seed.plan_version = Some(reads.accepted.version);
                let id = seed.draft.draft_id.clone();
                out.facts.insert(id.clone(), seed.facts.clone());
                out.names.insert(id, instrument_name(instrument));
                out.drafts.push(seed.draft.clone());
                seeds.push(seed);
            }
            Err(e) if matches!(e.kind, ErrorKind::Blocked | ErrorKind::Validation) => {
                out.not_added.push(NotAdded {
                    symbol: order.symbol.clone(),
                    message: first_detail(e),
                });
            }
            Err(e) => return Err(e),
        }
    }
    // Refused when the money, account or mode changed during the reads, or when the
    // suggestion was sent meanwhile.
    chats.set_proposal_drafts(proposal_id, seeds, now)?;
    Ok(out)
}

/// The text of the field that is wrong, for errors whose message only says that one is.
fn first_detail(e: AppError) -> String {
    let detail = e.details.and_then(|d| d.into_values().next());
    detail.unwrap_or(e.message)
}

/// Where the portfolio stands, in market value, as the drafts add up.
#[derive(Debug, Clone)]
struct Mix {
    value: Decimal,
    core: Decimal,
    companies: Decimal,
    /// By instrument id.
    held: HashMap<String, Decimal>,
}

impl Mix {
    fn change(&mut self, id: &str, core: bool, by: Decimal) -> Result<(), AppError> {
        let part = if core {
            &mut self.core
        } else {
            &mut self.companies
        };
        *part = checked::add(*part, by)?;
        let held = self.held.entry(id.to_owned()).or_default();
        *held = checked::add(*held, by)?;
        Ok(())
    }

    fn percent(&self, amount: Decimal) -> Result<Decimal, AppError> {
        checked::mul(checked::div(amount, self.value)?, dec!(100))
    }
}

/// The plan part of a rebalance: what [`PlanCheck::add`] lets through moves the mix toward
/// the plan.
struct PlanCheck<'a> {
    numbers: PlanNumbers,
    core_funds: &'a [BroadFundEntry],
    portfolio: &'a PlanPortfolio,
    mix: Mix,
}

impl<'a> PlanCheck<'a> {
    /// The same split as plan health: every position that isn't a core fund or cash counts
    /// as a company. Open orders count as if they had filled: every BUY, and the LIMIT and
    /// MARKET SELLs (a stop may never trigger, so it isn't counted as money already out).
    fn new(
        p: &'a PlanPortfolio,
        numbers: PlanNumbers,
        core_funds: &'a [BroadFundEntry],
        snapshots: &[MarketDataSnapshot],
    ) -> Result<Self, AppError> {
        let value = p
            .equity
            .filter(|e| *e > Decimal::ZERO)
            .ok_or_else(|| AppError::blocked(rules::MSG_PORTFOLIO_UNKNOWN))?;
        let mut mix = Mix {
            value,
            core: Decimal::ZERO,
            companies: Decimal::ZERO,
            held: HashMap::new(),
        };
        for pos in &p.positions {
            if pos.instrument_type == SecurityType::Cash {
                continue;
            }
            mix.change(
                &pos.instrument_id,
                is_core(pos, core_funds),
                pos.market_value,
            )?;
        }
        let mut check = Self {
            numbers,
            core_funds,
            portfolio: p,
            mix,
        };
        for o in &p.open_orders {
            if o.instrument_id.is_none() && o.symbol.is_empty() {
                return Err(AppError::blocked(MSG_OPEN_ORDER_UNKNOWN));
            }
            let counted =
                o.side == Side::Buy || matches!(o.order_type, OrderType::Limit | OrderType::Market);
            if !counted {
                continue;
            }
            let last = || {
                let id = o.instrument_id.as_deref()?;
                let s = snapshots.iter().find(|s| s.instrument_id == id)?;
                crate::alerts::snapshot_price(s).filter(|p| *p > Decimal::ZERO)
            };
            let price = match o.order_type {
                OrderType::Market => last(),
                _ => o.limit_price.or_else(last),
            }
            .ok_or_else(|| AppError::blocked(msg_open_order_price(&o.symbol)))?;
            let size = if looks_like_osi(&o.symbol) {
                dec!(100)
            } else {
                Decimal::ONE
            };
            let amount = checked::mul(checked::mul(o.leaves_quantity, price)?, size)?;
            let by = if o.side == Side::Buy { amount } else { -amount };
            let id = o.instrument_id.clone().unwrap_or_else(|| o.symbol.clone());
            let core = check.is_core(&id, &o.symbol);
            check.mix.change(&id, core, by)?;
        }
        Ok(check)
    }

    /// SAFETY.md §9.1: on the broad-fund list by exact symbol **and** resolved id.
    fn is_core(&self, id: &str, symbol: &str) -> bool {
        self.core_funds
            .iter()
            .any(|f| f.symbol == symbol && f.instrument_id.as_deref() == Some(id))
    }

    fn has_open_order(&self, id: &str, symbol: &str) -> bool {
        let is_for = |o: &&OpenOrderFacts| match &o.instrument_id {
            Some(own) => own == id,
            None => o.symbol == symbol,
        };
        self.portfolio.open_orders.iter().any(|o| is_for(&o))
    }

    fn holds(&self, id: &str) -> bool {
        let p = self.portfolio.positions.iter();
        p.filter(|p| p.instrument_id == id)
            .any(|p| p.quantity > Decimal::ZERO)
    }

    /// Adds an order of `amount` (quantity × limit price). A rebalance only moves toward the
    /// plan: its part of the mix (broad funds or companies) must end nearer to its target, or
    /// a company above the plan's limit for one company must shrink. A buy never takes a
    /// company above that limit, although the Guided rules would allow it with an extra
    /// confirmation.
    fn add(&mut self, id: &str, symbol: &str, side: Side, amount: Decimal) -> Result<(), AppError> {
        if self.has_open_order(id, symbol) {
            return Err(AppError::blocked(msg_open_order(symbol)));
        }
        let core = self.is_core(id, symbol);
        let buy = side == Side::Buy;
        if buy && !core && !self.holds(id) {
            return Err(AppError::blocked(msg_not_held(symbol)));
        }
        let limit = self.numbers.position_limit_pct;
        let target = if core {
            self.numbers.core_pct
        } else {
            self.numbers.companies_pct
        };
        let mut after = self.mix.clone();
        after.change(id, core, if buy { amount } else { -amount })?;
        let gap = |m: &Mix| {
            let part = if core { m.core } else { m.companies };
            Ok::<_, AppError>((m.percent(part)? - target).abs())
        };
        let weight = |m: &Mix| m.percent(m.held.get(id).copied().unwrap_or_default());
        if !core && buy && weight(&after)? > limit {
            return Err(AppError::blocked(format!(
                "This would put {symbol} above your limit of {}% for one company.",
                limit.normalize()
            )));
        }
        let trims_too_large = !core && !buy && weight(&self.mix)? > limit;
        if gap(&after)? >= gap(&self.mix)? && !trims_too_large {
            return Err(AppError::blocked(MSG_WRONG_WAY));
        }
        self.mix = after;
        Ok(())
    }
}

struct Batch<'a> {
    now: DateTime<Utc>,
    /// The holdings, with the buys added so far as open buys (the cash in the facts).
    portfolio: PlanPortfolio,
    numbers: PlanNumbers,
    rules: PlanRuleInputs<'a>,
    core_funds: &'a [BroadFundEntry],
    snapshots: &'a [MarketDataSnapshot],
    day_trade_window: &'a [chrono::NaiveDate],
    check: PlanCheck<'a>,
    added: Vec<(OrderDraft, &'a Instrument)>,
}

impl<'a> Batch<'a> {
    /// The order's draft with what the journal will say about it. `blocked` or `validation`
    /// when it can't be part of the batch.
    fn add(
        &mut self,
        order: &ProposedOrder,
        instrument: &'a Instrument,
        earnings: &[chrono::NaiveDate],
        earnings_window_end: Option<chrono::NaiveDate>,
    ) -> Result<TradeSeed, AppError> {
        let request = GuidedOrderRequest {
            instrument_id: order.instrument_id.clone(),
            side: order.side,
            amount: GuidedAmount {
                quantity: Some(order.quantity.to_string()),
                ..Default::default()
            },
            order_type: None,
            limit_price: None,
            time_in_force: None,
            reason: TradeReason::Rebalancing,
            reason_note: None,
        };
        let plan = build_plan(
            &request,
            &PlanContext {
                now: self.now,
                instrument,
                snapshots: self.snapshots,
                portfolio: &self.portfolio,
                limits: fact_limits(Some(self.numbers))?,
                core_funds: self.core_funds,
                earnings,
                earnings_window_end,
                day_trade_window: self.day_trade_window,
                rules: self.rules,
            },
            String::new(),
        )?;
        let draft = plan.draft;

        let fields = validate_fields(
            &draft,
            &ValidationContext {
                instrument: Some(instrument),
                now: self.now,
            },
        );
        if !fields.is_empty() {
            return Err(AppError::validation(fields));
        }
        self.check_rules(&draft, instrument)?;

        // After the rules: theirs is the better reason for, say, an option.
        let limit: Decimal = plan
            .limit_price
            .parse()
            .map_err(|_| AppError::bug("a limit price that isn't a number"))?;
        let amount = checked::mul(order.quantity, limit)?;
        self.check
            .add(&instrument.id, &instrument.symbol, order.side, amount)?;

        // The next order's facts see this one, like the cash rule does.
        if order.side == Side::Buy {
            let p = &mut self.portfolio;
            p.open_buys
                .push((instrument.id.clone(), order.quantity, Some(limit)));
            if self.check.is_core(&instrument.id, &instrument.symbol) {
                p.batch_core = checked::add(p.batch_core, amount)?;
            }
        }
        self.added.push((draft.clone(), instrument));
        Ok(TradeSeed {
            plan_id: String::new(),
            money: self.rules.money,
            instrument_id: instrument.id.clone(),
            symbol: instrument.symbol.clone(),
            side: order.side,
            reason: TradeReason::Rebalancing,
            reason_note: None,
            facts: plan.facts,
            price_at_time: plan.price,
            quantity: plan.quantity,
            estimated_amount: plan.estimated_amount,
            plan_version: None,
            coach_summary: Arc::default(),
            sent: Default::default(),
            draft,
        })
    }

    /// N-1…N-7 on every draft so far and this one.
    fn check_rules(&self, draft: &OrderDraft, instrument: &Instrument) -> Result<(), AppError> {
        let p = self.check.portfolio;
        let holdings = HoldingFacts::from_positions(&p.positions)?;
        let quotes: HashMap<String, RuleQuote> = self
            .snapshots
            .iter()
            .map(|s| (s.instrument_id.clone(), RuleQuote::from_snapshot(s)))
            .collect();
        let ctx = RuleContext {
            now: self.now,
            money: self.rules.money,
            market: self.rules.market,
            portfolio_value: Some(self.check.mix.value),
            settled_cash: Some(p.cash),
            account: p.account,
            limits: self.rules.limits,
            core_funds: self.core_funds,
            holdings: &holdings,
            open_orders: &p.open_orders,
            quotes: &quotes,
            executions: p.executions.as_deref(),
            holidays: self.rules.holidays,
            holidays_unknown: self.rules.holidays_unknown,
        };
        let mut drafts: Vec<RuleDraft<'_>> = self
            .added
            .iter()
            .map(|(draft, instrument)| RuleDraft { draft, instrument })
            .collect();
        drafts.push(RuleDraft { draft, instrument });
        rules::check(&ctx, &drafts)
            .map(|_| ())
            .map_err(GuidedRefusal::into_error)
    }
}

#[cfg(test)]
#[path = "rebalance_tests.rs"]
mod tests;
