//! Client-side alert rules (docs/PLAN.md §6.9, docs/TASKS.md P5-03).
//!
//! Rules live in SQLite (`alert_rules`, DB_SCHEMA.md). The engine keeps them in memory and
//! checks the enabled ones against every `market-data` poll (price / % move rules) and
//! every `position-update` poll (position P&L rules). A rule **fires** when its condition
//! is met while it is *armed*:
//!
//! - `once`: fires one time, then is disabled (`db::mark_alert_fired` does both).
//! - `every_time`: fires, then disarms; it re-arms only after a poll where the condition
//!   was false (hysteresis), so a price sitting above the line fires once, not every 3 s.
//!
//! Firing = persist last-fired (`mark_alert_fired`), then the `alert-fired` event and an OS
//! notification (both done by the [`AlertDeliver`] callback wired in `lib.rs`).
//!
//! Alerts only ever **notify**. Nothing here can place, cancel or change an order: the
//! engine has no API client at all.
//!
//! Every comparison is on `rust_decimal::Decimal` (CLAUDE.md rule 3).

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::clearstreet::models::{MarketDataSnapshot, Position};
use crate::db::{self, AlertKind, AlertRepeat, AlertRule, Db};
use crate::error::AppError;
use crate::orders::draft::{parse_decimal, significant_decimals};
use crate::pollers::quotes::QuoteSubscriptions;
use crate::pollers::{PollerHub, PollerKind};

/// Quote-subscription owner for the instruments that enabled alert rules watch.
pub const QUOTE_OWNER: &str = "alerts";

/// Most rules we keep (bounds the quote subscription and the per-poll work).
pub const MAX_ALERTS: usize = 200;

/// Longest instrument id / symbol we accept (UUIDs are 36, OSI symbols 21).
const MAX_ID_LEN: usize = 64;

/// Title of the OS notification.
pub const NOTIFICATION_TITLE: &str = "InvestPro alert";

// ---------------------------------------------------------------------------------------
// Pure rule logic
// ---------------------------------------------------------------------------------------

fn is_market_kind(kind: AlertKind) -> bool {
    matches!(
        kind,
        AlertKind::PriceAbove | AlertKind::PriceBelow | AlertKind::PctMove
    )
}

/// The price a price rule compares: the last trade, else the quote midpoint.
pub fn snapshot_price(s: &MarketDataSnapshot) -> Option<Decimal> {
    s.last_trade
        .as_ref()
        .map(|t| t.price)
        .or_else(|| s.last_quote.as_ref().and_then(|q| q.midpoint))
}

/// Today's move in percent ("2.2780" = 2.278 %): the session's `change_percent`, else
/// computed from [`snapshot_price`] and `previous_close`.
pub fn snapshot_change_pct(s: &MarketDataSnapshot) -> Option<Decimal> {
    if let Some(p) = s.session.change_percent {
        return Some(p);
    }
    let price = snapshot_price(s)?;
    let prev = s.session.previous_close?;
    if prev.is_zero() {
        return None;
    }
    (price - prev)
        .checked_mul(Decimal::ONE_HUNDRED)?
        .checked_div(prev)
}

/// Unrealized P&L of the position in `instrument_id`, or of the whole portfolio (sum of
/// every position's `unrealized_pnl`) when `None`. `None` when there is nothing to compare
/// (no such position, or no position reports a P&L).
pub fn position_pnl(instrument_id: Option<&str>, positions: &[Position]) -> Option<Decimal> {
    match instrument_id {
        Some(id) => positions
            .iter()
            .find(|p| p.instrument_id == id)
            .and_then(|p| p.unrealized_pnl),
        None => {
            let mut values = positions.iter().filter_map(|p| p.unrealized_pnl).peekable();
            values.peek()?;
            values.try_fold(Decimal::ZERO, |acc, v| acc.checked_add(v))
        }
    }
}

/// Whether `observed` meets the rule. "Above"/"below" include the threshold itself; a
/// `pct_move` rule matches a move of at least `threshold` % either way.
pub fn condition_met(kind: AlertKind, threshold: Decimal, observed: Decimal) -> bool {
    match kind {
        AlertKind::PriceAbove | AlertKind::PositionPnlAbove => observed >= threshold,
        AlertKind::PriceBelow | AlertKind::PositionPnlBelow => observed <= threshold,
        AlertKind::PctMove => observed.abs() >= threshold.abs(),
    }
}

/// One evaluation of one rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub fire: bool,
    /// Armed for the next poll.
    pub armed: bool,
}

/// Hysteresis: fire only when the condition is met while armed; re-arm only after a poll
/// where it was not met. `met: None` (no data for this rule in this poll) changes nothing.
pub fn step(armed: bool, met: Option<bool>) -> Step {
    match met {
        None => Step { fire: false, armed },
        Some(false) => Step {
            fire: false,
            armed: true,
        },
        Some(true) => Step {
            fire: armed,
            armed: false,
        },
    }
}

/// Two decimals, half away from zero (like `roundHalfUp` in `src/lib/format.ts`).
fn round2(v: Decimal) -> Decimal {
    v.round_dp_with_strategy(2, rust_decimal::RoundingStrategy::MidpointAwayFromZero)
}

