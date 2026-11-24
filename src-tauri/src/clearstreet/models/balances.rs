//! `AccountBalances` (GET …/balances) and `PortfolioHistorySegment` (GET …/portfolio-history).

use chrono::{DateTime, NaiveDate, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{MarginType, dec, dec_opt};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MarginSession {
    Intraday,
    Overnight,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountBalances {
    pub account_id: i64,
    #[serde(with = "dec")]
    pub buying_power: Decimal,
    pub currency: String,
    pub current_session: MarginSession,
    #[serde(with = "dec")]
    pub daily_change: Decimal,
    #[serde(with = "dec")]
    pub daily_pnl: Decimal,
    #[serde(with = "dec")]
    pub daily_realized_pnl: Decimal,
    #[serde(with = "dec")]
    pub daily_unrealized_pnl: Decimal,
    #[serde(with = "dec")]
    pub equity: Decimal,
    #[serde(with = "dec")]
    pub long_market_value: Decimal,
    #[serde(default)]
    pub margin_details: Option<MarginDetails>,
    pub margin_type: MarginType,
    #[serde(default, with = "dec_opt")]
    pub multiplier: Option<Decimal>,
    #[serde(with = "dec")]
    pub open_order_adjustment: Decimal,
    #[serde(with = "dec")]
    pub settled_cash: Decimal,
    #[serde(default, with = "dec_opt")]
    pub short_market_value: Option<Decimal>,
    #[serde(default)]
    pub sma: Option<AccountBalancesSma>,
    pub sod: AccountBalancesSod,
    #[serde(with = "dec")]
    pub trade_cash: Decimal,
    #[serde(with = "dec")]
    pub unrealized_pnl: Decimal,
    #[serde(with = "dec")]
    pub unsettled_credits: Decimal,
    #[serde(with = "dec")]
    pub unsettled_debits: Decimal,
    #[serde(with = "dec")]
    pub withdrawable_cash: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountBalancesSod {
    #[serde(default)]
    pub asof: Option<NaiveDate>,
    #[serde(with = "dec")]
    pub buying_power: Decimal,
    #[serde(with = "dec")]
    pub equity: Decimal,
    #[serde(with = "dec")]
    pub long_market_value: Decimal,
    #[serde(default, with = "dec_opt")]
    pub maintenance_margin_excess: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub maintenance_margin_requirement: Option<Decimal>,
    #[serde(with = "dec")]
    pub short_market_value: Decimal,
    #[serde(default, with = "dec_opt")]
    pub trade_cash: Option<Decimal>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountBalancesSma {
    pub asof: DateTime<Utc>,
    #[serde(with = "dec")]
    pub value: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarginDetails {
    #[serde(with = "dec")]
    pub initial_margin_excess: Decimal,
    #[serde(with = "dec")]
    pub initial_margin_requirement: Decimal,
    #[serde(with = "dec")]
    pub maintenance_margin_excess: Decimal,
    #[serde(with = "dec")]
    pub maintenance_margin_requirement: Decimal,
    #[serde(with = "dec")]
    pub overnight_margin_excess: Decimal,
    #[serde(with = "dec")]
    pub overnight_margin_requirement: Decimal,
    /// `MarginSessionDetails`; not used by the UI yet, kept raw.
    #[serde(default)]
    pub intraday_details: serde_json::Value,
    #[serde(default)]
    pub overnight_details: serde_json::Value,
    #[serde(default)]
    pub top_contributors: Vec<MarginTopContributor>,
    #[serde(default)]
    pub usage: Option<MarginDetailsUsage>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarginDetailsUsage {
    #[serde(with = "dec")]
    pub total: Decimal,
    #[serde(with = "dec")]
    pub used: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MarginTopContributor {
    #[serde(with = "dec")]
    pub initial_margin_requirement: Decimal,
    #[serde(with = "dec")]
    pub maintenance_margin_requirement: Decimal,
    #[serde(with = "dec")]
    pub market_value: Decimal,
    #[serde(with = "dec")]
    pub overnight_margin_requirement: Decimal,
    pub underlying_instrument_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortfolioHistoryResponse {
    pub segments: Vec<PortfolioHistorySegment>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PortfolioHistorySegment {
    pub date: NaiveDate,
    #[serde(with = "dec")]
    pub sod_equity: Decimal,
    #[serde(with = "dec")]
    pub eod_equity: Decimal,
    #[serde(with = "dec")]
    pub realized_pnl: Decimal,
    #[serde(with = "dec")]
    pub unrealized_pnl: Decimal,
    #[serde(default, with = "dec_opt")]
    pub day_pnl: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub net_pnl: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub position_pnl: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub bought_notional: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub sold_notional: Option<Decimal>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;

    #[test]
    fn parses_cash_and_margin_examples() {
        let all: Vec<AccountBalances> = data_of_all("balances");
        assert_eq!(all.len(), 2);
        assert!(all.iter().any(|b| b.margin_type == MarginType::RegT));
        assert!(all.iter().any(|b| b.margin_type == MarginType::None));
        assert!(all.iter().all(|b| b.equity > Decimal::ZERO));
    }

    #[test]
    fn parses_portfolio_history_example() {
        let all: Vec<PortfolioHistoryResponse> = data_of_all("portfolio_history");
        assert!(!all[0].segments.is_empty());
    }
}
