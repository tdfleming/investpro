//! Research data (P6-01): fundamentals, analyst consensus, financial statements, earnings
//! transcripts and corporate events (`GET /v1/instruments/{id}/…`), and news
//! (`GET /v1/news`, P6-02). Spec schemas `InstrumentFundamentals`,
//! `InstrumentAnalystConsensus`, `Instrument{Income,BalanceSheet,CashFlow}Statement`,
//! `InstrumentEarningsTranscript`, `InstrumentEventsData`, `NewsItem`.
//!
//! These are API objects passed to the UI unchanged (snake_case), except statements: see
//! [`StatementPeriod`].

use std::collections::BTreeMap;
use std::str::FromStr;

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use super::{dec, dec_opt, lenient_datetime};

// ---------------------------------------------------------------------------------------
// Fundamentals
// ---------------------------------------------------------------------------------------

/// `InstrumentFundamentals`. Every field is optional in the spec.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fundamentals {
    /// Average daily volume over 30 days. A JSON integer in the spec; read as a whole
    /// number and sent to the UI as a string like every other quantity.
    #[serde(
        default,
        deserialize_with = "int_or_string_opt",
        serialize_with = "dec_opt::serialize"
    )]
    pub average_volume: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub beta: Option<Decimal>,
    #[serde(default)]
    pub description: Option<String>,
    /// TTM dividend yield as a **ratio** (`"0.005"` = 0.5%).
    #[serde(default, with = "dec_opt")]
    pub dividend_yield: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub earnings_per_share: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub fifty_two_week_high: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub fifty_two_week_low: Option<Decimal>,
    #[serde(default)]
    pub industry: Option<String>,
    #[serde(default)]
    pub list_date: Option<NaiveDate>,
    /// Kept for completeness; the UI doesn't load remote images (CSP `img-src 'self'`).
    #[serde(default)]
    pub logo_url: Option<String>,
    #[serde(default, with = "dec_opt")]
    pub market_cap: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub previous_close: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub price_to_earnings: Option<Decimal>,
    #[serde(default)]
    pub reporting_currency: Option<String>,
    #[serde(default)]
    pub sector: Option<String>,
}

// ---------------------------------------------------------------------------------------
// Analyst consensus
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum AnalystRating {
    StrongBuy,
    Buy,
    Hold,
    Sell,
    StrongSell,
    #[serde(other)]
    Other,
}

/// `AnalystDistribution`: number of analysts per recommendation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalystDistribution {
    pub strong_buy: i64,
    pub buy: i64,
    pub hold: i64,
    pub sell: i64,
    pub strong_sell: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PriceTarget {
    #[serde(with = "dec")]
    pub high: Decimal,
    #[serde(with = "dec")]
    pub low: Decimal,
    #[serde(with = "dec")]
    pub average: Decimal,
    pub currency: String,
}

/// `InstrumentAnalystConsensus`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalystConsensus {
    pub date: NaiveDate,
    #[serde(default)]
    pub distribution: Option<AnalystDistribution>,
    #[serde(default)]
    pub price_target: Option<PriceTarget>,
    #[serde(default)]
    pub rating: Option<AnalystRating>,
}

// ---------------------------------------------------------------------------------------
// Financial statements
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum FiscalPeriodType {
    Quarterly,
    Annual,
    Ttm,
    Biannual,
    #[serde(other)]
    Other,
}

/// The fixed (header) fields of every statement row.
const STATEMENT_HEADER: &[&str] = &[
    "reported_currency",
    "filing_date",
    "accepted_date",
    "year",
    "period",
    "period_type",
];

/// One period (column) of an income statement, balance sheet or cash flow statement.
///
/// The spec has 30–60 nullable decimal-string line items per statement type, and adds new
/// ones over time. Rust keeps the header fields typed and collects **every other field
/// whose value is a decimal string** into `values` (key = the API field name, value = the
/// decimal as a string). `null`, missing and non-decimal values are left out, so the UI
/// shows "—" for them. The UI decides row order and labels.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct StatementPeriod {
    pub year: i32,
    /// `"Q1"`…`"Q4"` for quarters; free text in the spec (e.g. `"FY"`).
    pub period: String,
    pub period_type: FiscalPeriodType,
    pub reported_currency: String,
    pub filing_date: NaiveDate,
    #[serde(with = "lenient_datetime")]
    pub accepted_date: DateTime<Utc>,
    pub values: BTreeMap<String, String>,
}

