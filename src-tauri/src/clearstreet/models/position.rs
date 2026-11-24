//! `Position` (GET …/positions, …/positions/{instrument_id}).

use chrono::NaiveDate;
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{SecurityType, dec, dec_opt};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PositionType {
    Long,
    Short,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Position {
    pub account_id: i64,
    pub instrument_id: String,
    pub instrument_type: SecurityType,
    /// Exact symbol; OSI symbols keep their padding.
    pub symbol: String,
    pub position_type: PositionType,
    #[serde(with = "dec")]
    pub quantity: Decimal,
    #[serde(with = "dec")]
    pub available_quantity: Decimal,
    #[serde(with = "dec")]
    pub market_value: Decimal,
    #[serde(default, with = "dec_opt")]
    pub avg_price: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub closing_price: Option<Decimal>,
    #[serde(default)]
    pub closing_price_date: Option<NaiveDate>,
    #[serde(default, with = "dec_opt")]
    pub cost_basis: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub daily_realized_pnl: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub daily_unrealized_pnl: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub daily_unrealized_pnl_pct: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub instrument_price: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub unrealized_pnl: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub unrealized_pnl_pct: Option<Decimal>,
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
    fn parses_long_and_short_example() {
        let lists: Vec<Vec<Position>> = data_of_all("positions");
        let positions = &lists[0];
        assert!(
            positions
                .iter()
                .any(|p| p.position_type == PositionType::Long)
        );
        assert!(
            positions
                .iter()
                .any(|p| p.position_type == PositionType::Short)
        );
    }
}
