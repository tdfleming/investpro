//! Rules-based plan health (N1-04; IPC.md `PlanHealth`, `plan_health`, event
//! `plan-health`; UI_SPEC §10.3 phrases the reasons). No AI, all maths in `Decimal`.
//!
//! [`compute`] is a pure function of the accepted plan, the holdings, the broad-fund list
//! ("core funds", SAFETY.md §9.1: matched by exact symbol **and** resolved instrument id)
//! and a few local facts. [`HealthService`] gathers those inputs for the `plan_health`
//! command, for `plan_accept` and after each portfolio poll; [`HealthMonitor`] makes the
//! poller emit `plan-health` only when the status or the reasons change. Read-only:
//! nothing here touches an order.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{DateTime, Duration, Utc};
use rust_decimal::{Decimal, RoundingStrategy};
use rust_decimal_macros::dec;
use serde::Serialize;

use crate::checked;
use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{AccountBalances, Position, SecurityType};
use crate::clearstreet::read_only::ReadOnlyClient;
use crate::commands::accounts::{fetch_balances, fetch_positions};
use crate::db::{self, Db, UnknownState};
use crate::error::AppError;
use crate::guided::plan::{self, PlanInput, PlanNumbers};
use crate::learn::{BroadFundEntry, BroadFundList, BroadFunds};
use crate::paper::engine::practice_portfolio;
use crate::session::expiry_warning_days;

/// A holding whose price moved this much (either way, percent of the last close) since
/// the last trading day's close gets a `big_move` reason. Same 5 % as the "panic" fact
/// (SAFETY.md §9.2).
pub const BIG_MOVE_PCT: Decimal = dec!(5);
/// A holding with fewer local daily closes than this (about one month of trading days)
/// gets a `history_short` reason.
pub const HISTORY_SHORT_DAYS: usize = 20;
/// How far back closes are counted (the recorder keeps 400 days, DB_SCHEMA.md 0003).
const HISTORY_LOOKBACK_DAYS: i64 = db::DAILY_CLOSE_RETENTION_DAYS;
/// No accepted plan: the D-N5 default limits still apply (SAFETY.md §9.1).
const DEFAULT_POSITION_LIMIT_PCT: Decimal = dec!(10);
const DEFAULT_HARD_CEILING_PCT: Decimal = dec!(35);

// ---------------------------------------------------------------------------------------
// Types (IPC.md)
// ---------------------------------------------------------------------------------------