fn signed_pct(v: Decimal) -> String {
    let r = round2(v);
    if r.is_sign_positive() && !r.is_zero() {
        format!("+{r:.2}")
    } else {
        format!("{r:.2}")
    }
}

/// What the notification and the live region say. Symbols are kept exactly (OSI spaces).
pub fn fire_message(rule: &AlertRule, observed: Decimal) -> String {
    let who = match (&rule.symbol, &rule.instrument_id) {
        (Some(s), _) if !s.trim().is_empty() => s.clone(),
        (_, Some(id)) => id.clone(),
        _ => "Portfolio".to_string(),
    };
    let v = &rule.value;
    match rule.kind {
        AlertKind::PriceAbove => format!("{who} is at {observed}, above {v}."),
        AlertKind::PriceBelow => format!("{who} is at {observed}, below {v}."),
        AlertKind::PctMove => format!(
            "{who} moved {}% today (alert at {v}%).",
            signed_pct(observed)
        ),
        AlertKind::PositionPnlAbove => {
            format!("{who} P&L is {:.2}, above {v}.", round2(observed))
        }
        AlertKind::PositionPnlBelow => {
            format!("{who} P&L is {:.2}, below {v}.", round2(observed))
        }
    }
}

/// A rule that fired in this poll.
#[derive(Debug, Clone, PartialEq)]
pub struct Firing {
    pub alert_id: String,
    pub observed: Decimal,
    pub at: DateTime<Utc>,
    pub message: String,
    /// True when this was a `once` rule (now disabled).
    pub disabled: bool,
}

struct Tracked {
    rule: AlertRule,
    threshold: Decimal,
    armed: bool,
}

/// In-memory rules plus each rule's armed flag. No IO.
#[derive(Default)]
pub struct AlertEngine {
    rules: BTreeMap<String, Tracked>,
}

impl AlertEngine {
    /// Loads stored rules. A rule that has fired before starts **disarmed**, so restarting
    /// the app while a price is still past the line doesn't fire it again; it re-arms the
    /// first time the condition is false. Rows with an unreadable value are skipped.
    pub fn new(rules: Vec<AlertRule>) -> Self {
        let mut engine = Self::default();
        for rule in rules {
            let armed = rule.last_fired_at.is_none();
            engine.insert(rule, armed);
        }
        engine
    }

    fn insert(&mut self, rule: AlertRule, armed: bool) {
        match parse_decimal(&rule.value) {
            Some(threshold) => {
                self.rules.insert(
                    rule.id.clone(),
                    Tracked {
                        rule,
                        threshold,
                        armed,
                    },
                );
            }
            None => {
                tracing::warn!(alert_id = %rule.id, "skipping alert rule with an unreadable value");
                self.rules.remove(&rule.id);
            }
        }
    }

    /// Adds or replaces a rule after the user saved it. It starts armed: an edited rule
    /// whose condition already holds fires on the next poll.
    pub fn upsert(&mut self, rule: AlertRule) {
        self.insert(rule, true);
    }

    pub fn remove(&mut self, id: &str) {
        self.rules.remove(id);
    }

    pub fn len(&self) -> usize {
        self.rules.len()
    }

    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// Instrument ids watched by enabled price / % move rules (sorted, unique).
    pub fn quote_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .rules
            .values()
            .filter(|t| t.rule.enabled && is_market_kind(t.rule.kind))
            .filter_map(|t| t.rule.instrument_id.clone())
            .collect();
        ids.sort();
        ids.dedup();
        ids
    }

    fn observe<F>(&mut self, market: bool, now: DateTime<Utc>, observe: F) -> Vec<Firing>
    where
        F: Fn(&AlertRule) -> Option<Decimal>,
    {
        let mut out = Vec::new();
        for t in self.rules.values_mut() {
            if !t.rule.enabled || is_market_kind(t.rule.kind) != market {
                continue;
            }
            let observed = observe(&t.rule);
            let s = step(
                t.armed,
                observed.map(|o| condition_met(t.rule.kind, t.threshold, o)),
            );
            t.armed = s.armed;
            let Some(observed) = observed.filter(|_| s.fire) else {
                continue;
            };
            let disabled = t.rule.repeat == AlertRepeat::Once;
            if disabled {
                t.rule.enabled = false;
            }
            t.rule.last_fired_at = Some(now);
            t.rule.last_value = Some(observed.to_string());
            out.push(Firing {
                alert_id: t.rule.id.clone(),
                observed,
                at: now,
                message: fire_message(&t.rule, observed),
                disabled,
            });
        }
        out
    }

    /// Checks price and % move rules against one `market-data` poll.
    pub fn observe_snapshots(
        &mut self,
        snapshots: &[MarketDataSnapshot],
        now: DateTime<Utc>,
    ) -> Vec<Firing> {
        let by_id: HashMap<&str, &MarketDataSnapshot> = snapshots
            .iter()
            .map(|s| (s.instrument_id.as_str(), s))
            .collect();
        self.observe(true, now, |rule| {
            let snap = by_id.get(rule.instrument_id.as_deref()?)?;
            match rule.kind {
                AlertKind::PctMove => snapshot_change_pct(snap),
                _ => snapshot_price(snap),
            }
        })
    }

    /// Checks position P&L rules against one `position-update` poll.
    pub fn observe_positions(&mut self, positions: &[Position], now: DateTime<Utc>) -> Vec<Firing> {
        self.observe(false, now, |rule| {
            position_pnl(rule.instrument_id.as_deref(), positions)
        })
    }
}