impl<'de> Deserialize<'de> for StatementPeriod {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        struct Header {
            year: i32,
            period: String,
            period_type: FiscalPeriodType,
            reported_currency: String,
            filing_date: NaiveDate,
            #[serde(with = "lenient_datetime")]
            accepted_date: DateTime<Utc>,
        }

        let map = serde_json::Map::<String, Value>::deserialize(d)?;
        let header: Header =
            serde_json::from_value(Value::Object(map.clone())).map_err(serde::de::Error::custom)?;
        let values = map
            .into_iter()
            .filter(|(k, _)| !STATEMENT_HEADER.contains(&k.as_str()))
            .filter_map(|(k, v)| match v {
                Value::String(s) => parse_decimal(&s).map(|d| (k, d.to_string())),
                _ => None,
            })
            .collect();
        Ok(StatementPeriod {
            year: header.year,
            period: header.period,
            period_type: header.period_type,
            reported_currency: header.reported_currency,
            filing_date: header.filing_date,
            accepted_date: header.accepted_date,
            values,
        })
    }
}

/// A JSON integer (or decimal string) → `Decimal`. Non-integer JSON numbers are refused
/// rather than read through a float.
fn int_or_string_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Decimal>, D::Error> {
    match Option::<Value>::deserialize(d)? {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_i64()
            .map(Decimal::from)
            .or_else(|| n.as_u64().map(Decimal::from))
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom("expected a whole number")),
        Some(Value::String(s)) => parse_decimal(&s)
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom("expected a decimal string")),
        Some(_) => Err(serde::de::Error::custom("expected a number")),
    }
}

/// Plain or scientific decimal text → `Decimal`; anything else → `None`.
fn parse_decimal(s: &str) -> Option<Decimal> {
    Decimal::from_str(s)
        .or_else(|_| Decimal::from_scientific(s))
        .ok()
}

// ---------------------------------------------------------------------------------------
// Earnings transcripts
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FiscalQuarter {
    Q1,
    Q2,
    Q3,
    Q4,
    #[serde(other, rename = "OTHER")]
    Other,
}

/// `InstrumentEarningsTranscript`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EarningsTranscript {
    pub year: i32,
    pub period: FiscalQuarter,
    pub period_type: FiscalPeriodType,
    pub date: NaiveDate,
    pub content: String,
}

// ---------------------------------------------------------------------------------------
// Corporate events
// ---------------------------------------------------------------------------------------

