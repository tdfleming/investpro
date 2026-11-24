//! Watchlists (GET/POST /v1/watchlists, …/{id}, …/items).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{Instrument, dec_opt};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchlistEntry {
    pub id: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchlistDetail {
    pub id: String,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub items: Vec<WatchlistItemEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WatchlistItemEntry {
    pub id: String,
    pub added_at: DateTime<Utc>,
    #[serde(default, with = "dec_opt")]
    pub added_price: Option<Decimal>,
    #[serde(default)]
    pub instrument: Option<Instrument>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;

    #[test]
    fn parses_spec_examples() {
        let lists: Vec<Vec<WatchlistEntry>> = data_of_all("watchlists");
        assert!(!lists[0].is_empty());
        let details: Vec<WatchlistDetail> = data_of_all("watchlist");
        assert!(!details[0].items.is_empty());
    }
}