/// IPC.md `Money`: which account plan health describes. One shared type, owned by the
/// mode service (`mode.rs`), which is also the source of truth for the current value.
pub use crate::mode::Money;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthStatus {
    OnTrack,
    SlightlyOff,
    NeedsAttention,
    NoPlan,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ReasonKind {
    Drift,
    PositionOverLimit,
    CashLow,
    CashHigh,
    BigMove,
    /// In the contract; not produced in N1 (needs per-holding instrument events, which
    /// no poller caches yet).
    EarningsSoon,
    UnknownOrder,
    KeyExpiring,
    HistoryShort,
}

impl ReasonKind {
    /// Order within a severity: most important first.
    fn rank(self) -> u8 {
        match self {
            Self::UnknownOrder => 0,
            Self::PositionOverLimit => 1,
            Self::Drift => 2,
            Self::CashLow | Self::CashHigh => 3,
            Self::KeyExpiring => 4,
            Self::EarningsSoon => 5,
            Self::BigMove => 6,
            Self::HistoryShort => 7,
        }
    }

    /// Whether this reason is about following the plan (decides `slightly_off`).
    fn is_plan_drift(self) -> bool {
        matches!(self, Self::Drift | Self::CashLow | Self::CashHigh)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Info,
    Warn,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanHealthReason {
    pub kind: ReasonKind,
    pub severity: Severity,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instrument_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    /// Decimal strings and small integers; UI_SPEC §10.3 phrases them.
    pub figures: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthMix {
    pub core_pct: String,
    pub companies_pct: String,
    pub cash_pct: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlanHealth {
    pub at: String,
    pub status: HealthStatus,
    pub reasons: Vec<PlanHealthReason>,
    pub mix: Option<HealthMix>,
    pub money: Money,
}

// ---------------------------------------------------------------------------------------
// Pure computation
// ---------------------------------------------------------------------------------------

/// The account's holdings for one computation.
#[derive(Debug, Clone, Copy)]
pub struct Holdings<'a> {
    /// Portfolio value: `AccountBalances.equity` (real) or paper equity (practice).
    pub equity: Decimal,
    pub positions: &'a [Position],
}

/// Everything [`compute`] needs.
#[derive(Debug, Clone, Copy)]
pub struct HealthInputs<'a> {
    pub now: DateTime<Utc>,
    pub money: Money,
    /// The accepted plan.
    pub plan: Option<&'a PlanInput>,
    /// `None`: the holdings couldn't be read (practice: no paper account yet, or a held
    /// instrument without a live price).
    pub holdings: Option<Holdings<'a>>,
    pub core_funds: &'a [BroadFundEntry],
    /// Every id lookup of the broad-fund list finished ([`BroadFunds::list_with_status`]).
    /// When `false`, see [`is_unclassified`].
    pub core_funds_complete: bool,
    /// Orders whose submit result isn't confirmed (`checking` / `not_found`).
    pub unknown_orders: usize,
    pub key_expires_at: Option<DateTime<Utc>>,
    /// Instrument id → number of local daily closes.
    pub history_days: &'a BTreeMap<String, usize>,
}

/// SAFETY.md §9.1: a core fund is on the shipped list by exact symbol **and** by the
/// instrument id resolved when the list loaded.
pub fn is_core(p: &Position, core_funds: &[BroadFundEntry]) -> bool {
    core_funds.iter().any(|f| {
        f.symbol == p.symbol && f.instrument_id.as_deref() == Some(p.instrument_id.as_str())
    })
}

/// While the broad-fund list is incomplete (some id lookups didn't finish), a position
/// whose symbol is on the list but whose id isn't known yet may well be the listed fund.
/// It is neither core nor a company: plan health doesn't apply company rules to it and
/// reports the mix (and so the status) as `unknown` rather than call a core fund a
/// concentrated company (the less alarming of the correct answers).
pub fn is_unclassified(p: &Position, core_funds: &[BroadFundEntry], complete: bool) -> bool {
    !complete
        && !is_core(p, core_funds)
        && core_funds
            .iter()
            .any(|f| f.symbol == p.symbol && f.instrument_id.is_none())
}

/// Percent with one decimal for figures: "14.2", "10", "-6.1" (never "-0").
fn pct1(d: Decimal) -> String {
    let r = d.round_dp_with_strategy(1, RoundingStrategy::MidpointAwayFromZero);
    if r.is_zero() {
        "0".into()
    } else {
        r.normalize().to_string()
    }
}

/// `part ÷ whole × 100`, checked (portfolio figures come from the API: a tiny equity with
/// a huge market value must not panic). `validation` "That amount is too large." on
/// overflow.
fn pct_of(part: Decimal, whole: Decimal) -> Result<Decimal, AppError> {
    checked::mul(checked::div(part, whole)?, dec!(100))
}

fn reason(
    kind: ReasonKind,
    severity: Severity,
    position: Option<&Position>,
    figures: &[(&str, String)],
) -> PlanHealthReason {
    PlanHealthReason {
        kind,
        severity,
        instrument_id: position.map(|p| p.instrument_id.clone()),
        symbol: position.map(|p| p.symbol.clone()),
        figures: figures
            .iter()
            .map(|(k, v)| ((*k).to_string(), v.clone()))
            .collect(),
    }
}

/// Info when drift is past the band, warn when past twice the band.
fn drift_severity(gap: Decimal, band: Decimal) -> Result<Option<Severity>, AppError> {
    let gap = gap.abs();
    Ok(if gap > checked::mul(band, dec!(2))? {
        Some(Severity::Warn)
    } else if gap > band {
        Some(Severity::Info)
    } else {
        None
    })
}

/// Plan health from its inputs.
///
/// - Portfolio value = `equity`. Core = Σ market value of core-fund positions; companies =
///   Σ market value of every other non-cash position (shorts count negative); cash = the
///   rest (`equity − core − companies`), so the three add up to 100 %.
/// - `drift` (core / companies) and `cash_low` / `cash_high`: more than `driftBandPct`
///   from the target → info, more than twice the band → warn. Needs an accepted plan.
/// - `position_over_limit`: a company (common stock not on the list) above
///   `positionLimitPct` (the default 10 without a plan) → warn.
/// - `big_move`: price vs the last trading day's close (`instrument_price` /
///   `closing_price`) moved ≥ [`BIG_MOVE_PCT`] → info.
/// - `history_short`: fewer than [`HISTORY_SHORT_DAYS`] local closes → info.
/// - `unknown_order`, `key_expiring` (within 7 days, as the session warning) → warn.
///
/// - While the broad-fund list is incomplete, a holding [`is_unclassified`] is left out of
///   the company rules, and the mix (with drift and cash reasons) is not computed.
///
/// Status: no accepted plan → `no_plan`; holdings unreadable, portfolio value ≤ 0 or an
/// unclassified holding → `unknown`; any warn → `needs_attention`; an info drift/cash reason → `slightly_off`;
/// else `on_track`. Reasons: warn before info, then by kind importance.
pub fn compute(inp: &HealthInputs<'_>) -> Result<PlanHealth, AppError> {
    let numbers = inp.plan.map(PlanNumbers::from_plan).transpose()?;
    let mut reasons: Vec<PlanHealthReason> = Vec::new();

    if inp.unknown_orders > 0 {
        reasons.push(reason(
            ReasonKind::UnknownOrder,
            Severity::Warn,
            None,
            &[("count", inp.unknown_orders.to_string())],
        ));
    }
    if let Some(days) = expiry_warning_days(inp.key_expires_at, inp.now) {
        reasons.push(reason(
            ReasonKind::KeyExpiring,
            Severity::Warn,
            None,
            &[("days", days.to_string())],
        ));
    }

    let mut mix = None;
    if let Some(h) = inp.holdings
        && h.equity > Decimal::ZERO
    {
        let value = h.equity;
        let unclassified =
            |p: &Position| is_unclassified(p, inp.core_funds, inp.core_funds_complete);
        let mut core = Decimal::ZERO;
        let mut companies = Decimal::ZERO;
        let mut any_unclassified = false;
        for p in h.positions {
            if p.instrument_type == SecurityType::Cash {
                continue;
            }
            if is_core(p, inp.core_funds) {
                core = checked::add(core, p.market_value)?;
            } else if unclassified(p) {
                any_unclassified = true;
            } else {
                companies = checked::add(companies, p.market_value)?;
            }
        }
        let cash = checked::sub(checked::sub(value, core)?, companies)?;
        let (core_pct, companies_pct, cash_pct) = (
            pct_of(core, value)?,
            pct_of(companies, value)?,
            pct_of(cash, value)?,
        );
        // An unclassified holding makes the split unknown: no mix, no drift.
        if !any_unclassified {
            mix = Some(HealthMix {
                core_pct: pct1(core_pct),
                companies_pct: pct1(companies_pct),
                cash_pct: pct1(cash_pct),
            });
        }

        // Companies over the limit, biggest first.
        let (limit, ceiling) = numbers
            .map(|n| (n.position_limit_pct, n.hard_ceiling_pct))
            .unwrap_or((DEFAULT_POSITION_LIMIT_PCT, DEFAULT_HARD_CEILING_PCT));
        let mut over: Vec<(&Position, Decimal)> = Vec::new();
        for p in h.positions.iter().filter(|p| {
            p.instrument_type == SecurityType::CommonStock
                && !is_core(p, inp.core_funds)
                && !unclassified(p)
        }) {
            let w = pct_of(p.market_value, value)?;
            if w > limit {
                over.push((p, w));
            }
        }
        over.sort_by_key(|(_, w)| std::cmp::Reverse(*w));
        for (p, w) in over {
            reasons.push(reason(
                ReasonKind::PositionOverLimit,
                Severity::Warn,
                Some(p),
                &[
                    ("weightPct", pct1(w)),
                    ("limitPct", pct1(limit)),
                    ("ceilingPct", pct1(ceiling)),
                ],
            ));
        }

        if let Some(n) = numbers.filter(|_| !any_unclassified) {
            let band = n.drift_band_pct;
            for (bucket, now, target) in [
                ("core", core_pct, n.core_pct),
                ("companies", companies_pct, n.companies_pct),
            ] {
                if let Some(sev) = drift_severity(checked::sub(now, target)?, band)? {
                    reasons.push(reason(
                        ReasonKind::Drift,
                        sev,
                        None,
                        &[
                            ("bucket", bucket.into()),
                            ("nowPct", pct1(now)),
                            ("targetPct", pct1(target)),
                            ("bandPct", pct1(band)),
                        ],
                    ));
                }
            }
            if let Some(sev) = drift_severity(checked::sub(cash_pct, n.cash_pct)?, band)? {
                let kind = if cash_pct < n.cash_pct {
                    ReasonKind::CashLow
                } else {
                    ReasonKind::CashHigh
                };
                reasons.push(reason(
                    kind,
                    sev,
                    None,
                    &[
                        ("nowPct", pct1(cash_pct)),
                        ("targetPct", pct1(n.cash_pct)),
                        ("bandPct", pct1(band)),
                    ],
                ));
            }
        }

        for p in h.positions {
            if p.instrument_type != SecurityType::CommonStock {
                continue;
            }
            if let (Some(price), Some(close)) = (p.instrument_price, p.closing_price)
                && close > Decimal::ZERO
            {
                let change = pct_of(checked::sub(price, close)?, close)?;
                if change.abs() >= BIG_MOVE_PCT {
                    reasons.push(reason(
                        ReasonKind::BigMove,
                        Severity::Info,
                        Some(p),
                        &[("changePct", pct1(change))],
                    ));
                }
            }
        }
        for p in h.positions {
            if p.instrument_type != SecurityType::CommonStock {
                continue;
            }
            let days = inp.history_days.get(&p.instrument_id).copied().unwrap_or(0);
            if days < HISTORY_SHORT_DAYS {
                reasons.push(reason(
                    ReasonKind::HistoryShort,
                    Severity::Info,
                    Some(p),
                    &[("days", days.to_string())],
                ));
            }
        }
    }

    // Stable: equal keys keep the order they were added in (e.g. biggest weight first).
    reasons.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then(a.kind.rank().cmp(&b.kind.rank()))
    });

    let status = if numbers.is_none() {
        HealthStatus::NoPlan
    } else if mix.is_none() {
        HealthStatus::Unknown
    } else if reasons.iter().any(|r| r.severity == Severity::Warn) {
        HealthStatus::NeedsAttention
    } else if reasons.iter().any(|r| r.kind.is_plan_drift()) {
        HealthStatus::SlightlyOff
    } else {
        HealthStatus::OnTrack
    };

    Ok(PlanHealth {
        at: inp.now.to_rfc3339(),
        status,
        reasons,
        mix,
        money: inp.money,
    })
}

// ---------------------------------------------------------------------------------------
// Change detection
// ---------------------------------------------------------------------------------------

type ReasonKey = (ReasonKind, Severity, Option<String>, Option<String>);
type HealthKey = (Money, HealthStatus, Vec<ReasonKey>);

/// "Changed" for the `plan-health` event = a different money, status, or list of
/// reasons (kind, severity, instrument). Figures alone (a weight moving 14.2 → 14.3, a
/// day count) don't re-emit, or a drifted portfolio would emit on every 10 s poll; the UI
/// refetches `plan_health` for fresh figures.
#[derive(Debug, Default)]
pub struct HealthMonitor {
    last: Mutex<Option<HealthKey>>,
}

impl HealthMonitor {
    pub fn new() -> Self {
        Self::default()
    }

    fn key(h: &PlanHealth) -> HealthKey {
        (
            h.money,
            h.status,
            h.reasons
                .iter()
                .map(|r| {
                    (
                        r.kind,
                        r.severity,
                        r.instrument_id.clone(),
                        r.symbol.clone(),
                    )
                })
                .collect(),
        )
    }

    /// Records `h`; true when it differs from the last one recorded (or is the first).
    pub fn observe(&self, h: &PlanHealth) -> bool {
        let key = Self::key(h);
        let mut last = match self.last.lock() {
            Ok(g) => g,
            Err(poisoned) => poisoned.into_inner(),
        };
        if last.as_ref() == Some(&key) {
            return false;
        }
        *last = Some(key);
        true
    }
}

// ---------------------------------------------------------------------------------------
// Gathering inputs
// ---------------------------------------------------------------------------------------

/// Local closes per instrument over the recorder's retention window.
fn history_counts(
    db: &Db,
    instrument_ids: &[String],
    now: DateTime<Utc>,
) -> Result<BTreeMap<String, usize>, AppError> {
    let to = now.date_naive();
    let from = to - Duration::days(HISTORY_LOOKBACK_DAYS);
    let mut out = BTreeMap::new();
    for id in instrument_ids {
        let n = db::get_daily_closes(db, id, from, to)?.len();
        out.insert(id.clone(), n);
    }
    Ok(out)
}

fn unknown_order_count(db: &Db, account_id: Option<i64>) -> Result<usize, AppError> {
    let Some(account_id) = account_id else {
        return Ok(0);
    };
    Ok(
        db::list_unknown_orders(db, &[UnknownState::Checking, UnknownState::NotFound])?
            .iter()
            .filter(|o| o.account_id == account_id)
            .count(),
    )
}

struct LocalFacts {
    money: Money,
    plan: Option<PlanInput>,
}

struct HoldingFacts {
    unknown_orders: usize,
    history_days: BTreeMap<String, usize>,
}

async fn blocking<T, F>(db: &Arc<Db>, f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&Db) -> Result<T, AppError> + Send + 'static,
{
    let db = db.clone();
    tokio::task::spawn_blocking(move || f(&db))
        .await
        .map_err(AppError::from)?
}

pub type KeyExpiry = Arc<dyn Fn() -> Option<DateTime<Utc>> + Send + Sync>;
/// The current money from the mode service (`ModeService::current`), the single source
/// of truth: it owns `kv` `mode_state`, which plan health never reads itself.
pub type CurrentMoney = Arc<dyn Fn() -> Money + Send + Sync>;
pub type SelectedAccount = Arc<dyn Fn() -> Option<i64> + Send + Sync>;

/// Gathers inputs and computes plan health for the command, `plan_accept` and the
/// portfolio poller. Read-only GETs only.
pub struct HealthService {
    db: Arc<Db>,
    api: Arc<dyn ClearStreetApi>,
    broad_funds: Arc<BroadFunds>,
    money: CurrentMoney,
    key_expiry: KeyExpiry,
    selected: SelectedAccount,
    monitor: HealthMonitor,
    /// An [`Self::after_poll`] is computing.
    poll_in_flight: AtomicBool,
}

impl HealthService {
    pub fn new(
        db: Arc<Db>,
        api: Arc<dyn ClearStreetApi>,
        broad_funds: Arc<BroadFunds>,
        money: CurrentMoney,
        key_expiry: KeyExpiry,
        selected: SelectedAccount,
    ) -> Self {
        Self {
            db,
            api,
            broad_funds,
            money,
            key_expiry,
            selected,
            monitor: HealthMonitor::new(),
            poll_in_flight: AtomicBool::new(false),
        }
    }

    async fn local(&self) -> Result<LocalFacts, AppError> {
        let money = (self.money)();
        blocking(&self.db, move |db| {
            Ok(LocalFacts {
                money,
                plan: plan::accepted_plan(db)?,
            })
        })
        .await
    }

    async fn compute_with(
        &self,
        local: LocalFacts,
        account_id: Option<i64>,
        portfolio: Option<(Decimal, Vec<Position>)>,
        now: DateTime<Utc>,
    ) -> Result<PlanHealth, AppError> {
        let core_funds = match &portfolio {
            Some(_) => self.broad_funds.list_with_status(self.api.as_ref()).await?,
            None => BroadFundList {
                entries: Vec::new(),
                complete: true,
            },
        };
        let ids: Vec<String> = portfolio
            .as_ref()
            .map(|(_, ps)| {
                ps.iter()
                    .filter(|p| p.instrument_type == SecurityType::CommonStock)
                    .map(|p| p.instrument_id.clone())
                    .collect()
            })
            .unwrap_or_default();
        // `unknown_order` is about real orders on the selected account: with practice money
        // the real account's unconfirmed orders are not part of this health (N2-03).
        let unknown_account = match local.money {
            Money::Real => account_id,
            Money::Practice => None,
        };
        let facts = blocking(&self.db, move |db| {
            Ok(HoldingFacts {
                unknown_orders: unknown_order_count(db, unknown_account)?,
                history_days: history_counts(db, &ids, now)?,
            })
        })
        .await?;
        compute(&HealthInputs {
            now,
            money: local.money,
            plan: local.plan.as_ref(),
            holdings: portfolio.as_ref().map(|(equity, positions)| Holdings {
                equity: *equity,
                positions,
            }),
            core_funds: &core_funds.entries,
            core_funds_complete: core_funds.complete,
            unknown_orders: facts.unknown_orders,
            key_expires_at: (self.key_expiry)(),
            history_days: &facts.history_days,
        })
    }

    /// `plan_health`: real money reads balances and positions now; practice money reads
    /// the paper account valued at a fresh snapshot (`paper::engine::practice_portfolio`,
    /// through the read-only API; N2-02). A read failure, no practice account yet, or a
    /// held instrument without a price gives status `unknown` (logged), not an error.
    pub async fn current(&self, now: DateTime<Utc>) -> Result<PlanHealth, AppError> {
        let local = self.local().await?;
        let account_id = (self.selected)();
        let portfolio = match (local.money, account_id) {
            (Money::Real, Some(id)) => {
                match tokio::try_join!(
                    fetch_balances(self.api.as_ref(), id),
                    fetch_positions(self.api.as_ref(), id)
                ) {
                    Ok((balances, positions)) => Some((balances.equity, positions)),
                    Err(e) => {
                        tracing::warn!(kind = ?e.kind, error = %e.message, request_id = ?e.request_id, "plan health couldn't read the portfolio");
                        None
                    }
                }
            }
            (Money::Practice, _) => {
                let ro = ReadOnlyClient::new(self.api.clone());
                match practice_portfolio(&self.db, &ro).await {
                    Ok(p) => p.map(|p| (p.equity, p.positions)),
                    Err(e) => {
                        tracing::warn!(kind = ?e.kind, error = %e.message, request_id = ?e.request_id, "plan health couldn't read the practice account");
                        None
                    }
                }
            }
            (Money::Real, None) => None,
        };
        self.compute_with(local, account_id, portfolio, now).await
    }

    /// After a practice fill or reset (paper engine): the new health when money is
    /// practice and it changed (`plan-health` only on change), else `None`. Failures are
    /// logged and give `None`.
    pub async fn after_paper_change(&self, now: DateTime<Utc>) -> Option<PlanHealth> {
        if (self.money)() != Money::Practice {
            return None;
        }
        let h = match self.current(now).await {
            Ok(h) => h,
            Err(e) => {
                tracing::warn!(kind = ?e.kind, error = %e.message, "plan health after a practice change failed");
                return None;
            }
        };
        // The money may have changed while it computed (the mode change emits its own).
        if h.money != Money::Practice || (self.money)() != Money::Practice {
            return None;
        }
        self.monitor.observe(&h).then_some(h)
    }

    /// `plan_accept`: recomputes and records the result, so the next poll doesn't emit
    /// the same value again. The caller always emits it.
    pub async fn recompute(&self, now: DateTime<Utc>) -> Result<PlanHealth, AppError> {
        let h = self.current(now).await?;
        self.monitor.observe(&h);
        Ok(h)
    }

    /// After a committed mode change (mode service hook, after `mode-changed`): plan health
    /// for the new money, to emit as `plan-health` (always: the money in the payload
    /// changed, or the UI needs a fresh value after the switch). Recorded like
    /// [`Self::recompute`], so the next poll doesn't re-emit it. A failure is logged and
    /// gives `None`; the mode change itself has already happened.
    pub async fn after_mode_change(&self, now: DateTime<Utc>) -> Option<PlanHealth> {
        match self.recompute(now).await {
            Ok(h) => Some(h),
            Err(e) => {
                tracing::warn!(kind = ?e.kind, error = %e.message, "plan health after a mode change failed");
                None
            }
        }
    }

    /// After a portfolio poll of `account_id`: the new health when money is real and it
    /// changed (SAFETY/IPC: `plan-health` only on change), else `None`.
    pub async fn after_poll(
        &self,
        account_id: i64,
        balances: AccountBalances,
        positions: Vec<Position>,
        now: DateTime<Utc>,
    ) -> Result<Option<PlanHealth>, AppError> {
        // One at a time: a poll that lands while the previous one is still computing (slow
        // broad-fund lookups) is skipped, so tasks can't pile up. The next poll catches up.
        let Some(_running) = PollGuard::try_begin(&self.poll_in_flight) else {
            return Ok(None);
        };
        let still_current =
            || (self.money)() == Money::Real && (self.selected)() == Some(account_id);
        let local = self.local().await?;
        if local.money != Money::Real || !still_current() {
            return Ok(None);
        }
        let h = self
            .compute_with(
                local,
                Some(account_id),
                Some((balances.equity, positions)),
                now,
            )
            .await?;
        // The money or the account may have changed while it computed (the mode change
        // already emitted the health for the new money): drop the stale result.
        if !still_current() {
            return Ok(None);
        }
        Ok(self.monitor.observe(&h).then_some(h))
    }
}

/// Marks a poll-path computation as running; cleared on drop (also on error or cancel).
struct PollGuard<'a>(&'a AtomicBool);