// ---------------------------------------------------------------------------------------
// IPC shapes (docs/IPC.md `commands/alerts.rs`)
// ---------------------------------------------------------------------------------------

/// `AlertRule` as the UI sees it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertRuleDto {
    pub id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub instrument_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    pub kind: String,
    /// Decimal string.
    pub value: String,
    pub repeat: String,
    pub enabled: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_fired_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_value: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

impl From<&AlertRule> for AlertRuleDto {
    fn from(r: &AlertRule) -> Self {
        Self {
            id: r.id.clone(),
            instrument_id: r.instrument_id.clone(),
            symbol: r.symbol.clone(),
            kind: r.kind.as_str().to_string(),
            value: r.value.clone(),
            repeat: r.repeat.as_str().to_string(),
            enabled: r.enabled,
            last_fired_at: r.last_fired_at.map(db::ts),
            last_value: r.last_value.clone(),
            created_at: db::ts(r.created_at),
            updated_at: db::ts(r.updated_at),
        }
    }
}

fn default_enabled() -> bool {
    true
}

/// `save_alert` input. No `id` creates a rule; an `id` replaces that rule's definition
/// (its last-fired data and creation time are kept).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertRuleInput {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub instrument_id: Option<String>,
    #[serde(default)]
    pub symbol: Option<String>,
    pub kind: String,
    pub value: String,
    pub repeat: String,
    #[serde(default = "default_enabled")]
    pub enabled: bool,
}

/// Payload of the `alert-fired` event (docs/IPC.md § Events).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertFiredEvent {
    pub alert_id: String,
    pub message: String,
    pub at: String,
}

/// Field messages (mirrored in `src/features/alerts/schema.ts`).
pub mod msg {
    pub const KIND: &str = "Choose an alert type.";
    pub const REPEAT: &str = "Choose once or every time.";
    pub const VALUE: &str = "Enter a number.";
    pub const PRICE_POSITIVE: &str = "Enter a price greater than 0.";
    pub const PCT_POSITIVE: &str = "Enter a percentage greater than 0.";
    pub const PRICE_DECIMALS: &str = "Use at most 4 decimal places.";
    pub const TWO_DECIMALS: &str = "Use at most 2 decimal places.";
    pub const INSTRUMENT: &str = "Choose a symbol.";
    pub const SYMBOL: &str = "That isn't a valid symbol.";
    pub const NOT_FOUND: &str = "This alert no longer exists.";
    pub const TOO_MANY: &str = "You have the maximum of 200 alerts. Delete one first.";
}

fn valid_text(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= MAX_ID_LEN && !s.chars().any(char::is_control)
}

/// The checked parts of an [`AlertRuleInput`].
#[derive(Debug, Clone, PartialEq)]
pub struct ValidInput {
    pub kind: AlertKind,
    pub repeat: AlertRepeat,
    /// Canonical decimal string of the threshold.
    pub value: String,
    pub instrument_id: Option<String>,
    pub symbol: Option<String>,
}

/// Input checks (Rust is authoritative; the form repeats them). Ids and symbols are never
/// trimmed (OSI symbols keep their spaces, CLAUDE.md rule 6).
pub fn validate_input(input: &AlertRuleInput) -> Result<ValidInput, AppError> {
    let mut details = BTreeMap::new();
    let kind = AlertKind::parse(&input.kind).ok();
    if kind.is_none() {
        details.insert("kind".to_string(), msg::KIND.to_string());
    }
    let repeat = AlertRepeat::parse(&input.repeat).ok();
    if repeat.is_none() {
        details.insert("repeat".to_string(), msg::REPEAT.to_string());
    }

    let value = parse_decimal(&input.value);
    let decimals = significant_decimals(&input.value).unwrap_or(0);
    match (kind, value) {
        (_, None) => {
            details.insert("value".to_string(), msg::VALUE.to_string());
        }
        (Some(AlertKind::PriceAbove | AlertKind::PriceBelow), Some(v)) => {
            if v <= Decimal::ZERO {
                details.insert("value".to_string(), msg::PRICE_POSITIVE.to_string());
            } else if decimals > 4 {
                details.insert("value".to_string(), msg::PRICE_DECIMALS.to_string());
            }
        }
        (Some(AlertKind::PctMove), Some(v)) => {
            if v <= Decimal::ZERO {
                details.insert("value".to_string(), msg::PCT_POSITIVE.to_string());
            } else if decimals > 2 {
                details.insert("value".to_string(), msg::TWO_DECIMALS.to_string());
            }
        }
        (Some(_), Some(_)) if decimals > 2 => {
            details.insert("value".to_string(), msg::TWO_DECIMALS.to_string());
        }
        _ => {}
    }

    // A blank instrument id means "none" (portfolio-level P&L rule).
    let instrument_id = input
        .instrument_id
        .clone()
        .filter(|id| !id.trim().is_empty());
    let mut symbol = None;
    match &instrument_id {
        Some(id) => {
            if !valid_text(id) {
                details.insert("instrumentId".to_string(), msg::INSTRUMENT.to_string());
            }
            match &input.symbol {
                Some(s) if valid_text(s) => symbol = Some(s.clone()),
                _ => {
                    details.insert("symbol".to_string(), msg::SYMBOL.to_string());
                }
            }
        }
        None => {
            if kind.is_some_and(is_market_kind) {
                details.insert("instrumentId".to_string(), msg::INSTRUMENT.to_string());
            }
        }
    }

    if let Some(id) = &input.id
        && !valid_text(id)
    {
        details.insert("id".to_string(), msg::NOT_FOUND.to_string());
    }

    match (kind, repeat, value) {
        (Some(kind), Some(repeat), Some(v)) if details.is_empty() => Ok(ValidInput {
            kind,
            repeat,
            value: v.to_string(),
            instrument_id,
            symbol,
        }),
        _ => Err(AppError::validation(details)),
    }
}