/// `ReportTime`: before market open / after market close.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReportTime {
    Bmo,
    Amc,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EarningsEvent {
    pub date: NaiveDate,
    #[serde(default, with = "dec_opt")]
    pub eps_actual: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub eps_estimate: Option<Decimal>,
    /// Already a percent (`"2.5"` = 2.5%).
    #[serde(default, with = "dec_opt")]
    pub eps_surprise_percent: Option<Decimal>,
    #[serde(default)]
    pub report_time: Option<ReportTime>,
    #[serde(default, with = "dec_opt")]
    pub revenue_actual: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub revenue_estimate: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub revenue_surprise_percent: Option<Decimal>,
    pub transcript_available: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DividendEvent {
    pub ex_date: NaiveDate,
    #[serde(with = "dec")]
    pub adjusted_dividend_amount: Decimal,
    #[serde(default)]
    pub declaration_date: Option<NaiveDate>,
    #[serde(default, with = "dec_opt")]
    pub dividend_amount: Option<Decimal>,
    /// The spec doesn't say percent or ratio; its example (`"0.44"`) reads as a percent.
    #[serde(default, with = "dec_opt")]
    pub dividend_yield: Option<Decimal>,
    #[serde(default)]
    pub frequency: Option<String>,
    #[serde(default)]
    pub payment_date: Option<NaiveDate>,
    #[serde(default)]
    pub record_date: Option<NaiveDate>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SplitEvent {
    pub date: NaiveDate,
    #[serde(with = "dec")]
    pub numerator: Decimal,
    #[serde(with = "dec")]
    pub denominator: Decimal,
    pub split_type: String,
}

/// IPO event. Its amounts are free text in the spec (e.g. a price range), kept as strings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IpoEvent {
    pub date: NaiveDate,
    #[serde(default)]
    pub actions: Option<String>,
    #[serde(default)]
    pub announced_at: Option<String>,
    #[serde(default)]
    pub company: Option<String>,
    #[serde(default)]
    pub exchange: Option<String>,
    #[serde(default)]
    pub market_cap: Option<String>,
    #[serde(default)]
    pub offering_amount: Option<String>,
    #[serde(default)]
    pub price_range: Option<String>,
    #[serde(default)]
    pub shares: Option<String>,
}

/// `InstrumentEventsData`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InstrumentEvents {
    pub instrument_id: String,
    #[serde(default)]
    pub earnings: Vec<EarningsEvent>,
    #[serde(default)]
    pub dividends: Vec<DividendEvent>,
    #[serde(default)]
    pub splits: Vec<SplitEvent>,
    #[serde(default)]
    pub ipos: Vec<IpoEvent>,
    #[serde(default)]
    pub reporting_currency: Option<String>,
}

