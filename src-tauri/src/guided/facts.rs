//! Pre-trade facts (SAFETY.md §9.2 "Pre-trade facts", N3-03).
//!
//! Rust computes the coach check's facts itself, so they show even with the coach off
//! (C-6); the model only explains them. They are **informational**: the N-rules
//! (`guided::rules`) decide what is blocked. A fact's `level` mirrors what the rule would
//! say (e.g. `over_limit` is `block` above the hard ceiling) so the UI can draw the right
//! icon, but nothing here stops an order.
//!
//! [`compute`] is a pure function of [`FactsInput`]; `commands/guided.rs` gathers the
//! inputs (fresh snapshot, instrument events, positions, executions, trading calendar).
//! Kinds, in the order they are listed:
//!
//! - `fits_plan` / `over_limit` / `core_over_target` (the N-5 numbers): for a BUY of a
//!   company, `weight_after` above `hardCeilingPct` → `over_limit` `block`, above
//!   `positionLimitPct` → `over_limit` `warn`, else `fits_plan` `ok`. For a BUY of a core
//!   fund: the core sum after above `corePct + 10` → `core_over_target` `warn` (never a
//!   block), else `fits_plan`. A SELL fits the plan when the weight after is within the
//!   limit. Nothing when the portfolio value is unknown.
//! - `cash_after` (N-3): `ok`, or `block` when a BUY would leave it below zero.
//! - `cool_off` (N-6): the order is more than `coolOffOverPct` of the portfolio → `warn`.
//! - `earnings_soon`: an earnings date from today up to the 3rd trading day after today.
//! - `chasing`: a BUY on a day `change_percent ≥ +10`.
//! - `panic_sell`: a SELL at a loss (`unrealized_pnl < 0`) on a day `change_percent ≤ −5`.
//! - `wash_sale_may`: a SELL at a loss of something bought in the last 30 days, or a BUY of
//!   something sold in the last 30 days.
//! - `recent_trade`: this instrument was traded in the last 30 days (`ok`, the date).
//! - `day_trade` (N-7): the order sells something bought today or buys something sold
//!   today (New York day). `block` when the N-7 count applies and is already ≥ 3, else
//!   `warn`.
//!
//! The journal (N3-04) doesn't exist yet, so the 30-day notes use executions (real) or
//! practice fills (practice) only.

use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Duration, NaiveDate, Utc};
use rust_decimal::{Decimal, RoundingStrategy};
use rust_decimal_macros::dec;
use serde::{Deserialize, Serialize};

use crate::checked;
use crate::clearstreet::models::Side;
use crate::commands::accounts::new_york_date;
use crate::error::AppError;

/// `chasing` at or above this day move (percent).
pub const CHASING_PCT: Decimal = dec!(10);
/// `panic_sell` at or below minus this day move (percent).
pub const PANIC_DROP_PCT: Decimal = dec!(5);
/// Earnings within this many trading days.
pub const EARNINGS_TRADING_DAYS: usize = 3;
/// Wash-sale and recent-trade look-back.
pub const RECENT_DAYS: i64 = 30;
/// Core funds may go this many points over `corePct` before `core_over_target`.
pub const CORE_OVER_TARGET_POINTS: Decimal = dec!(10);
/// N-7: day trades counted over this many trading days (including today).
pub const DAY_TRADE_WINDOW: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactKind {
    FitsPlan,
    OverLimit,
    CoreOverTarget,
    CashAfter,
    EarningsSoon,
    Chasing,
    PanicSell,
    WashSaleMay,
    RecentTrade,
    DayTrade,
    CoolOff,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FactLevel {
    Ok,
    Warn,
    Block,
}

/// IPC.md `PretradeFact`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PretradeFact {
    pub kind: FactKind,
    pub level: FactLevel,
    pub figures: BTreeMap<String, String>,
}

fn fact(kind: FactKind, level: FactLevel, figures: &[(&str, String)]) -> PretradeFact {
    PretradeFact {
        kind,
        level,
        figures: figures
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect(),
    }
}