// ---------------------------------------------------------------------------------------
// Service: engine + database + delivery
// ---------------------------------------------------------------------------------------

/// Sends one fired alert to the user: the `alert-fired` event and (if the setting is on)
/// an OS notification. Wired in `lib.rs`; tests record calls.
pub type AlertDeliver = Arc<dyn Fn(&AlertFiredEvent) + Send + Sync>;

pub struct AlertService {
    db: Arc<Db>,
    engine: Mutex<AlertEngine>,
    deliver: AlertDeliver,
    subs: Arc<QuoteSubscriptions>,
    hub: Arc<PollerHub>,
}

impl AlertService {
    /// Loads the stored rules (blocking DB read: call from setup or a blocking task) and
    /// subscribes their instruments to the quote poller.
    pub fn load(
        db: Arc<Db>,
        deliver: AlertDeliver,
        subs: Arc<QuoteSubscriptions>,
        hub: Arc<PollerHub>,
    ) -> Result<Self, AppError> {
        let rules = db::list_alerts(&db)?;
        let service = Self {
            db,
            engine: Mutex::new(AlertEngine::new(rules)),
            deliver,
            subs,
            hub,
        };
        service.sync_subscriptions();
        Ok(service)
    }

    fn engine(&self) -> MutexGuard<'_, AlertEngine> {
        // Holds only plain data; a poisoned lock still has consistent rules.
        self.engine.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Points the `"alerts"` quote subscription at the enabled market rules' instruments;
    /// polls at once when one is new.
    fn sync_subscriptions(&self) {
        let ids = self.engine().quote_ids();
        if self.subs.set(QUOTE_OWNER, ids) {
            self.hub.trigger(PollerKind::Quotes);
        }
    }

    /// Called with every `market-data` poll. Returns the task delivering any fires (tests
    /// await it; the poller ignores it).
    pub fn on_market_data(
        &self,
        snapshots: &[MarketDataSnapshot],
    ) -> Option<tokio::task::JoinHandle<()>> {
        let firings = self.engine().observe_snapshots(snapshots, Utc::now());
        self.dispatch(firings)
    }

    /// Called with every `position-update` poll.
    pub fn on_positions(&self, positions: &[Position]) -> Option<tokio::task::JoinHandle<()>> {
        let firings = self.engine().observe_positions(positions, Utc::now());
        self.dispatch(firings)
    }

    /// Persists each fire, then delivers it (so a UI refetch after the event sees it).
    /// SQLite is blocking IO: done on a blocking thread, never on the async runtime.
    fn dispatch(&self, firings: Vec<Firing>) -> Option<tokio::task::JoinHandle<()>> {
        if firings.is_empty() {
            return None;
        }
        if firings.iter().any(|f| f.disabled) {
            self.sync_subscriptions();
        }
        let db = self.db.clone();
        let deliver = self.deliver.clone();
        let work = move || {
            for f in firings {
                let at = db::ts(f.at);
                if let Err(e) = db::mark_alert_fired(&db, &f.alert_id, &at, &f.observed.to_string())
                {
                    tracing::error!(alert_id = %f.alert_id, error = %e.message, "couldn't record alert fire");
                }
                tracing::info!(alert_id = %f.alert_id, "alert fired");
                deliver(&AlertFiredEvent {
                    alert_id: f.alert_id,
                    message: f.message,
                    at,
                });
            }
        };
        match tokio::runtime::Handle::try_current() {
            Ok(rt) => Some(rt.spawn_blocking(work)),
            Err(_) => {
                work();
                None
            }
        }
    }

    /// `list_alerts` (blocking).
    pub fn list(&self) -> Result<Vec<AlertRuleDto>, AppError> {
        Ok(db::list_alerts(&self.db)?
            .iter()
            .map(AlertRuleDto::from)
            .collect())
    }

