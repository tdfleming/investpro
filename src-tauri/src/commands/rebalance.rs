//! `coach_proposal_to_drafts` (SAFETY.md N-10, C-4; IPC.md `commands/coach.rs`): a coach
//! rebalance → order drafts for one batch preview. It lives outside `coach/`, which may not
//! name the gate; everything here only reads.
//!
//! The account, the prices and the instruments are read again. Each order becomes the draft
//! `guided_plan_order` would make (a LIMIT order at the protected price), and is added when
//! - it moves the mix toward the accepted plan and stays inside its limit for one company,
//! - the field checks pass and
//! - the Guided rules (`guided::rules::check`) pass for it together with every draft added
//!   before it.
//!
//! The rest comes back in `notAdded` with the reason. This is for the user's benefit: the
//! preview checks the batch again from fresh data, and nothing here replaces that.

use std::collections::HashMap;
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
use crate::clearstreet::models::{Instrument, MarketDataSnapshot, SecurityType, Side};
use crate::coach::chat::Chats;
use crate::coach::proposals::{self, ProposedOrder};
use crate::coach::routes::rebalance::MSG_NO_PLAN;
use crate::commands::accounts::new_york_date;
use crate::commands::market::fetch_instrument;
use crate::error::{AppError, ErrorKind};
use crate::guided::health::{is_core, is_unclassified};
use crate::guided::journal::{TradeReason, TradeSeed};
use crate::guided::plan::{self, PlanNumbers};
use crate::guided::rules::{
    self, GuidedRefusal, HoldingFacts, RuleContext, RuleDraft, RuleLimits, RuleQuote,
    is_core_instrument,
};
use crate::learn::BroadFundEntry;
use crate::mode::{Mode, Money};
use crate::orders::OrderDraft;
use crate::orders::validate::{ValidationContext, validate_fields};
use crate::safety::guided::recent_holidays;
use crate::state::AppState;

pub const MSG_WRONG_WAY: &str = "This trade wouldn't bring you closer to your plan.";
pub const MSG_FUNDS_UNKNOWN: &str =
    "Couldn't check which of your holdings are broad funds. Try again.";