impl<'a> PollGuard<'a> {
    fn try_begin(flag: &'a AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| PollGuard(flag))
    }
}

impl Drop for PollGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use serde_json::{Value, json};

    use super::*;
    use crate::commands::accounts::tests::fixture;
    use crate::guided::plan::{GuidedLimits, PlanInputSource, ReviewEvery, TargetMix};

    const VTI_ID: &str = "2f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5d";
    const AAPL_ID: &str = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";
    const MSFT_ID: &str = "b1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d9";

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 10, 15, 0, 0)
            .single()
            .expect("time")
    }

    fn balances(equity: &str) -> AccountBalances {
        let mut v = fixture("balances", "CashAccountBalances");
        v["equity"] = json!(equity);
        serde_json::from_value(v).expect("balances")
    }

    fn pos(symbol: &str, id: &str, value: &str) -> Value {
        json!({
            "account_id": 19816, "instrument_id": id, "instrument_type": "COMMON_STOCK",
            "symbol": symbol, "position_type": "LONG", "quantity": "1",
            "available_quantity": "1", "market_value": value
        })
    }

    fn positions(vals: Vec<Value>) -> Vec<Position> {
        vals.into_iter()
            .map(|v| serde_json::from_value(v).expect("position"))
            .collect()
    }

    fn core_funds() -> Vec<BroadFundEntry> {
        vec![BroadFundEntry {
            symbol: "VTI".into(),
            instrument_id: Some(VTI_ID.into()),
            name: "Vanguard Total Stock Market ETF".into(),
            what_it_is: "Thousands of US companies.".into(),
        }]
    }

    fn plan(core: &str, companies: &str, cash: &str) -> PlanInput {
        PlanInput {
            title: "My plan".into(),
            summary: String::new(),
            target_mix: TargetMix {
                core_pct: core.into(),
                companies_pct: companies.into(),
                cash_pct: cash.into(),
            },
            limits: GuidedLimits::default(),
            review_every: ReviewEvery::Quarter,
            wont_do: vec![],
            source: PlanInputSource::User,
        }
    }

    /// Long history for every id so `history_short` stays out of the way.
    fn long_history(ps: &[Position]) -> BTreeMap<String, usize> {
        ps.iter().map(|p| (p.instrument_id.clone(), 300)).collect()
    }

    struct Case {
        plan: Option<PlanInput>,
        balances: Option<AccountBalances>,
        positions: Vec<Position>,
        history: Option<BTreeMap<String, usize>>,
        unknown_orders: usize,
        key_expires_at: Option<DateTime<Utc>>,
        /// `None`: [`core_funds`], complete.
        funds: Option<(Vec<BroadFundEntry>, bool)>,
    }

    impl Case {
        fn new(equity: &str, ps: Vec<Value>) -> Self {
            Self {
                plan: Some(plan("70", "20", "10")),
                balances: Some(balances(equity)),
                positions: positions(ps),
                history: None,
                unknown_orders: 0,
                key_expires_at: None,
                funds: None,
            }
        }

        fn run(&self) -> PlanHealth {
            self.try_run().expect("compute")
        }

        fn try_run(&self) -> Result<PlanHealth, AppError> {
            let (funds, complete) = self.funds.clone().unwrap_or((core_funds(), true));
            let history = self
                .history
                .clone()
                .unwrap_or_else(|| long_history(&self.positions));
            compute(&HealthInputs {
                now: now(),
                money: Money::Real,
                plan: self.plan.as_ref(),
                holdings: self.balances.as_ref().map(|b| Holdings {
                    equity: b.equity,
                    positions: &self.positions,
                }),
                core_funds: &funds,
                core_funds_complete: complete,
                unknown_orders: self.unknown_orders,
                key_expires_at: self.key_expires_at,
                history_days: &history,
            })
        }
    }

    /// M1: a tiny equity with a huge market value (API data) overflows the percentages:
    /// a validation error, never a panic.
    #[test]
    fn m1_overflowing_percentages_are_an_error_not_a_panic() {
        let huge = Decimal::MAX.to_string();
        let c = Case::new("0.0000000001", vec![pos("AAPL", AAPL_ID, &huge)]);
        let err = c.try_run().expect_err("overflow");
        assert_eq!(err.message, checked::MSG_TOO_LARGE);
        // Two huge holdings overflow the sum itself.
        let c = Case::new(
            "100",
            vec![pos("AAPL", AAPL_ID, &huge), pos("MSFT", MSFT_ID, &huge)],
        );
        assert_eq!(
            c.try_run().expect_err("sum overflow").message,
            checked::MSG_TOO_LARGE
        );
    }

    /// 70 % core, 20 % companies in two names of 10 % each (at the limit, not over),
    /// 10 % cash: exactly on plan.
    fn on_plan() -> Case {
        Case::new(
            "100000",
            vec![
                pos("VTI", VTI_ID, "70000"),
                pos("AAPL", AAPL_ID, "10000"),
                pos("MSFT", MSFT_ID, "10000"),
            ],
        )
    }

    fn kinds(h: &PlanHealth) -> Vec<ReasonKind> {
        h.reasons.iter().map(|r| r.kind).collect()
    }

    /// VTI on the list, its id not resolved yet.
    fn unresolved_vti() -> Vec<BroadFundEntry> {
        vec![BroadFundEntry {
            instrument_id: None,
            ..core_funds()[0].clone()
        }]
    }

    #[test]
    fn incomplete_fund_list_leaves_listed_symbols_unclassified() {
        // VTI is 70 % of the portfolio; with an incomplete list it must not be called a
        // company over the limit. The mix is unknown, so the status is too.
        let mut c = on_plan();
        c.funds = Some((unresolved_vti(), false));
        let h = c.run();
        assert_eq!(h.status, HealthStatus::Unknown);
        assert_eq!(h.mix, None);
        assert!(!kinds(&h).contains(&ReasonKind::PositionOverLimit), "{h:?}");
        assert!(!kinds(&h).contains(&ReasonKind::Drift));

        // Other companies are still checked.
        let mut c = Case::new(
            "100000",
            vec![pos("VTI", VTI_ID, "50000"), pos("AAPL", AAPL_ID, "40000")],
        );
        c.funds = Some((unresolved_vti(), false));
        let h = c.run();
        assert_eq!(h.status, HealthStatus::Unknown);
        assert_eq!(kinds(&h), vec![ReasonKind::PositionOverLimit]);
        assert_eq!(h.reasons[0].symbol.as_deref(), Some("AAPL"));

        // Nothing held is on the list: the incomplete list doesn't matter.
        let mut c = Case::new("100000", vec![pos("AAPL", AAPL_ID, "5000")]);
        c.plan = Some(plan("0", "10", "90"));
        c.funds = Some((unresolved_vti(), false));
        assert_eq!(c.run().status, HealthStatus::OnTrack);

        // A complete list whose VTI didn't resolve (unknown at ClearStreet): a company,
        // as before.
        let mut c = on_plan();
        c.funds = Some((unresolved_vti(), true));
        assert!(kinds(&c.run()).contains(&ReasonKind::PositionOverLimit));
    }

    #[test]
    fn on_plan_portfolio_is_on_track_with_mix() {
        let h = on_plan().run();
        assert_eq!(h.status, HealthStatus::OnTrack);
        assert!(h.reasons.is_empty(), "{:?}", h.reasons);
        assert_eq!(
            h.mix,
            Some(HealthMix {
                core_pct: "70".into(),
                companies_pct: "20".into(),
                cash_pct: "10".into(),
            })
        );
        assert_eq!(h.money, Money::Real);
    }

    #[test]
    fn drift_beyond_band_is_slightly_off_and_beyond_twice_band_needs_attention() {
        // Companies 26 % (target 20, band 5): info drift; core 64 % also drifts by 6.
        let mut c = Case::new(
            "100000",
            vec![
                pos("VTI", VTI_ID, "64000"),
                pos("AAPL", AAPL_ID, "9000"),
                pos("MSFT", MSFT_ID, "9000"),
                pos("NVDA", "c1", "8000"),
            ],
        );
        let h = c.run();
        assert_eq!(h.status, HealthStatus::SlightlyOff);
        let drift: Vec<_> = h
            .reasons
            .iter()
            .filter(|r| r.kind == ReasonKind::Drift)
            .collect();
        assert_eq!(drift.len(), 2);
        let companies = drift
            .iter()
            .find(|r| r.figures["bucket"] == "companies")
            .expect("companies drift");
        assert_eq!(companies.severity, Severity::Info);
        assert_eq!(companies.figures["nowPct"], "26");
        assert_eq!(companies.figures["targetPct"], "20");
        assert_eq!(companies.figures["bandPct"], "5");

        // Core at 55 %: 15 points off, more than twice the band.
        c.positions = positions(vec![
            pos("VTI", VTI_ID, "55000"),
            pos("AAPL", AAPL_ID, "10000"),
            pos("MSFT", MSFT_ID, "10000"),
            pos("NVDA", "c1", "10000"),
        ]);
        let h = c.run();
        assert_eq!(h.status, HealthStatus::NeedsAttention);
        let core = h
            .reasons
            .iter()
            .find(|r| r.kind == ReasonKind::Drift && r.figures["bucket"] == "core")
            .expect("core drift");
        assert_eq!(core.severity, Severity::Warn);
        assert_eq!(h.reasons[0].severity, Severity::Warn, "warn first");
    }

    #[test]
    fn position_over_limit_is_warn_biggest_first_and_core_funds_are_exempt() {
        let c = Case::new(
            "100000",
            vec![
                pos("VTI", VTI_ID, "60000"),
                pos("AAPL", AAPL_ID, "12000"),
                pos("MSFT", MSFT_ID, "14250"),
            ],
        );
        let h = c.run();
        let over: Vec<_> = h
            .reasons
            .iter()
            .filter(|r| r.kind == ReasonKind::PositionOverLimit)
            .collect();
        assert_eq!(
            over.len(),
            2,
            "VTI (60 %) is a core fund, never over a company limit"
        );
        assert_eq!(over[0].symbol.as_deref(), Some("MSFT"));
        assert_eq!(over[0].instrument_id.as_deref(), Some(MSFT_ID));
        assert_eq!(
            over[0].figures["weightPct"], "14.3",
            "14.25 rounds half away"
        );
        assert_eq!(over[0].figures["limitPct"], "10");
        assert_eq!(over[0].figures["ceilingPct"], "35");
        assert_eq!(over[1].symbol.as_deref(), Some("AAPL"));
        assert!(over.iter().all(|r| r.severity == Severity::Warn));
        assert_eq!(h.status, HealthStatus::NeedsAttention);
    }

    #[test]
    fn listed_symbol_with_another_instrument_id_is_a_company() {
        let c = Case::new("100000", vec![pos("VTI", "other-id", "70000")]);
        let h = c.run();
        let r = h
            .reasons
            .iter()
            .find(|r| r.kind == ReasonKind::PositionOverLimit)
            .expect("over limit");
        assert_eq!(r.instrument_id.as_deref(), Some("other-id"));
        assert_eq!(h.mix.as_ref().map(|m| m.companies_pct.as_str()), Some("70"));
    }

    #[test]
    fn position_limit_uses_defaults_without_a_plan_and_status_is_no_plan() {
        let mut c = Case::new("100000", vec![pos("AAPL", AAPL_ID, "11000")]);
        c.plan = None;
        let h = c.run();
        assert_eq!(h.status, HealthStatus::NoPlan);
        assert_eq!(kinds(&h), vec![ReasonKind::PositionOverLimit]);
        assert_eq!(h.reasons[0].figures["limitPct"], "10");
        assert!(h.mix.is_some(), "mix still shown");
    }

    #[test]
    fn cash_low_reason() {
        // Cash 2 % vs target 10 % (band 5): 8 points low → info.
        let c = Case::new(
            "100000",
            vec![
                pos("VTI", VTI_ID, "74000"),
                pos("AAPL", AAPL_ID, "10000"),
                pos("MSFT", MSFT_ID, "10000"),
                pos("NVDA", "c1", "4000"),
            ],
        );
        let h = c.run();
        let r = h
            .reasons
            .iter()
            .find(|r| r.kind == ReasonKind::CashLow)
            .expect("cash low");
        assert_eq!(r.severity, Severity::Info);
        assert_eq!(r.figures["nowPct"], "2");
        assert_eq!(r.figures["targetPct"], "10");
        assert!(!kinds(&h).contains(&ReasonKind::CashHigh));
    }

    #[test]
    fn cash_high_reason() {
        // Nothing invested: cash 100 % vs 10 % → warn; core drift too.
        let c = Case::new("100000", vec![]);
        let h = c.run();
        let r = h
            .reasons
            .iter()
            .find(|r| r.kind == ReasonKind::CashHigh)
            .expect("cash high");
        assert_eq!(r.severity, Severity::Warn);
        assert_eq!(r.figures["nowPct"], "100");
        assert_eq!(h.status, HealthStatus::NeedsAttention);
    }

    #[test]
    fn big_move_reason_from_last_close() {
        let mut aapl = pos("AAPL", AAPL_ID, "10000");
        aapl["instrument_price"] = json!("188.00");
        aapl["closing_price"] = json!("200.00");
        let mut msft = pos("MSFT", MSFT_ID, "10000");
        msft["instrument_price"] = json!("104.99");
        msft["closing_price"] = json!("100.00");
        let c = Case::new("100000", vec![pos("VTI", VTI_ID, "70000"), aapl, msft]);
        let h = c.run();
        let moves: Vec<_> = h
            .reasons
            .iter()
            .filter(|r| r.kind == ReasonKind::BigMove)
            .collect();
        assert_eq!(moves.len(), 1, "4.99 % is under the 5 % line");
        assert_eq!(moves[0].symbol.as_deref(), Some("AAPL"));
        assert_eq!(moves[0].figures["changePct"], "-6");
        assert_eq!(moves[0].severity, Severity::Info);
        assert_eq!(
            h.status,
            HealthStatus::OnTrack,
            "a big move alone isn't off plan"
        );
    }

    #[test]
    fn unknown_order_reason() {
        let mut c = on_plan();
        c.unknown_orders = 2;
        let h = c.run();
        assert_eq!(kinds(&h), vec![ReasonKind::UnknownOrder]);
        assert_eq!(h.reasons[0].figures["count"], "2");
        assert_eq!(h.reasons[0].severity, Severity::Warn);
        assert_eq!(h.status, HealthStatus::NeedsAttention);
    }

    #[test]
    fn key_expiring_reason_within_seven_days() {
        let mut c = on_plan();
        c.key_expires_at = Some(now() + Duration::days(8));
        assert!(c.run().reasons.is_empty(), "8 days out: no warning yet");
        c.key_expires_at = Some(now() + Duration::days(3));
        let h = c.run();
        assert_eq!(kinds(&h), vec![ReasonKind::KeyExpiring]);
        assert_eq!(h.reasons[0].figures["days"], "3");
    }

    #[test]
    fn history_short_reason() {
        let mut c = on_plan();
        let mut history = long_history(&c.positions);
        history.insert(AAPL_ID.into(), 3);
        history.remove(MSFT_ID);
        c.history = Some(history);
        let h = c.run();
        let short: Vec<_> = h
            .reasons
            .iter()
            .filter(|r| r.kind == ReasonKind::HistoryShort)
            .map(|r| {
                (
                    r.symbol.clone().unwrap_or_default(),
                    r.figures["days"].clone(),
                )
            })
            .collect();
        assert_eq!(
            short,
            vec![("AAPL".into(), "3".into()), ("MSFT".into(), "0".into())]
        );
        assert_eq!(h.status, HealthStatus::OnTrack, "info only");
    }

    #[test]
    fn unreadable_or_empty_portfolio_is_unknown() {
        let mut c = on_plan();
        c.balances = None;
        let h = c.run();
        assert_eq!(h.status, HealthStatus::Unknown);
        assert!(h.mix.is_none());

        let mut c = on_plan();
        c.balances = Some(balances("0"));
        assert_eq!(c.run().status, HealthStatus::Unknown);

        // Non-portfolio reasons still show.
        let mut c = on_plan();
        c.balances = None;
        c.unknown_orders = 1;
        assert_eq!(kinds(&c.run()), vec![ReasonKind::UnknownOrder]);
    }

    #[test]
    fn reasons_are_ordered_warn_first_then_by_importance() {
        let mut aapl = pos("AAPL", AAPL_ID, "12000");
        aapl["instrument_price"] = json!("110");
        aapl["closing_price"] = json!("100");
        let mut c = Case::new("100000", vec![pos("VTI", VTI_ID, "70000"), aapl]);
        c.unknown_orders = 1;
        c.key_expires_at = Some(now() + Duration::days(1));
        c.history = Some(BTreeMap::new());
        let h = c.run();
        // Companies 12 % vs 20 % and cash 18 % vs 10 % are info drifts (8 points).
        assert_eq!(
            kinds(&h),
            vec![
                ReasonKind::UnknownOrder,
                ReasonKind::PositionOverLimit,
                ReasonKind::KeyExpiring,
                ReasonKind::Drift,
                ReasonKind::CashHigh,
                ReasonKind::BigMove,
                ReasonKind::HistoryShort,
                ReasonKind::HistoryShort,
            ]
        );
    }

    #[test]
    fn cash_positions_count_as_cash_and_options_as_companies() {
        let cash = json!({
            "account_id": 19816, "instrument_id": "usd", "instrument_type": "CASH",
            "symbol": "USD", "position_type": "LONG", "quantity": "1000",
            "available_quantity": "1000", "market_value": "1000"
        });
        let option = json!({
            "account_id": 19816, "instrument_id": "opt", "instrument_type": "OPTION",
            "symbol": "AAPL  270115C00200000", "position_type": "LONG", "quantity": "1",
            "available_quantity": "1", "market_value": "15000"
        });
        let c = Case::new("100000", vec![pos("VTI", VTI_ID, "70000"), cash, option]);
        let h = c.run();
        let mix = h.mix.clone().expect("mix");
        assert_eq!(mix.companies_pct, "15");
        assert_eq!(mix.cash_pct, "15");
        assert!(
            !kinds(&h).contains(&ReasonKind::PositionOverLimit),
            "the option isn't a company over the limit"
        );
    }

    #[test]
    fn serialises_as_ipc_shape() {
        let mut c = on_plan();
        c.unknown_orders = 1;
        let v = serde_json::to_value(c.run()).expect("ser");
        assert_eq!(v["status"], "needs_attention");
        assert_eq!(v["money"], "real");
        assert_eq!(v["mix"]["corePct"], "70");
        assert_eq!(v["reasons"][0]["kind"], "unknown_order");
        assert_eq!(v["reasons"][0]["severity"], "warn");
        assert!(v["reasons"][0].get("instrumentId").is_none());
        assert_eq!(v["reasons"][0]["figures"]["count"], "1");
        assert_eq!(v["at"], "2026-12-10T15:00:00+00:00");
    }

    #[test]
    fn monitor_reports_changes_only() {
        let m = HealthMonitor::new();
        let h = on_plan().run();
        assert!(m.observe(&h), "first value is a change");
        assert!(!m.observe(&h));
        // Figures move but the reasons stay the same: no change.
        let mut c = Case::new(
            "100000",
            vec![pos("VTI", VTI_ID, "70000"), pos("AAPL", AAPL_ID, "12000")],
        );
        let a = c.run();
        assert!(m.observe(&a));
        c.positions = positions(vec![
            pos("VTI", VTI_ID, "70000"),
            pos("AAPL", AAPL_ID, "12100"),
        ]);
        assert!(!m.observe(&c.run()));
        // A new reason, or a status change, is a change.
        c.unknown_orders = 1;
        assert!(m.observe(&c.run()));
        let mut practice = c.run();
        practice.money = Money::Practice;
        assert!(m.observe(&practice));
    }

    #[tokio::test]
    async fn money_comes_from_the_mode_service_not_kv() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use crate::testing::fake_api::FakeApi;

        let store = Arc::new(Db::open_in_memory().expect("db"));
        // A stale/contradicting `kv` row must be ignored: the injected money wins.
        db::kv_set(&store, "mode_state", r#"{"mode":"pro","money":"real"}"#).expect("kv");
        let api = Arc::new(FakeApi::new());
        let real = Arc::new(AtomicBool::new(false));
        let r = real.clone();
        let service = HealthService::new(
            store.clone(),
            api.clone(),
            Arc::new(BroadFunds::new()),
            Arc::new(move || {
                if r.load(Ordering::SeqCst) {
                    Money::Real
                } else {
                    Money::Practice
                }
            }),
            Arc::new(|| None),
            Arc::new(|| Some(1)),
        );
        // Practice without a practice account: no plan → no_plan; accepted plan → unknown.
        let h = service.current(now()).await.expect("health");
        assert_eq!((h.money, h.status), (Money::Practice, HealthStatus::NoPlan));
        let draft = plan::save_draft(&store, &plan("60", "30", "10"), now()).expect("draft");
        plan::accept(&store, draft.version, &draft.created_at, now()).expect("accept");
        let h = service.current(now()).await.expect("health");
        assert_eq!(
            (h.money, h.status),
            (Money::Practice, HealthStatus::Unknown)
        );
        assert!(h.mix.is_none());
        assert!(
            api.calls().is_empty(),
            "practice without an account reads nothing from ClearStreet"
        );
        // The mode service says real: the portfolio is read (and the hook result is kept).
        real.store(true, Ordering::SeqCst);
        let h = service.after_mode_change(now()).await.expect("health");
        assert_eq!(h.money, Money::Real);
        assert!(!api.calls().is_empty());
        assert!(
            api.calls()
                .iter()
                .all(|c| c.method == reqwest::Method::GET && !c.guarded),
            "read-only"
        );
    }

    /// N2-02: with practice money, plan health reads the paper account valued at a fresh
    /// snapshot (read-only), and `after_paper_change` reports only changes.
    #[tokio::test]
    async fn practice_plan_health_comes_from_the_paper_account() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use crate::paper::ledger::{
            self, FillOutcome, NewPaperOrder, PaperOrderType, PaperSide, PaperTimeInForce,
        };
        use crate::testing::fake_api::{AAPL_ID as FAKE_AAPL, FakeApi};

        let store = Arc::new(Db::open_in_memory().expect("db"));
        let api = Arc::new(FakeApi::new().with_snapshots(vec![json!({
            "instrument_id": FAKE_AAPL, "symbol": "AAPL",
            "session": { "ohlv_applicable": true, "previous_close": "100" },
            "last_quote": { "bid": "99.90", "ask": "100.10" },
            "last_trade": { "price": "100", "size": 1 },
            "short_sale_restricted": false
        })]));
        let real = Arc::new(AtomicBool::new(false));
        let r = real.clone();
        let service = HealthService::new(
            store.clone(),
            api.clone(),
            Arc::new(BroadFunds::new()),
            Arc::new(move || {
                if r.load(Ordering::SeqCst) {
                    Money::Real
                } else {
                    Money::Practice
                }
            }),
            Arc::new(|| None),
            Arc::new(|| None),
        );
        let draft = plan::save_draft(&store, &plan("60", "30", "10"), now()).expect("draft");
        plan::accept(&store, draft.version, &draft.created_at, now()).expect("accept");

        // A practice account with only cash: 100 % cash.
        ledger::create_account(&store, dec!(10000), now()).expect("account");
        let h = service.current(now()).await.expect("health");
        assert_eq!(h.money, Money::Practice);
        let mix = h.mix.clone().expect("mix");
        assert_eq!(
            (
                mix.core_pct.as_str(),
                mix.companies_pct.as_str(),
                mix.cash_pct.as_str()
            ),
            ("0", "0", "100")
        );

        // Buy $5,000 of AAPL at 100: half the portfolio in one company.
        let order = ledger::place_order(
            &store,
            &NewPaperOrder {
                draft_json: "{}".into(),
                instrument_id: FAKE_AAPL.into(),
                symbol: "AAPL".into(),
                side: PaperSide::Buy,
                quantity: dec!(50),
                order_type: PaperOrderType::Market,
                limit_price: None,
                time_in_force: PaperTimeInForce::Day,
                guided_plan_id: None,
            },
            now(),
        )
        .expect("order");
        let FillOutcome::Filled(_) =
            ledger::fill_order(&store, &order.id, dec!(100), now()).expect("fill")
        else {
            panic!("filled");
        };
        let h = service
            .after_paper_change(now())
            .await
            .expect("changed: emitted");
        assert_eq!(h.status, HealthStatus::NeedsAttention);
        let mix = h.mix.clone().expect("mix");
        assert_eq!(
            (mix.companies_pct.as_str(), mix.cash_pct.as_str()),
            ("50", "50")
        );
        let over = h
            .reasons
            .iter()
            .find(|r| r.kind == ReasonKind::PositionOverLimit)
            .expect("over the limit");
        assert_eq!(over.symbol.as_deref(), Some("AAPL"));
        assert_eq!(
            over.figures.get("weightPct").map(String::as_str),
            Some("50")
        );
        // Same again: no change, nothing to emit.
        assert!(service.after_paper_change(now()).await.is_none());
        // Real money: practice changes don't emit.
        real.store(true, Ordering::SeqCst);
        assert!(service.after_paper_change(now()).await.is_none());
        assert!(
            api.calls()
                .iter()
                .all(|c| c.method == reqwest::Method::GET && !c.guarded),
            "read-only"
        );
    }

    /// N2-03: an unconfirmed real order on the selected account is an `unknown_order`
    /// reason with real money only; practice health never carries it.
    #[tokio::test]
    async fn practice_health_has_no_unknown_order_from_the_real_account() {
        use std::sync::atomic::{AtomicBool, Ordering};

        use crate::paper::ledger;
        use crate::testing::fake_api::FakeApi;

        let store = Arc::new(Db::open_in_memory().expect("db"));
        db::insert_unknown_order(
            &store,
            &db::UnknownOrder {
                client_order_id: "ip-1".into(),
                account_id: 1,
                draft_json: "{}".into(),
                request_json: "{}".into(),
                summary: "Buy 1 AAPL".into(),
                state: UnknownState::Checking,
                attempts: 0,
                broker_order_id: None,
                last_error: None,
                created_at: now(),
                updated_at: now(),
            },
        )
        .expect("unknown order");
        let api = Arc::new(FakeApi::new());
        let real = Arc::new(AtomicBool::new(false));
        let r = real.clone();
        let service = HealthService::new(
            store.clone(),
            api.clone(),
            Arc::new(BroadFunds::new()),
            Arc::new(move || {
                if r.load(Ordering::SeqCst) {
                    Money::Real
                } else {
                    Money::Practice
                }
            }),
            Arc::new(|| None),
            Arc::new(|| Some(1)),
        );
        let draft = plan::save_draft(&store, &plan("60", "30", "10"), now()).expect("draft");
        plan::accept(&store, draft.version, &draft.created_at, now()).expect("accept");
        ledger::create_account(&store, dec!(10000), now()).expect("account");

        let h = service.current(now()).await.expect("health");
        assert_eq!(h.money, Money::Practice);
        assert!(
            !kinds(&h).contains(&ReasonKind::UnknownOrder),
            "practice health must not report the real account's unknown orders"
        );

        real.store(true, Ordering::SeqCst);
        let h = service.current(now()).await.expect("health");
        assert_eq!(h.money, Money::Real);
        assert!(kinds(&h).contains(&ReasonKind::UnknownOrder));
    }

    #[tokio::test]
    async fn after_poll_skips_while_one_is_in_flight_and_drops_stale_money() {
        use std::sync::atomic::AtomicUsize;

        use crate::testing::fake_api::FakeApi;

        let store = Arc::new(Db::open_in_memory().expect("db"));
        let balances = balances("100000");
        // Real for the first two reads of the money (start of the poll), then the user
        // switches to Practice while the health is being computed.
        let reads = Arc::new(AtomicUsize::new(0));
        let r = reads.clone();
        let service = HealthService::new(
            store,
            Arc::new(FakeApi::new()),
            Arc::new(BroadFunds::new()),
            Arc::new(move || {
                if r.fetch_add(1, Ordering::SeqCst) < 2 {
                    Money::Real
                } else {
                    Money::Practice
                }
            }),
            Arc::new(|| None),
            Arc::new(|| Some(19816)),
        );
        let stale = service
            .after_poll(19816, balances.clone(), vec![], now())
            .await
            .expect("poll");
        assert_eq!(
            stale, None,
            "computed for real money, but money is now practice"
        );
        assert!(
            reads.load(Ordering::SeqCst) >= 3,
            "money re-read before emitting"
        );

        // A second poll while one is computing is skipped (no task pile-up).
        reads.store(0, Ordering::SeqCst);
        service.poll_in_flight.store(true, Ordering::SeqCst);
        let skipped = service
            .after_poll(19816, balances.clone(), vec![], now())
            .await
            .expect("poll");
        assert_eq!(skipped, None);
        assert_eq!(reads.load(Ordering::SeqCst), 0, "skipped before any work");
        service.poll_in_flight.store(false, Ordering::SeqCst);
        // Free again: computes (money reads Real twice, then Practice → stale again, but
        // the guard was released after the first poll).
        let _ = service
            .after_poll(19816, balances, vec![], now())
            .await
            .expect("poll");
        assert!(
            !service.poll_in_flight.load(Ordering::SeqCst),
            "guard released"
        );
        assert!(reads.load(Ordering::SeqCst) >= 1);
    }

    #[test]
    fn pct1_never_prints_negative_zero() {
        assert_eq!(pct1(dec!(-0.04)), "0");
        assert_eq!(pct1(dec!(14.25)), "14.3");
        assert_eq!(pct1(dec!(10.00)), "10");
    }
}