    /// `save_alert` (blocking).
    pub fn save(
        &self,
        input: &AlertRuleInput,
        now: DateTime<Utc>,
    ) -> Result<AlertRuleDto, AppError> {
        let valid = validate_input(input)?;
        let existing = db::list_alerts(&self.db)?;
        let rule = match &input.id {
            Some(id) => {
                let Some(old) = existing.into_iter().find(|r| &r.id == id) else {
                    let mut details = BTreeMap::new();
                    details.insert("id".to_string(), msg::NOT_FOUND.to_string());
                    return Err(AppError::validation(details));
                };
                AlertRule {
                    instrument_id: valid.instrument_id,
                    symbol: valid.symbol,
                    kind: valid.kind,
                    value: valid.value,
                    repeat: valid.repeat,
                    enabled: input.enabled,
                    updated_at: now,
                    ..old
                }
            }
            None => {
                if existing.len() >= MAX_ALERTS {
                    let mut details = BTreeMap::new();
                    details.insert("kind".to_string(), msg::TOO_MANY.to_string());
                    return Err(AppError::validation(details));
                }
                AlertRule {
                    id: uuid::Uuid::now_v7().to_string(),
                    instrument_id: valid.instrument_id,
                    symbol: valid.symbol,
                    kind: valid.kind,
                    value: valid.value,
                    repeat: valid.repeat,
                    enabled: input.enabled,
                    last_fired_at: None,
                    last_value: None,
                    created_at: now,
                    updated_at: now,
                }
            }
        };
        db::upsert_alert(&self.db, &rule)?;
        let dto = AlertRuleDto::from(&rule);
        self.engine().upsert(rule);
        self.sync_subscriptions();
        Ok(dto)
    }

    /// `delete_alert` (blocking). Deleting an unknown id is not an error.
    pub fn delete(&self, id: &str) -> Result<(), AppError> {
        db::delete_alert(&self.db, id)?;
        self.engine().remove(id);
        self.sync_subscriptions();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::str::FromStr;

    use serde_json::json;

    use super::*;
    use crate::pollers::HealthEmitter;

    const AAPL: &str = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";

    fn d(s: &str) -> Decimal {
        Decimal::from_str(s).expect("decimal")
    }

    fn t(secs: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_800_000_000 + secs, 0).expect("time")
    }

    fn rule(id: &str, kind: AlertKind, value: &str, repeat: AlertRepeat) -> AlertRule {
        let (instrument_id, symbol) = match kind {
            AlertKind::PositionPnlAbove | AlertKind::PositionPnlBelow if id.starts_with("pf") => {
                (None, None)
            }
            _ => (Some(AAPL.to_string()), Some("AAPL".to_string())),
        };
        AlertRule {
            id: id.into(),
            instrument_id,
            symbol,
            kind,
            value: value.into(),
            repeat,
            enabled: true,
            last_fired_at: None,
            last_value: None,
            created_at: t(0),
            updated_at: t(0),
        }
    }

    fn snap(id: &str, last: Option<&str>, change_pct: Option<&str>) -> MarketDataSnapshot {
        serde_json::from_value(json!({
            "instrument_id": id,
            "symbol": "AAPL",
            "session": {
                "ohlv_applicable": true,
                "previous_close": "200.00",
                "change_percent": change_pct,
            },
            "last_trade": last.map(|p| json!({ "price": p, "size": 100 })),
            "last_quote": { "midpoint": "199.00" },
            "short_sale_restricted": false,
        }))
        .expect("snapshot")
    }

    fn pos(id: &str, pnl: Option<&str>) -> Position {
        serde_json::from_value(json!({
            "account_id": 19816,
            "instrument_id": id,
            "instrument_type": "COMMON_STOCK",
            "symbol": "AAPL",
            "position_type": "LONG",
            "quantity": "10",
            "available_quantity": "10",
            "market_value": "2000.00",
            "unrealized_pnl": pnl,
        }))
        .expect("position")
    }

    fn prices(engine: &mut AlertEngine, seq: &[&str]) -> Vec<bool> {
        seq.iter()
            .enumerate()
            .map(|(i, p)| {
                !engine
                    .observe_snapshots(&[snap(AAPL, Some(p), None)], t(i as i64))
                    .is_empty()
            })
            .collect()
    }

    #[test]
    fn price_source_is_last_trade_then_midpoint() {
        assert_eq!(
            snapshot_price(&snap(AAPL, Some("210.12"), None)),
            Some(d("210.12"))
        );
        assert_eq!(snapshot_price(&snap(AAPL, None, None)), Some(d("199.00")));
    }

    #[test]
    fn change_pct_uses_session_value_else_previous_close() {
        assert_eq!(
            snapshot_change_pct(&snap(AAPL, Some("1.00"), Some("2.2780"))),
            Some(d("2.2780"))
        );
        // (210 - 200) / 200 = 5 %
        assert_eq!(
            snapshot_change_pct(&snap(AAPL, Some("210.00"), None)),
            Some(d("5"))
        );
    }

    #[test]
    fn conditions_are_inclusive_and_exact() {
        assert!(condition_met(AlertKind::PriceAbove, d("215.00"), d("215")));
        assert!(!condition_met(
            AlertKind::PriceAbove,
            d("215.00"),
            d("214.9999")
        ));
        assert!(condition_met(AlertKind::PriceBelow, d("200"), d("200.00")));
        assert!(!condition_met(
            AlertKind::PriceBelow,
            d("200"),
            d("200.0001")
        ));
        assert!(condition_met(AlertKind::PctMove, d("5"), d("-5.01")));
        assert!(condition_met(AlertKind::PctMove, d("5"), d("5")));
        assert!(!condition_met(AlertKind::PctMove, d("5"), d("4.99")));
        assert!(condition_met(
            AlertKind::PositionPnlAbove,
            d("1000"),
            d("1000.01")
        ));
        assert!(condition_met(
            AlertKind::PositionPnlBelow,
            d("-500"),
            d("-600")
        ));
        assert!(!condition_met(
            AlertKind::PositionPnlBelow,
            d("-500"),
            d("-499.99")
        ));
    }

