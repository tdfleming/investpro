//! Market clock and hours (GET /v1/clock, /v1/calendars/market-hours).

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
}