/// IPC.md `ProposalDrafts`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProposalDrafts {
    pub drafts: Vec<OrderDraft>,
    pub not_added: Vec<NotAdded>,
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
    proposal_to_drafts(
        &PlanDeps {
            api: state.api.clone(),
            db: &state.db,
            broad_funds: &state.broad_funds,
            planner: &state.guided_plans,
            mode: state.mode.current(),
            account: crate::commands::live::selected_account(&state.session),
            now: Utc::now(),
        },
        &state.coach_answers.chats,
        &proposal_id,
    )
    .await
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

    let db = deps.db.clone();
    let accepted = tokio::task::spawn_blocking(move || plan::get_plans(&db))
        .await
        .map_err(AppError::from)??
        .accepted
        .ok_or_else(|| AppError::blocked(MSG_NO_PLAN))?;
    let numbers = PlanNumbers::from_plan(&accepted.plan)?;
    let funds = deps.broad_funds.list_with_status(api).await?;

    // A planner of its own: the app's keeps reads for a few seconds.
    let fresh = GuidedPlanner::new();
    let portfolio = portfolio_of(&PlanDeps {
        planner: &fresh,
        api: deps.api.clone(),
        ..*deps
    })
    .await?;
    let unknown_position = |p| is_unclassified(p, &funds.entries, funds.complete);
    let unknown_order = |o: &ProposedOrder| {
        let mut entries = funds.entries.iter();
        !funds.complete && entries.any(|f| f.symbol == o.symbol && f.instrument_id.is_none())
    };
    if portfolio.positions.iter().any(unknown_position) || orders.iter().any(unknown_order) {
        return Err(AppError::blocked(MSG_FUNDS_UNKNOWN));
    }

    let mut instruments = Vec::with_capacity(orders.len());
    for order in &orders {
        let instrument = fetch_instrument(api, &order.instrument_id).await?;
        // The symbol the user saw on the card.
        if instrument.id != order.instrument_id || instrument.symbol != order.symbol {
            return Err(proposals::unsupported());
        }
        instruments.push(instrument);
    }
    let ids = instruments.iter().map(|i| i.id.clone()).collect();
    let snapshots = snapshots_for(api, &portfolio, ids).await?;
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
        portfolio: &portfolio,
        numbers,
        rules: PlanRuleInputs {
            money,
            market: None,
            limits: RuleLimits::from_plan(Some(&accepted.plan))?,
            holidays: &holidays,
            holidays_unknown,
        },
        core_funds: &funds.entries,
        snapshots: &snapshots,
        day_trade_window: &day_trade_window,
        mix: Mix::of(&portfolio, &funds.entries)?,
        added: Vec::new(),
    };
    let mut seeds: Vec<TradeSeed> = Vec::new();
    let mut not_added = Vec::new();
    for (order, instrument) in orders.iter().zip(&instruments) {
        match batch.add(order, instrument) {
            Ok(mut seed) => {
                seed.plan_id = proposal_id.to_owned();
                seed.plan_version = Some(accepted.version);
                seeds.push(seed);
            }
            Err(e) if matches!(e.kind, ErrorKind::Blocked | ErrorKind::Validation) => {
                not_added.push(NotAdded {
                    symbol: order.symbol.clone(),
                    message: first_detail(e),
                });
            }
            Err(e) => return Err(e),
        }
    }
    let drafts = seeds.iter().map(|s| s.draft.clone()).collect();
    // Refused when the money, account or mode changed during the reads.
    chats.set_proposal_drafts(proposal_id, seeds, now)?;
    Ok(ProposalDrafts { drafts, not_added })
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
    /// The same split as plan health: every position that isn't a core fund or cash counts
    /// as a company.
    fn of(p: &PlanPortfolio, core_funds: &[BroadFundEntry]) -> Result<Self, AppError> {
        let value = p
            .equity
            .filter(|e| *e > Decimal::ZERO)
            .ok_or_else(|| AppError::blocked(rules::MSG_PORTFOLIO_UNKNOWN))?;
        let mut mix = Self {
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
        Ok(mix)
    }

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

struct Batch<'a> {
    now: DateTime<Utc>,
    portfolio: &'a PlanPortfolio,
    numbers: PlanNumbers,
    rules: PlanRuleInputs<'a>,
    core_funds: &'a [BroadFundEntry],
    snapshots: &'a [MarketDataSnapshot],
    day_trade_window: &'a [chrono::NaiveDate],
    mix: Mix,
    added: Vec<(OrderDraft, &'a Instrument)>,
}

impl<'a> Batch<'a> {
    /// The order's draft with what the journal will say about it. `blocked` or `validation`
    /// when it can't be part of the batch.
    fn add(
        &mut self,
        order: &ProposedOrder,
        instrument: &'a Instrument,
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
                portfolio: self.portfolio,
                limits: fact_limits(Some(self.numbers))?,
                core_funds: self.core_funds,
                earnings: &[],
                earnings_window_end: None,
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
        let amount: Decimal = checked::mul(
            order.quantity,
            plan.limit_price
                .parse()
                .map_err(|_| AppError::bug("a limit price that isn't a number"))?,
        )?;
        self.check_plan(order, instrument, amount)?;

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
            draft,
        })
    }

    /// N-1…N-7 on every draft so far and this one.
    fn check_rules(&self, draft: &OrderDraft, instrument: &Instrument) -> Result<(), AppError> {
        let holdings = HoldingFacts::from_positions(&self.portfolio.positions)?;
        let quotes: HashMap<String, RuleQuote> = self
            .snapshots
            .iter()
            .map(|s| (s.instrument_id.clone(), RuleQuote::from_snapshot(s)))
            .collect();
        let ctx = RuleContext {
            now: self.now,
            money: self.rules.money,
            market: self.rules.market,
            portfolio_value: Some(self.mix.value),
            settled_cash: Some(self.portfolio.cash),
            account: self.portfolio.account,
            limits: self.rules.limits,
            core_funds: self.core_funds,
            holdings: &holdings,
            open_orders: &self.portfolio.open_orders,
            quotes: &quotes,
            executions: self.portfolio.executions.as_deref(),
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

    /// A rebalance only moves toward the plan: its part of the mix (broad funds or
    /// companies) must end nearer to its target, or a company above the plan's limit for one
    /// company must shrink. A buy never takes a company above that limit, although the
    /// Guided rules would allow it with an extra confirmation.
    fn check_plan(
        &mut self,
        order: &ProposedOrder,
        instrument: &Instrument,
        amount: Decimal,
    ) -> Result<(), AppError> {
        let core = is_core_instrument(instrument, self.core_funds);
        let buy = order.side == Side::Buy;
        let limit = self.numbers.position_limit_pct;
        let target = if core {
            self.numbers.core_pct
        } else {
            self.numbers.companies_pct
        };
        let mut after = self.mix.clone();
        after.change(&instrument.id, core, if buy { amount } else { -amount })?;
        let gap = |m: &Mix| {
            let part = if core { m.core } else { m.companies };
            Ok::<_, AppError>((m.percent(part)? - target).abs())
        };
        let weight = |m: &Mix| m.percent(m.held.get(&instrument.id).copied().unwrap_or_default());
        if !core && buy && weight(&after)? > limit {
            return Err(AppError::blocked(format!(
                "This would put {} above your limit of {}% for one company.",
                instrument.symbol,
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

#[cfg(test)]
#[path = "rebalance_tests.rs"]
mod tests;