    #[test]
    fn step_is_the_hysteresis_table() {
        assert_eq!(
            step(true, Some(true)),
            Step {
                fire: true,
                armed: false
            }
        );
        assert_eq!(
            step(false, Some(true)),
            Step {
                fire: false,
                armed: false
            }
        );
        assert_eq!(
            step(false, Some(false)),
            Step {
                fire: false,
                armed: true
            }
        );
        assert_eq!(
            step(true, Some(false)),
            Step {
                fire: false,
                armed: true
            }
        );
        assert_eq!(
            step(false, None),
            Step {
                fire: false,
                armed: false
            }
        );
        assert_eq!(
            step(true, None),
            Step {
                fire: false,
                armed: true
            }
        );
    }

    #[test]
    fn price_above_once_fires_then_disables() {
        let mut e = AlertEngine::new(vec![rule(
            "a",
            AlertKind::PriceAbove,
            "215.00",
            AlertRepeat::Once,
        )]);
        assert_eq!(
            prices(&mut e, &["214.99", "215.10", "214.00", "216.00"]),
            [false, true, false, false]
        );
        assert!(
            e.quote_ids().is_empty(),
            "a disabled rule no longer needs quotes"
        );
    }

    #[test]
    fn price_below_once_fires_once() {
        let mut e = AlertEngine::new(vec![rule(
            "b",
            AlertKind::PriceBelow,
            "200",
            AlertRepeat::Once,
        )]);
        assert_eq!(
            prices(&mut e, &["201", "199.99", "199", "201", "198"]),
            [false, true, false, false, false]
        );
    }

    #[test]
    fn every_time_rearms_only_after_the_condition_was_false() {
        let mut e = AlertEngine::new(vec![rule(
            "c",
            AlertKind::PriceAbove,
            "215",
            AlertRepeat::EveryTime,
        )]);
        // Stays above for three polls → one fire; dips → re-arms; crosses again → fires.
        assert_eq!(
            prices(
                &mut e,
                &["216", "217", "218", "214", "215", "215.5", "210", "220"]
            ),
            [true, false, false, false, true, false, false, true]
        );
        assert_eq!(e.quote_ids(), vec![AAPL.to_string()]);
    }

    #[test]
    fn missing_data_neither_fires_nor_rearms() {
        let mut e = AlertEngine::new(vec![rule(
            "c",
            AlertKind::PriceAbove,
            "215",
            AlertRepeat::EveryTime,
        )]);
        assert!(
            !e.observe_snapshots(&[snap(AAPL, Some("216"), None)], t(0))
                .is_empty()
        );
        // A poll without this instrument is not "condition false".
        assert!(
            e.observe_snapshots(&[snap("other", Some("1"), None)], t(1))
                .is_empty()
        );
        assert!(
            e.observe_snapshots(&[snap(AAPL, Some("216"), None)], t(2))
                .is_empty()
        );
    }

    #[test]
    fn pct_move_matches_either_direction() {
        let mut e = AlertEngine::new(vec![rule(
            "p",
            AlertKind::PctMove,
            "5",
            AlertRepeat::EveryTime,
        )]);
        let seq = [
            Some("4.99"),
            Some("-5.20"),
            Some("-6"),
            Some("0"),
            Some("5"),
        ];
        let fired: Vec<bool> = seq
            .iter()
            .enumerate()
            .map(|(i, pct)| {
                !e.observe_snapshots(&[snap(AAPL, Some("1"), *pct)], t(i as i64))
                    .is_empty()
            })
            .collect();
        assert_eq!(fired, [false, true, false, false, true]);
    }

    #[test]
    fn position_pnl_rules_for_one_position_and_the_portfolio() {
        let mut e = AlertEngine::new(vec![
            rule(
                "above",
                AlertKind::PositionPnlAbove,
                "1000",
                AlertRepeat::EveryTime,
            ),
            rule(
                "pf-below",
                AlertKind::PositionPnlBelow,
                "-500",
                AlertRepeat::Once,
            ),
        ]);
        let other = "b2b3b4b5-c2c3-d2d3-e2e3-e4e5e6e7e8e9";
        let poll = |e: &mut AlertEngine, aapl: &str, xle: &str, i| {
            let mut ids: Vec<String> = e
                .observe_positions(&[pos(AAPL, Some(aapl)), pos(other, Some(xle))], t(i))
                .into_iter()
                .map(|f| f.alert_id)
                .collect();
            ids.sort();
            ids
        };
        assert!(poll(&mut e, "900", "0", 0).is_empty());
        assert_eq!(poll(&mut e, "1000", "0", 1), ["above"]);
        assert!(
            poll(&mut e, "1200", "0", 2).is_empty(),
            "no re-fire while still above"
        );
        // Portfolio total 100 + (-700) = -600 ≤ -500.
        assert_eq!(poll(&mut e, "100", "-700", 3), ["pf-below"]);
        assert_eq!(
            poll(&mut e, "1500", "-2000", 4),
            ["above"],
            "re-armed by the dip"
        );
        // Market rules ignore positions and vice versa.
        assert!(e.quote_ids().is_empty());
    }