// ---------------------------------------------------------------------------------------
// News
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NewsType {
    News,
    PressRelease,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewsInstrument {
    pub instrument_id: String,
    #[serde(default)]
    pub name: Option<String>,
    /// Shown exactly as given (an OSI symbol keeps its spaces).
    #[serde(default)]
    pub symbol: Option<String>,
}

/// `NewsItem` as ClearStreet sends it. The UI gets [`crate::research::NewsItem`] instead
/// (same fields, `url` checked).
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ApiNewsItem {
    #[serde(default)]
    pub instruments: Vec<NewsInstrument>,
    pub news_type: NewsType,
    #[serde(with = "lenient_datetime")]
    pub published_at: DateTime<Utc>,
    pub publisher: String,
    #[serde(default)]
    pub site: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    pub title: String,
    pub url: String,
    #[serde(default)]
    pub image_url: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;
    use serde_json::json;

    #[test]
    fn parses_fundamentals_and_keeps_decimal_text() {
        let f: Vec<Fundamentals> = data_of_all("research_fundamentals");
        let f = &f[0];
        assert_eq!(f.average_volume, Some(Decimal::from(76_000_000)));
        assert_eq!(
            f.dividend_yield.map(|d| d.to_string()).as_deref(),
            Some("0.005")
        );
        assert_eq!(
            f.market_cap.map(|d| d.to_string()).as_deref(),
            Some("2800000000000")
        );
        let v = serde_json::to_value(f).expect("ser");
        // Money goes to the UI as strings, never numbers.
        assert_eq!(v["fifty_two_week_high"], json!("230.00"));
        assert_eq!(v["beta"], json!("1.20"));
        // The volume arrives as a JSON integer but leaves as a string.
        assert_eq!(v["average_volume"], json!("76000000"));
    }

    #[test]
    fn average_volume_refuses_fractional_json_numbers() {
        let r: Result<Fundamentals, _> = serde_json::from_value(json!({ "average_volume": 1.5 }));
        assert!(r.is_err());
        let f: Fundamentals =
            serde_json::from_value(json!({ "average_volume": "120" })).expect("parses");
        assert_eq!(f.average_volume, Some(Decimal::from(120)));
    }

    #[test]
    fn fundamentals_all_null_parses() {
        let f: Fundamentals = serde_json::from_value(json!({ "beta": null })).expect("parses");
        assert_eq!(f.beta, None);
        assert_eq!(f.average_volume, None);
        assert_eq!(f.sector, None);
    }

    #[test]
    fn parses_analyst_consensus_and_unknown_rating() {
        let a: Vec<AnalystConsensus> = data_of_all("research_analysts");
        assert_eq!(a[0].rating, Some(AnalystRating::Buy));
        assert_eq!(a[0].distribution.as_ref().map(|d| d.strong_buy), Some(18));
        assert_eq!(
            serde_json::to_value(&a[0]).expect("ser")["price_target"]["average"],
            json!("240.00")
        );
        let other: AnalystConsensus = serde_json::from_value(json!({
            "date": "2025-10-01", "rating": "OUTPERFORM", "distribution": null, "price_target": null
        }))
        .expect("parses");
        assert_eq!(other.rating, Some(AnalystRating::Other));
    }

    #[test]
    fn statement_collects_decimal_line_items_only() {
        for file in ["research_income", "research_balance", "research_cashflow"] {
            let pages: Vec<Vec<StatementPeriod>> = data_of_all(file);
            let p = &pages[0][0];
            assert_eq!(p.year, 2025, "{file}");
            assert_eq!(p.period, "Q1");
            assert_eq!(p.period_type, FiscalPeriodType::Quarterly);
            assert!(!p.values.is_empty());
            for key in STATEMENT_HEADER {
                assert!(
                    !p.values.contains_key(*key),
                    "{file}: header {key} in values"
                );
            }
        }
        let p: StatementPeriod = serde_json::from_value(json!({
            "accepted_date": "2025-05-02T14:30:00Z",
            "filing_date": "2025-05-01",
            "period": "Q1",
            "period_type": "SEMIANNUAL_NEW",
            "reported_currency": "USD",
            "year": 2025,
            "revenue": "94930000000",
            "capital_expenditure": "-2600000000",
            "eps": "1.40",
            "gross_profit": null,
            "weird": "n/a",
            "count": 5,
            "sci": "1.5e3"
        }))
        .expect("parses");
        assert_eq!(p.period_type, FiscalPeriodType::Other);
        assert_eq!(p.values["revenue"], "94930000000");
        assert_eq!(p.values["capital_expenditure"], "-2600000000");
        assert_eq!(p.values["eps"], "1.40");
        assert_eq!(p.values["sci"], "1500");
        assert!(!p.values.contains_key("gross_profit"));
        assert!(!p.values.contains_key("weird"));
        assert!(!p.values.contains_key("count"));
        let v = serde_json::to_value(&p).expect("ser");
        assert_eq!(v["filing_date"], json!("2025-05-01"));
        assert_eq!(v["values"]["eps"], json!("1.40"));
    }

    #[test]
    fn statement_missing_header_fails() {
        let r: Result<StatementPeriod, _> = serde_json::from_value(json!({
            "period": "Q1", "period_type": "QUARTERLY", "revenue": "1"
        }));
        assert!(r.is_err());
    }

    #[test]
    fn parses_transcripts_events_and_news() {
        let t: Vec<Vec<EarningsTranscript>> = data_of_all("research_transcripts");
        assert_eq!(t[0][0].period, FiscalQuarter::Q3);
        assert!(t[0][0].content.starts_with("Operator:"));

        let e: Vec<InstrumentEvents> = data_of_all("research_events");
        let e = &e[0];
        assert_eq!(
            e.earnings[0].eps_actual.map(|d| d.to_string()).as_deref(),
            Some("1.64")
        );
        assert_eq!(e.dividends[0].frequency.as_deref(), Some("Quarterly"));
        assert_eq!(e.splits[0].numerator.to_string(), "4");
        assert!(e.ipos.is_empty());

        let n: Vec<Vec<ApiNewsItem>> = data_of_all("news");
        assert_eq!(n[0][0].news_type, NewsType::News);
        assert_eq!(n[0][0].instruments[0].symbol.as_deref(), Some("AAPL"));
    }

    #[test]
    fn unknown_enums_map_to_other() {
        let r: ReportTime = serde_json::from_value(json!("DURING")).expect("parses");
        assert_eq!(r, ReportTime::Other);
        let q: FiscalQuarter = serde_json::from_value(json!("H1")).expect("parses");
        assert_eq!(q, FiscalQuarter::Other);
        let n: NewsType = serde_json::from_value(json!("BLOG")).expect("parses");
        assert_eq!(n, NewsType::Other);
    }
}
