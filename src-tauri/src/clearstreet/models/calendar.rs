//! Market clock and hours (GET /v1/clock, /v1/calendars/market-hours) and the economic
//! calendar (GET /v1/calendars/economic-events, task P8-01).

use chrono::{DateTime, NaiveDate, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClockDetail {
    pub clock: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarketType {
    UsEquities,
    UsOptions,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarketSessionType {
    Overnight,
    PreMarket,
    Regular,
    AfterHours,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DayType {
    TradingDay,
    EarlyClose,
    Holiday,
    Weekend,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketHoursDetail {
    pub market: MarketType,
    pub market_name: String,
    pub date: NaiveDate,
    pub timezone: String,
    pub current_time: DateTime<Utc>,
    pub status: MarketStatus,
    pub today_sessions: TradingSessions,
    pub next_sessions: TradingSessions,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketStatus {
    pub is_open: bool,
    pub day_type: DayType,
    #[serde(default)]
    pub current_session: Option<MarketSessionType>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TradingSessions {
    #[serde(default)]
    pub overnight: Option<SessionSchedule>,
    #[serde(default)]
    pub pre_market: Option<SessionSchedule>,
    #[serde(default)]
    pub regular: Option<SessionSchedule>,
    #[serde(default)]
    pub after_hours: Option<SessionSchedule>,
    #[serde(default)]
    pub maintenance: Option<SessionSchedule>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SessionSchedule {
    pub open: DateTime<Utc>,
    pub close: DateTime<Utc>,
    /// ISO 8601 duration as sent by the API (e.g. `PT2H30M`); kept as text.
    #[serde(default)]
    pub time_until_open: Option<String>,
    #[serde(default)]
    pub time_until_close: Option<String>,
}

/// Expected market impact of an economic event (spec `EconomicEventImpact`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EconomicEventImpact {
    None,
    Low,
    Medium,
    High,
    #[serde(other)]
    Other,
}

/// One macroeconomic calendar event (spec `EconomicEvent`), passed to the UI unchanged
/// (snake_case). The figures (`actual`, `estimate`, `previous`, `change`,
/// `change_percentage`) are display-only provider text: kept as the exact strings sent,
/// never parsed to a number; `null` = no data. `unit` is free text (`%`, `K`, `M`, `B`,
/// `T`, `Points`, or anything else the provider sends).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EconomicEvent {
    #[serde(with = "super::lenient_datetime")]
    pub timestamp: DateTime<Utc>,
    pub name: String,
    pub country: String,
    #[serde(default)]
    pub currency: Option<String>,
    #[serde(default)]
    pub impact: Option<EconomicEventImpact>,
    #[serde(default)]
    pub unit: Option<String>,
    #[serde(default)]
    pub actual: Option<String>,
    #[serde(default)]
    pub estimate: Option<String>,
    #[serde(default)]
    pub previous: Option<String>,
    #[serde(default)]
    pub change: Option<String>,
    #[serde(default)]
    pub change_percentage: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;

    #[test]
    fn parses_all_market_hours_examples() {
        let all: Vec<serde_json::Value> = data_of_all("market_hours");
        for v in all {
            // `data` may be one detail or a list of them (one per market).
            let items: Vec<MarketHoursDetail> = if v.is_array() {
                serde_json::from_value(v).expect("list parses")
            } else {
                vec![serde_json::from_value(v).expect("detail parses")]
            };
            assert!(!items.is_empty());
        }
    }

    #[test]
    fn parses_clock_example() {
        let all: Vec<ClockDetail> = data_of_all("clock");
        assert_eq!(all.len(), 1);
    }

    #[test]
    fn parses_economic_events_example_and_keeps_figures_as_text() {
        let all: Vec<Vec<EconomicEvent>> = data_of_all("economic_events");
        let cpi = &all[0][0];
        assert_eq!(cpi.name, "CPI m/m");
        assert_eq!(cpi.impact, Some(EconomicEventImpact::High));
        assert_eq!(cpi.estimate.as_deref(), Some("0.30"));
        assert_eq!(cpi.previous.as_deref(), Some("0.20"));
        assert_eq!(cpi.actual, None);
        assert_eq!(cpi.unit.as_deref(), Some("%"));
    }

    #[test]
    fn unknown_impact_is_other_and_missing_fields_are_none() {
        let e: EconomicEvent = serde_json::from_value(serde_json::json!({
            "timestamp": "2026-12-11T13:30:00Z",
            "name": "Fed Chair speaks",
            "country": "US",
            "impact": "EXTREME"
        }))
        .expect("parses");
        assert_eq!(e.impact, Some(EconomicEventImpact::Other));
        assert_eq!(e.currency, None);
        assert_eq!(e.unit, None);
        let out = serde_json::to_value(&e).expect("serialises");
        assert_eq!(out["impact"], "OTHER");
        assert_eq!(out["actual"], serde_json::Value::Null);
    }
}
