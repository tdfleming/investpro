//! `MarketDataSnapshot` (GET /v1/market-data/snapshot).

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{dec, dec_opt};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarketDataSnapshot {
    pub instrument_id: String,
    pub symbol: String,
    #[serde(default)]
    pub name: Option<String>,
    pub session: SnapshotSession,
    #[serde(default)]
    pub last_quote: Option<SnapshotQuote>,
    #[serde(default)]
    pub last_trade: Option<SnapshotLastTrade>,
    #[serde(default)]
    pub cumulative_volume: Option<i64>,
    #[serde(default, with = "dec_opt")]
    pub indicative_price: Option<Decimal>,
    #[serde(default)]
    pub open_interest: Option<i64>,
    #[serde(default)]
    pub greeks: Option<SnapshotGreeks>,
    /// Rule 201. Spec: `null` must **not** be read as "clear to short" (SAFETY.md §3).
    pub short_sale_restricted: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotSession {
    pub ohlv_applicable: bool,
    #[serde(default)]
    pub ohlv_date: Option<NaiveDate>,
    #[serde(default, with = "dec_opt")]
    pub open: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub high: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub low: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub previous_close: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub previous_close_unadjusted: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub change: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub change_percent: Option<Decimal>,
    #[serde(default)]
    pub cumulative_volume: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotQuote {
    #[serde(default, with = "dec_opt")]
    pub bid: Option<Decimal>,
    #[serde(default)]
    pub bid_size: Option<i64>,
    #[serde(default)]
    pub bid_timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    pub bid_venue: Option<String>,
    #[serde(default, with = "dec_opt")]
    pub ask: Option<Decimal>,
    #[serde(default)]
    pub ask_size: Option<i64>,
    #[serde(default)]
    pub ask_timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    pub ask_venue: Option<String>,
    #[serde(default, with = "dec_opt")]
    pub midpoint: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotLastTrade {
    #[serde(with = "dec")]
    pub price: Decimal,
    pub size: i64,
    #[serde(default)]
    pub timestamp: Option<DateTime<Utc>>,
    #[serde(default)]
    pub venue: Option<String>,
}

/// Per-share theoretical price and greeks for an option.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SnapshotGreeks {
    #[serde(with = "dec")]
    pub theo_price: Decimal,
    #[serde(with = "dec")]
    pub iv: Decimal,
    #[serde(with = "dec")]
    pub delta: Decimal,
    #[serde(with = "dec")]
    pub gamma: Decimal,
    #[serde(with = "dec")]
    pub theta: Decimal,
    #[serde(with = "dec")]
    pub vega: Decimal,
    #[serde(with = "dec")]
    pub rho: Decimal,
    pub timestamp: DateTime<Utc>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;
    use serde_json::json;

    #[test]
    fn parses_spec_example() {
        let lists: Vec<Vec<MarketDataSnapshot>> = data_of_all("snapshot");
        assert!(!lists[0].is_empty());
    }

    #[test]
    fn rule_201_distinguishes_null_from_false() {
        let mut v = serde_json::to_value(&data_of_all::<Vec<MarketDataSnapshot>>("snapshot")[0][0])
            .expect("ser");
        v["short_sale_restricted"] = json!(null);
        let s: MarketDataSnapshot = serde_json::from_value(v.clone()).expect("parses");
        assert_eq!(s.short_sale_restricted, None);
        v["short_sale_restricted"] = json!(false);
        let s: MarketDataSnapshot = serde_json::from_value(v).expect("parses");
        assert_eq!(s.short_sale_restricted, Some(false));
    }
}