/// Percent with one decimal: "14.2", "10", "-6.1" (never "-0").
pub fn pct1(d: Decimal) -> String {
    let r = d.round_dp_with_strategy(1, RoundingStrategy::MidpointAwayFromZero);
    if r.is_zero() {
        "0".into()
    } else {
        r.normalize().to_string()
    }
}

/// Money with two decimals: "1234.50", "-3.00".
pub fn money2(d: Decimal) -> String {
    let r = d.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    let r = if r.is_zero() { Decimal::ZERO } else { r };
    format!("{r:.2}")
}

/// `part ÷ whole × 100`, checked.
pub fn pct_of(part: Decimal, whole: Decimal) -> Result<Decimal, AppError> {
    checked::mul(checked::div(part, whole)?, dec!(100))
}

/// One past fill of the account (real execution or practice fill).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TradeMark {
    pub instrument_id: String,
    pub side: Side,
    pub at: DateTime<Utc>,
}

/// The plan's numbers the facts use (defaults when no plan is accepted).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FactLimits {
    pub position_limit_pct: Decimal,
    pub hard_ceiling_pct: Decimal,
    pub cool_off_over_pct: Decimal,
    /// `targetMix.corePct` of the accepted plan; `None` without a plan.
    pub core_target_pct: Option<Decimal>,
}

/// Everything [`compute`] needs.
#[derive(Debug, Clone)]
pub struct FactsInput<'a> {
    pub now: DateTime<Utc>,
    pub side: Side,
    pub instrument_id: &'a str,
    /// On the broad-fund list (exact symbol and instrument id, SAFETY.md §9.1).
    pub is_core: bool,
    pub limits: FactLimits,
    /// Portfolio value; `None` when unknown, zero or negative.
    pub portfolio_value: Option<Decimal>,
    /// This instrument's weight after the order, percent.
    pub weight_after_pct: Option<Decimal>,
    /// Sum of all core funds after the order, percent (core BUYs).
    pub core_after_pct: Option<Decimal>,
    /// Cost (BUY) or proceeds (SELL).
    pub estimated_amount: Decimal,
    /// Cash left after the order (N-3); `None` when unknown.
    pub cash_after: Option<Decimal>,
    /// Today's move in percent ("2.5" = 2.5 %).
    pub change_pct: Option<Decimal>,
    /// The held position's unrealized P&L.
    pub unrealized_pnl: Option<Decimal>,
    /// Upcoming earnings dates of this instrument (instrument `events`).
    pub earnings: &'a [NaiveDate],
    /// The [`EARNINGS_TRADING_DAYS`]-th trading day after today (New York); `None` when
    /// not computed (no earnings date near enough to matter).
    pub earnings_window_end: Option<NaiveDate>,
    /// Fills of the account over the last [`RECENT_DAYS`] days; `None` = unreadable.
    pub trades: Option<&'a [TradeMark]>,
    /// The last [`DAY_TRADE_WINDOW`] trading days including today (New York).
    pub day_trade_window: &'a [NaiveDate],
    /// N-7 applies: a real margin account with equity under 25,000.
    pub day_trade_limit_applies: bool,
}

/// Day trades: (instrument, New York day) pairs among `days` with both a buy and a sell.
pub fn day_trade_count(trades: &[TradeMark], days: &[NaiveDate]) -> usize {
    let days: BTreeSet<NaiveDate> = days.iter().copied().collect();
    let mut buys = BTreeSet::new();
    let mut sells = BTreeSet::new();
    for t in trades {
        let d = new_york_date(t.at);
        if !days.contains(&d) {
            continue;
        }
        match t.side {
            Side::Buy => buys.insert((t.instrument_id.as_str(), d)),
            Side::Sell => sells.insert((t.instrument_id.as_str(), d)),
            Side::Other => false,
        };
    }
    buys.intersection(&sells).count()
}