    #[test]
    fn position_pnl_needs_data() {
        assert_eq!(position_pnl(Some(AAPL), &[]), None);
        assert_eq!(position_pnl(None, &[]), None);
        assert_eq!(position_pnl(None, &[pos(AAPL, None)]), None);
        assert_eq!(
            position_pnl(None, &[pos(AAPL, Some("10.50")), pos("x", Some("-0.25"))]),
            Some(d("10.25"))
        );
    }

    #[test]
    fn fired_rules_start_disarmed_after_restart_and_disabled_rules_are_ignored() {
        let mut fired = rule("f", AlertKind::PriceAbove, "215", AlertRepeat::EveryTime);
        fired.last_fired_at = Some(t(0));
        let mut off = rule("off", AlertKind::PriceAbove, "1", AlertRepeat::EveryTime);
        off.enabled = false;
        let mut e = AlertEngine::new(vec![fired, off]);
        assert_eq!(prices(&mut e, &["216", "214", "216"]), [false, false, true]);
    }

    #[test]
    fn upsert_rearms_and_remove_forgets() {
        let mut e = AlertEngine::new(vec![rule(
            "c",
            AlertKind::PriceAbove,
            "215",
            AlertRepeat::EveryTime,
        )]);
        assert_eq!(prices(&mut e, &["216", "216"]), [true, false]);
        e.upsert(rule(
            "c",
            AlertKind::PriceAbove,
            "215.50",
            AlertRepeat::EveryTime,
        ));
        assert_eq!(prices(&mut e, &["216"]), [true]);
        e.remove("c");
        assert!(e.is_empty());
        assert_eq!(prices(&mut e, &["300"]), [false]);
    }

    #[test]
    fn messages_keep_the_symbol_and_values() {
        let r = rule("a", AlertKind::PriceAbove, "215.00", AlertRepeat::Once);
        assert_eq!(
            fire_message(&r, d("215.10")),
            "AAPL is at 215.10, above 215.00."
        );
        let r = rule("a", AlertKind::PctMove, "5", AlertRepeat::Once);
        assert_eq!(
            fire_message(&r, d("5.123")),
            "AAPL moved +5.12% today (alert at 5%)."
        );
        assert_eq!(
            fire_message(&r, d("-6")),
            "AAPL moved -6.00% today (alert at 5%)."
        );
        let r = rule("pf", AlertKind::PositionPnlBelow, "-500", AlertRepeat::Once);
        assert_eq!(
            fire_message(&r, d("-612.345")),
            "Portfolio P&L is -612.35, below -500."
        );
        let mut r = rule("o", AlertKind::PriceBelow, "1.5", AlertRepeat::Once);
        r.symbol = Some("TSLA  270115C00250000".into());
        assert_eq!(
            fire_message(&r, d("1.25")),
            "TSLA  270115C00250000 is at 1.25, below 1.5."
        );
    }

    fn input(kind: &str, value: &str) -> AlertRuleInput {
        AlertRuleInput {
            id: None,
            instrument_id: Some(AAPL.into()),
            symbol: Some("AAPL".into()),
            kind: kind.into(),
            value: value.into(),
            repeat: "once".into(),
            enabled: true,
        }
    }

    fn field_error(input: &AlertRuleInput, field: &str) -> Option<String> {
        validate_input(input)
            .err()
            .and_then(|e| e.details)
            .and_then(|d| d.get(field).cloned())
    }

    #[test]
    fn validation_rules() {
        let ok = validate_input(&input("price_above", "215.5")).expect("valid");
        assert_eq!(ok.value, "215.5");
        assert_eq!(ok.kind, AlertKind::PriceAbove);

        assert_eq!(
            field_error(&input("nope", "1"), "kind").as_deref(),
            Some(msg::KIND)
        );
        let mut bad_repeat = input("price_above", "1");
        bad_repeat.repeat = "always".into();
        assert_eq!(
            field_error(&bad_repeat, "repeat").as_deref(),
            Some(msg::REPEAT)
        );
        assert_eq!(
            field_error(&input("price_above", "1e3"), "value").as_deref(),
            Some(msg::VALUE)
        );
        assert_eq!(
            field_error(&input("price_above", "0"), "value").as_deref(),
            Some(msg::PRICE_POSITIVE)
        );
        assert_eq!(
            field_error(&input("price_below", "1.23456"), "value").as_deref(),
            Some(msg::PRICE_DECIMALS)
        );
        assert_eq!(
            field_error(&input("pct_move", "-5"), "value").as_deref(),
            Some(msg::PCT_POSITIVE)
        );
        assert_eq!(
            field_error(&input("pct_move", "5.123"), "value").as_deref(),
            Some(msg::TWO_DECIMALS)
        );
        assert!(validate_input(&input("position_pnl_below", "-500.25")).is_ok());
        assert_eq!(
            field_error(&input("position_pnl_above", "1.001"), "value").as_deref(),
            Some(msg::TWO_DECIMALS)
        );

        // Market rules need an instrument; P&L rules may be portfolio-wide.
        let mut no_inst = input("price_above", "1");
        no_inst.instrument_id = Some("  ".into());
        assert_eq!(
            field_error(&no_inst, "instrumentId").as_deref(),
            Some(msg::INSTRUMENT)
        );
        let mut portfolio = input("position_pnl_above", "100");
        portfolio.instrument_id = None;
        portfolio.symbol = None;
        let v = validate_input(&portfolio).expect("portfolio rule");
        assert_eq!((v.instrument_id, v.symbol), (None, None));

        // Symbols are kept exactly, OSI spaces included.
        let mut osi = input("price_below", "1.5");
        osi.symbol = Some("TSLA  270115C00250000".into());
        assert_eq!(
            validate_input(&osi).expect("osi").symbol.as_deref(),
            Some("TSLA  270115C00250000")
        );
        let mut no_symbol = input("price_above", "1");
        no_symbol.symbol = None;
        assert_eq!(
            field_error(&no_symbol, "symbol").as_deref(),
            Some(msg::SYMBOL)
        );
    }

