//! `Execution` (GET …/executions): fills.

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{SecurityType, Side, dec, dec_opt};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Execution {
    pub id: String,
    pub order_id: String,
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub instrument_id: Option<String>,
    pub side: Side,
    #[serde(with = "dec")]
    pub quantity: Decimal,
    #[serde(default, with = "dec_opt")]
    pub price: Option<Decimal>,
    pub transaction_time: DateTime<Utc>,
    #[serde(default)]
    pub venue: Option<String>,
    #[serde(default)]
    pub underlying_instrument_id: Option<String>,
    #[serde(default)]
    pub underlying_instrument_type: Option<SecurityType>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;

    #[test]
    fn parses_spec_example() {
        let lists: Vec<Vec<Execution>> = data_of_all("executions");
        assert!(!lists[0].is_empty());
    }
}