/// Does this order create a day trade: a SELL of something bought today, or a BUY of
/// something sold today (New York day)?
pub fn creates_day_trade(
    side: Side,
    instrument_id: &str,
    trades: &[TradeMark],
    now: DateTime<Utc>,
) -> bool {
    let today = new_york_date(now);
    let opposite = match side {
        Side::Buy => Side::Sell,
        Side::Sell => Side::Buy,
        Side::Other => return false,
    };
    trades.iter().any(|t| {
        t.instrument_id == instrument_id && t.side == opposite && new_york_date(t.at) == today
    })
}

fn plan_fit(inp: &FactsInput<'_>, out: &mut Vec<PretradeFact>) -> Result<(), AppError> {
    if inp.portfolio_value.is_none() {
        return Ok(());
    }
    let Some(w) = inp.weight_after_pct else {
        return Ok(());
    };
    let l = &inp.limits;
    let fits = || {
        fact(
            FactKind::FitsPlan,
            FactLevel::Ok,
            &[
                ("weightPct", pct1(w)),
                ("limitPct", pct1(l.position_limit_pct)),
            ],
        )
    };
    match inp.side {
        Side::Buy if inp.is_core => {
            let over = match (inp.core_after_pct, l.core_target_pct) {
                (Some(sum), Some(target)) => {
                    let line = checked::add(target, CORE_OVER_TARGET_POINTS)?;
                    (sum > line).then_some((sum, target))
                }
                _ => None,
            };
            match over {
                Some((sum, target)) => out.push(fact(
                    FactKind::CoreOverTarget,
                    FactLevel::Warn,
                    &[("weightPct", pct1(sum)), ("targetPct", pct1(target))],
                )),
                None => out.push(fact(
                    FactKind::FitsPlan,
                    FactLevel::Ok,
                    &[("weightPct", pct1(w))],
                )),
            }
        }
        Side::Buy => {
            if w > l.hard_ceiling_pct {
                out.push(fact(
                    FactKind::OverLimit,
                    FactLevel::Block,
                    &[
                        ("weightPct", pct1(w)),
                        ("limitPct", pct1(l.position_limit_pct)),
                        ("ceilingPct", pct1(l.hard_ceiling_pct)),
                    ],
                ));
            } else if w > l.position_limit_pct {
                out.push(fact(
                    FactKind::OverLimit,
                    FactLevel::Warn,
                    &[
                        ("weightPct", pct1(w)),
                        ("limitPct", pct1(l.position_limit_pct)),
                        ("ceilingPct", pct1(l.hard_ceiling_pct)),
                    ],
                ));
            } else {
                out.push(fits());
            }
        }
        Side::Sell => {
            if inp.is_core || w <= l.position_limit_pct {
                out.push(fits());
            }
        }
        Side::Other => {}
    }
    Ok(())
}