    // --- service ---------------------------------------------------------------------

    fn service(
        db: Arc<Db>,
    ) -> (
        AlertService,
        Arc<Mutex<Vec<AlertFiredEvent>>>,
        Arc<QuoteSubscriptions>,
    ) {
        let delivered = Arc::new(Mutex::new(Vec::new()));
        let sink = delivered.clone();
        let deliver: AlertDeliver = Arc::new(move |e| sink.lock().expect("lock").push(e.clone()));
        let subs = Arc::new(QuoteSubscriptions::new());
        let emit: HealthEmitter = Arc::new(|_| {});
        let hub = Arc::new(PollerHub::new_paused(emit));
        let svc = AlertService::load(db, deliver, subs.clone(), hub).expect("load");
        (svc, delivered, subs)
    }

    #[tokio::test]
    async fn service_saves_subscribes_fires_persists_and_delivers() {
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let (svc, delivered, subs) = service(db.clone());
        assert!(subs.owners().is_empty());

        let saved = svc
            .save(&input("price_above", "215.00"), t(0))
            .expect("save");
        assert_eq!(saved.kind, "price_above");
        assert!(saved.enabled);
        assert_eq!(subs.union(), vec![AAPL.to_string()]);
        assert_eq!(subs.owners(), vec![QUOTE_OWNER.to_string()]);

        assert!(
            svc.on_market_data(&[snap(AAPL, Some("214.00"), None)])
                .is_none()
        );
        let task = svc
            .on_market_data(&[snap(AAPL, Some("215.25"), None)])
            .expect("fired");
        task.await.expect("join");

        let events = delivered.lock().expect("lock").clone();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].alert_id, saved.id);
        assert_eq!(events[0].message, "AAPL is at 215.25, above 215.00.");

        let listed = svc.list().expect("list");
        assert!(!listed[0].enabled, "once rule disabled in the database");
        assert_eq!(listed[0].last_value.as_deref(), Some("215.25"));
        assert_eq!(
            listed[0].last_fired_at.as_deref(),
            Some(events[0].at.as_str())
        );
        assert!(subs.owners().is_empty(), "alerts subscription dropped");

        // Re-enable through save: armed again, keeps its history.
        let mut again = input("price_above", "215.00");
        again.id = Some(saved.id.clone());
        let re = svc.save(&again, t(9)).expect("re-enable");
        assert!(re.enabled);
        assert_eq!(re.created_at, saved.created_at);
        assert_eq!(re.last_value.as_deref(), Some("215.25"));
        assert_eq!(subs.union(), vec![AAPL.to_string()]);

        svc.delete(&saved.id).expect("delete");
        assert!(svc.list().expect("list").is_empty());
        assert!(subs.owners().is_empty());
    }

    #[tokio::test]
    async fn service_rejects_unknown_ids_and_restores_rules_on_load() {
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let (svc, _, _) = service(db.clone());
        let mut ghost = input("price_above", "1");
        ghost.id = Some("0190-gone".into());
        let err = svc.save(&ghost, t(0)).expect_err("unknown id");
        assert_eq!(
            err.details.and_then(|d| d.get("id").cloned()).as_deref(),
            Some(msg::NOT_FOUND)
        );

        let mut every = input("price_below", "200");
        every.repeat = "every_time".into();
        svc.save(&every, t(0)).expect("save");
        drop(svc);
        let (reloaded, delivered, subs) = service(db);
        assert_eq!(subs.union(), vec![AAPL.to_string()]);
        reloaded
            .on_market_data(&[snap(AAPL, Some("199"), None)])
            .expect("fires")
            .await
            .expect("join");
        assert_eq!(delivered.lock().expect("lock").len(), 1);
    }

    /// Phase 5 done-when, engine side: a price walking up across the threshold over
    /// successive polls (as the mock's `prices: "ramp_up"` scenario does) fires once.
    #[tokio::test]
    async fn ramping_price_fires_once() {
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let (svc, delivered, _) = service(db);
        svc.save(&input("price_above", "214.00"), t(0))
            .expect("save");
        let mut price = d("210.12");
        let step = d("2.10");
        for _ in 0..6 {
            if let Some(task) = svc.on_market_data(&[snap(AAPL, Some(&price.to_string()), None)]) {
                task.await.expect("join");
            }
            price += step;
        }
        let events = delivered.lock().expect("lock").clone();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].message, "AAPL is at 214.32, above 214.00.");
    }
}
