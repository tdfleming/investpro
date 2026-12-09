//! Instruments (`InstrumentCore` / `Instrument`), tick rules and borrow rates.

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{NotShortableReason, SecurityType, ShortableAttribute, dec, dec_opt};
use crate::clearstreet::envelope::ApiError;

/// One struct for both `InstrumentCore` (search results) and `Instrument` (detail, which
/// adds option expiry dates). The shortability fields are required (see `models` docs).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Instrument {
    pub id: String,
    pub symbol: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub instrument_type: Option<SecurityType>,
    pub venue: String,
    pub country_of_issue: String,
    pub currency: String,
    pub is_tradable: bool,
    pub is_fractionable: bool,
    pub is_marginable: bool,
    pub is_liquidation_only: bool,
    pub is_new_issue: bool,
    pub is_ptp: bool,
    pub is_threshold_security: bool,
    pub is_short_prohibited: bool,
    pub easy_to_borrow: bool,
    /// `None` = doesn't apply / unknown. SAFETY.md S-7 treats `None` as not shortable.
    #[serde(default)]
    pub shortable_attribute: Option<ShortableAttribute>,
    #[serde(default)]
    pub not_shortable_reasons: Option<Vec<NotShortableReason>>,
    #[serde(default, with = "dec_opt")]
    pub long_margin_rate: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub short_margin_rate: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub previous_close: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub cax_adjusted_previous_close: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub adv: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub notional_adv: Option<Decimal>,
    /// Spec-required, but the spec's own examples omit it.
    #[serde(default)]
    pub tick_rules: Vec<TickRule>,
    #[serde(default)]
    pub options_expiry_dates: Option<Vec<NaiveDate>>,
    #[serde(default)]
    pub options_contract_expiry_dates: Option<Vec<OptionExpiryDate>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TickRule {
    #[serde(with = "dec")]
    pub start_price: Decimal,
    #[serde(default, with = "dec_opt")]
    pub end_price: Option<Decimal>,
    #[serde(with = "dec")]
    pub tick_size: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OptionExpiryDate {
    pub date: NaiveDate,
    pub has_settles_on_close: bool,
    pub has_settles_on_open: bool,
}

/// `LocateRate` (GET /v1/locates/rates/{instrument_id}); `rate` is the spec's decimal
/// fraction (`"0.037012"` = 3.7012 %). The ×100 to percent happens in
/// `commands::market::fetch_borrow_rate_percent`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocateRate {
    pub instrument_id: String,
    #[serde(with = "dec")]
    pub rate: Decimal,
    #[serde(default)]
    pub as_of: Option<DateTime<Utc>>,
}

/// `LocateRateResult` (GET /v1/locates/rates): per-instrument rate or error.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LocateRateResult {
    pub instrument: String,
    #[serde(default)]
    pub rate: Option<LocateRate>,
    #[serde(default)]
    pub error: Option<ApiError>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;
    use serde_json::json;

    #[test]
    fn parses_instrument_and_search_examples() {
        let detail: Vec<Instrument> = data_of_all("instrument");
        assert!(detail[0].easy_to_borrow);
        let searches: Vec<Vec<Instrument>> = data_of_all("search");
        assert!(searches.iter().all(|s| !s.is_empty()));
    }

    #[test]
    fn s7_missing_short_prohibited_flag_fails_to_parse() {
        let mut v = serde_json::to_value(&data_of_all::<Instrument>("instrument")[0]).expect("ser");
        v.as_object_mut()
            .expect("object")
            .remove("is_short_prohibited");
        assert!(serde_json::from_value::<Instrument>(v).is_err());
    }

    #[test]
    fn parses_locate_rate() {
        let r: LocateRate = serde_json::from_value(json!({
            "instrument_id": "d4d5d6d7-e4e5-f4f5-a4a5-a6a7a8a9aaab", "rate": "0.30", "as_of": null
        }))
        .expect("parses");
        assert_eq!(r.rate.to_string(), "0.30");
    }
}