/// The pre-trade facts for one Guided order. Pure; see the module docs for each kind.
pub fn compute(inp: &FactsInput<'_>) -> Result<Vec<PretradeFact>, AppError> {
    let mut out = Vec::new();
    let buy = inp.side == Side::Buy;
    let sell = inp.side == Side::Sell;

    plan_fit(inp, &mut out)?;

    if let Some(cash) = inp.cash_after {
        let level = if buy && cash < Decimal::ZERO {
            FactLevel::Block
        } else {
            FactLevel::Ok
        };
        out.push(fact(FactKind::CashAfter, level, &[("cash", money2(cash))]));
    }

    if let Some(value) = inp.portfolio_value {
        let p = pct_of(inp.estimated_amount, value)?;
        if p > inp.limits.cool_off_over_pct {
            out.push(fact(
                FactKind::CoolOff,
                FactLevel::Warn,
                &[("pct", pct1(p))],
            ));
        }
    }

    let today = new_york_date(inp.now);
    if let Some(end) = inp.earnings_window_end
        && let Some(d) = inp
            .earnings
            .iter()
            .copied()
            .filter(|d| *d >= today && *d <= end)
            .min()
    {
        out.push(fact(
            FactKind::EarningsSoon,
            FactLevel::Warn,
            &[("date", d.format("%Y-%m-%d").to_string())],
        ));
    }

    if let Some(change) = inp.change_pct {
        if buy && change >= CHASING_PCT {
            out.push(fact(
                FactKind::Chasing,
                FactLevel::Warn,
                &[("pct", pct1(change))],
            ));
        }
        let at_loss = inp.unrealized_pnl.is_some_and(|p| p < Decimal::ZERO);
        if sell && at_loss && change <= -PANIC_DROP_PCT {
            out.push(fact(
                FactKind::PanicSell,
                FactLevel::Warn,
                &[("pct", pct1(change.abs()))],
            ));
        }
    }

    if let Some(trades) = inp.trades {
        let since = inp.now - Duration::days(RECENT_DAYS);
        let recent: Vec<&TradeMark> = trades
            .iter()
            .filter(|t| t.instrument_id == inp.instrument_id && t.at >= since && t.at <= inp.now)
            .collect();
        let at_loss = inp.unrealized_pnl.is_some_and(|p| p < Decimal::ZERO);
        let wash_side = match inp.side {
            Side::Sell if at_loss => Some(Side::Buy),
            Side::Buy => Some(Side::Sell),
            _ => None,
        };
        if let Some(ws) = wash_side
            && let Some(t) = recent.iter().filter(|t| t.side == ws).max_by_key(|t| t.at)
        {
            out.push(fact(
                FactKind::WashSaleMay,
                FactLevel::Warn,
                &[("date", new_york_date(t.at).format("%Y-%m-%d").to_string())],
            ));
        }
        if let Some(t) = recent.iter().max_by_key(|t| t.at) {
            out.push(fact(
                FactKind::RecentTrade,
                FactLevel::Ok,
                &[("date", new_york_date(t.at).format("%Y-%m-%d").to_string())],
            ));
        }
        if creates_day_trade(inp.side, inp.instrument_id, trades, inp.now) {
            let count = day_trade_count(trades, inp.day_trade_window);
            let level = if inp.day_trade_limit_applies && count >= 3 {
                FactLevel::Block
            } else {
                FactLevel::Warn
            };
            out.push(fact(
                FactKind::DayTrade,
                level,
                &[("count", count.to_string())],
            ));
        }
    }

    Ok(out)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;

    const ID: &str = "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b";
    const OTHER: &str = "1f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5c";

    /// Wednesday 2026-12-09 15:00 UTC = 10:00 New York.
    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 9, 15, 0, 0)
            .single()
            .expect("time")
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("date")
    }

    fn limits() -> FactLimits {
        FactLimits {
            position_limit_pct: dec!(10),
            hard_ceiling_pct: dec!(35),
            cool_off_over_pct: dec!(20),
            core_target_pct: Some(dec!(60)),
        }
    }

    fn base(side: Side) -> FactsInput<'static> {
        FactsInput {
            now: now(),
            side,
            instrument_id: ID,
            is_core: false,
            limits: limits(),
            portfolio_value: Some(dec!(10000)),
            weight_after_pct: Some(dec!(5)),
            core_after_pct: None,
            estimated_amount: dec!(500),
            cash_after: Some(dec!(1000)),
            change_pct: Some(dec!(0)),
            unrealized_pnl: None,
            earnings: &[],
            earnings_window_end: None,
            trades: Some(&[]),
            day_trade_window: &[],
            day_trade_limit_applies: false,
        }
    }

    fn kinds(f: &[PretradeFact]) -> Vec<FactKind> {
        f.iter().map(|f| f.kind).collect()
    }

    fn find(f: &[PretradeFact], k: FactKind) -> Option<&PretradeFact> {
        f.iter().find(|x| x.kind == k)
    }

    fn mark(id: &str, side: Side, at: DateTime<Utc>) -> TradeMark {
        TradeMark {
            instrument_id: id.into(),
            side,
            at,
        }
    }

    #[test]
    fn facts_chasing_flag_at_10_percent() {
        let mut inp = base(Side::Buy);
        inp.change_pct = Some(dec!(10));
        let f = compute(&inp).expect("facts");
        let c = find(&f, FactKind::Chasing).expect("chasing at +10");
        assert_eq!(c.level, FactLevel::Warn);
        assert_eq!(c.figures["pct"], "10");

        inp.change_pct = Some(dec!(9.9));
        assert!(find(&compute(&inp).expect("facts"), FactKind::Chasing).is_none());

        inp.change_pct = Some(dec!(25.04));
        let f = compute(&inp).expect("facts");
        assert_eq!(
            find(&f, FactKind::Chasing).expect("+25").figures["pct"],
            "25"
        );

        // A sell is never chasing.
        let mut sell = base(Side::Sell);
        sell.change_pct = Some(dec!(25));
        assert!(find(&compute(&sell).expect("facts"), FactKind::Chasing).is_none());
    }

    #[test]
    fn facts_panic_flag_loss_on_down_5_day() {
        let mut inp = base(Side::Sell);
        inp.unrealized_pnl = Some(dec!(-120));
        inp.change_pct = Some(dec!(-5));
        let f = compute(&inp).expect("facts");
        let p = find(&f, FactKind::PanicSell).expect("panic");
        assert_eq!(p.level, FactLevel::Warn);
        assert_eq!(p.figures["pct"], "5");

        // −4.9 %: no flag.
        inp.change_pct = Some(dec!(-4.9));
        assert!(find(&compute(&inp).expect("facts"), FactKind::PanicSell).is_none());

        // A gain on a −5 % day: no flag.
        inp.change_pct = Some(dec!(-5));
        inp.unrealized_pnl = Some(dec!(40));
        assert!(find(&compute(&inp).expect("facts"), FactKind::PanicSell).is_none());

        // A buy on a −15 % day is not a panic sell.
        let mut buy = base(Side::Buy);
        buy.unrealized_pnl = Some(dec!(-120));
        buy.change_pct = Some(dec!(-15));
        assert!(find(&compute(&buy).expect("facts"), FactKind::PanicSell).is_none());
    }

    #[test]
    fn facts_earnings_within_3_trading_days() {
        // Today Wed 2026-12-09; three trading days ahead = Mon 2026-12-14.
        let mut inp = base(Side::Buy);
        inp.earnings_window_end = Some(day(2026, 12, 14));
        let in_1 = [day(2026, 12, 10)];
        inp.earnings = &in_1;
        let f = compute(&inp).expect("facts");
        assert_eq!(
            find(&f, FactKind::EarningsSoon).expect("in 1").figures["date"],
            "2026-12-10"
        );
        let in_3 = [day(2026, 12, 14)];
        inp.earnings = &in_3;
        assert!(find(&compute(&inp).expect("facts"), FactKind::EarningsSoon).is_some());
        let in_4 = [day(2026, 12, 15)];
        inp.earnings = &in_4;
        assert!(find(&compute(&inp).expect("facts"), FactKind::EarningsSoon).is_none());
        // Past earnings don't count.
        let past = [day(2026, 12, 8)];
        inp.earnings = &past;
        assert!(find(&compute(&inp).expect("facts"), FactKind::EarningsSoon).is_none());
        // Over a holiday the window is longer (the caller skips it): Thanksgiving week,
        // today Wed 2026-11-25 → Fri 27, Mon 30, Tue Dec 1; Dec 1 counts.
        inp.now = Utc
            .with_ymd_and_hms(2026, 11, 25, 15, 0, 0)
            .single()
            .expect("time");
        inp.earnings_window_end = Some(day(2026, 12, 1));
        let over = [day(2026, 12, 1)];
        inp.earnings = &over;
        assert!(find(&compute(&inp).expect("facts"), FactKind::EarningsSoon).is_some());
        // No window computed: no fact.
        inp.earnings_window_end = None;
        assert!(find(&compute(&inp).expect("facts"), FactKind::EarningsSoon).is_none());
    }

    #[test]
    fn facts_wash_sale_may_note_both_directions() {
        let ten_days_ago = now() - Duration::days(10);
        let twenty_days_ago = now() - Duration::days(20);
        let thirty_one_days_ago = now() - Duration::days(31);

        // SELL at a loss after a buy 10 days ago.
        let bought = [mark(ID, Side::Buy, ten_days_ago)];
        let mut sell = base(Side::Sell);
        sell.unrealized_pnl = Some(dec!(-50));
        sell.trades = Some(&bought);
        let f = compute(&sell).expect("facts");
        let w = find(&f, FactKind::WashSaleMay).expect("sell at a loss");
        assert_eq!(w.level, FactLevel::Warn);
        assert_eq!(w.figures["date"], "2026-11-29");
        assert!(find(&f, FactKind::RecentTrade).is_some());

        // A gain sale: no note (recent_trade still).
        sell.unrealized_pnl = Some(dec!(50));
        let f = compute(&sell).expect("facts");
        assert!(find(&f, FactKind::WashSaleMay).is_none());
        assert!(find(&f, FactKind::RecentTrade).is_some());

        // BUY after a sale 20 days ago.
        let sold = [mark(ID, Side::Sell, twenty_days_ago)];
        let mut buy = base(Side::Buy);
        buy.trades = Some(&sold);
        assert!(find(&compute(&buy).expect("facts"), FactKind::WashSaleMay).is_some());

        // 31 days ago: no note, no recent trade.
        let old = [mark(ID, Side::Sell, thirty_one_days_ago)];
        buy.trades = Some(&old);
        let f = compute(&buy).expect("facts");
        assert!(find(&f, FactKind::WashSaleMay).is_none());
        assert!(find(&f, FactKind::RecentTrade).is_none());

        // Another instrument's sale: no note.
        let other = [mark(OTHER, Side::Sell, ten_days_ago)];
        buy.trades = Some(&other);
        assert!(find(&compute(&buy).expect("facts"), FactKind::WashSaleMay).is_none());
    }

    #[test]
    fn facts_plan_fit_over_limit_and_core() {
        let mut inp = base(Side::Buy);
        let f = compute(&inp).expect("facts");
        assert_eq!(f[0].kind, FactKind::FitsPlan);
        assert_eq!(f[0].figures["weightPct"], "5");

        inp.weight_after_pct = Some(dec!(12.25));
        let f = compute(&inp).expect("facts");
        assert_eq!(f[0].kind, FactKind::OverLimit);
        assert_eq!(f[0].level, FactLevel::Warn);
        assert_eq!(f[0].figures["weightPct"], "12.3");
        assert_eq!(f[0].figures["limitPct"], "10");

        inp.weight_after_pct = Some(dec!(35.1));
        let f = compute(&inp).expect("facts");
        assert_eq!(f[0].kind, FactKind::OverLimit);
        assert_eq!(f[0].level, FactLevel::Block);
        assert_eq!(f[0].figures["ceilingPct"], "35");

        // Core funds are exempt from company limits; the core sum over target + 10 warns.
        inp.is_core = true;
        inp.weight_after_pct = Some(dec!(50));
        inp.core_after_pct = Some(dec!(70));
        assert_eq!(compute(&inp).expect("facts")[0].kind, FactKind::FitsPlan);
        inp.core_after_pct = Some(dec!(70.1));
        let f = compute(&inp).expect("facts");
        assert_eq!(f[0].kind, FactKind::CoreOverTarget);
        assert_eq!(f[0].level, FactLevel::Warn);
        assert_eq!(f[0].figures["targetPct"], "60");

        // Unknown portfolio: no plan-fit or cool-off fact.
        let mut unknown = base(Side::Buy);
        unknown.portfolio_value = None;
        let f = compute(&unknown).expect("facts");
        assert!(!kinds(&f).contains(&FactKind::FitsPlan));
        assert!(!kinds(&f).contains(&FactKind::CoolOff));
    }

    #[test]
    fn facts_cash_after_and_cool_off() {
        let mut inp = base(Side::Buy);
        let f = compute(&inp).expect("facts");
        let c = find(&f, FactKind::CashAfter).expect("cash");
        assert_eq!(c.level, FactLevel::Ok);
        assert_eq!(c.figures["cash"], "1000.00");

        inp.cash_after = Some(dec!(-0.5));
        assert_eq!(
            find(&compute(&inp).expect("facts"), FactKind::CashAfter)
                .expect("cash")
                .level,
            FactLevel::Block
        );
        inp.cash_after = None;
        assert!(find(&compute(&inp).expect("facts"), FactKind::CashAfter).is_none());

        // 20 % exactly: no cool-off; 20.01 %: cool-off.
        inp.estimated_amount = dec!(2000);
        assert!(find(&compute(&inp).expect("facts"), FactKind::CoolOff).is_none());
        inp.estimated_amount = dec!(2001);
        let f = compute(&inp).expect("facts");
        assert_eq!(
            find(&f, FactKind::CoolOff).expect("cool").figures["pct"],
            "20"
        );
    }

    #[test]
    fn facts_day_trade_warns_and_blocks_like_n7() {
        let today_buy = mark(ID, Side::Buy, now() - Duration::hours(1));
        let window = [
            day(2026, 12, 3),
            day(2026, 12, 4),
            day(2026, 12, 7),
            day(2026, 12, 8),
            day(2026, 12, 9),
        ];
        let at = |d: u32| {
            Utc.with_ymd_and_hms(2026, 12, d, 16, 0, 0)
                .single()
                .expect("t")
        };
        let mut earlier = vec![today_buy.clone()];
        for d in [7, 8, 4] {
            earlier.push(mark(OTHER, Side::Buy, at(d)));
            earlier.push(mark(OTHER, Side::Sell, at(d)));
        }
        let mut inp = base(Side::Sell);
        inp.day_trade_window = &window;
        let only_today = [today_buy.clone()];
        inp.trades = Some(&only_today);
        let f = compute(&inp).expect("facts");
        let d = find(&f, FactKind::DayTrade).expect("day trade");
        assert_eq!(d.level, FactLevel::Warn);
        assert_eq!(d.figures["count"], "0");

        // Three earlier day trades: blocked only when N-7 applies.
        inp.trades = Some(&earlier);
        let f = compute(&inp).expect("facts");
        assert_eq!(
            find(&f, FactKind::DayTrade).expect("dt").level,
            FactLevel::Warn
        );
        inp.day_trade_limit_applies = true;
        let f = compute(&inp).expect("facts");
        let d = find(&f, FactKind::DayTrade).expect("dt");
        assert_eq!(d.level, FactLevel::Block);
        assert_eq!(d.figures["count"], "3");

        // A buy of something bought (not sold) today is no day trade.
        let mut buy = base(Side::Buy);
        buy.trades = Some(&only_today);
        assert!(find(&compute(&buy).expect("facts"), FactKind::DayTrade).is_none());
        // Executions unreadable: no 30-day or day-trade facts.
        buy.trades = None;
        let f = compute(&buy).expect("facts");
        assert!(find(&f, FactKind::RecentTrade).is_none());
        assert!(find(&f, FactKind::DayTrade).is_none());
    }

    #[test]
    fn facts_serialize_as_ipc() {
        let f = fact(
            FactKind::WashSaleMay,
            FactLevel::Warn,
            &[("date", "2026-12-01".into())],
        );
        let v = serde_json::to_value(&f).expect("json");
        assert_eq!(
            v,
            serde_json::json!({ "kind": "wash_sale_may", "level": "warn", "figures": { "date": "2026-12-01" } })
        );
        assert_eq!(money2(dec!(-0.001)), "0.00");
        assert_eq!(money2(dec!(12.345)), "12.35");
        assert_eq!(pct1(dec!(-0.04)), "0");
    }

    #[test]
    fn facts_overflow_is_an_error_not_a_panic() {
        let mut inp = base(Side::Buy);
        inp.estimated_amount = Decimal::MAX;
        inp.portfolio_value = Some(dec!(0.0000001));
        assert_eq!(
            compute(&inp).expect_err("overflow").message,
            checked::MSG_TOO_LARGE
        );
    }
}
