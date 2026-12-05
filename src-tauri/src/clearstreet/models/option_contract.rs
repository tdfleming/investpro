//! `OptionsContract` (GET /v1/instruments/options/contracts).

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{SecurityType, TickRule, dec};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ContractType {
    Call,
    Put,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ExerciseStyle {
    American,
    European,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ListingType {
    Standard,
    Flex,
    Otc,
    #[serde(other)]
    Other,
}

/// An options contract. `symbol` is the padded OSI symbol and is kept byte-for-byte
/// (CLAUDE.md rule 6): serde never trims strings.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OptionsContract {
    pub id: String,
    pub symbol: String,
    pub currency: String,
    pub exchange: String,
    pub expiry: NaiveDate,
    pub contract_type: ContractType,
    #[serde(with = "dec")]
    pub strike_price: Decimal,
    #[serde(with = "dec")]
    pub multiplier: Decimal,
    pub exercise_style: ExerciseStyle,
    pub listing_type: ListingType,
    pub is_liquidation_only: bool,
    pub is_marginable: bool,
    pub is_tradable: bool,
    #[serde(default)]
    pub is_settle_on_open: Option<bool>,
    #[serde(default)]
    pub last_trade_cutoff: Option<DateTime<Utc>>,
    #[serde(default)]
    pub open_interest: Option<i64>,
    #[serde(default)]
    pub tick_rules: Option<Vec<TickRule>>,
    #[serde(default)]
    pub underlying_instrument_id: Option<String>,
    #[serde(default)]
    pub underlying_instrument_type: Option<SecurityType>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;
    use serde_json::json;

    #[test]
    fn parses_spec_example_and_keeps_osi_spaces() {
        let lists: Vec<Vec<OptionsContract>> = data_of_all("option_contracts");
        let c = &lists[0];
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].symbol, "AAPL  260320C00180000");
        assert_eq!(c[0].contract_type, ContractType::Call);
        assert_eq!(c[1].contract_type, ContractType::Put);
        assert_eq!(c[0].strike_price.to_string(), "180");
        assert_eq!(c[0].expiry.to_string(), "2026-03-20");
    }

    #[test]
    fn strike_serialises_as_a_string_and_unknown_enums_map_to_other() {
        let first = data_of_all::<Vec<OptionsContract>>("option_contracts")[0][0].clone();
        let mut v = serde_json::to_value(&first).expect("ser");
        assert_eq!(v["strike_price"], json!("180"));
        assert_eq!(v["symbol"], json!("AAPL  260320C00180000"));
        assert_eq!(v["expiry"], json!("2026-03-20"));
        v["contract_type"] = json!("BINARY");
        v["listing_type"] = json!("NEW_KIND");
        let c: OptionsContract = serde_json::from_value(v).expect("parses");
        assert_eq!(c.contract_type, ContractType::Other);
        assert_eq!(c.listing_type, ListingType::Other);
    }
}
