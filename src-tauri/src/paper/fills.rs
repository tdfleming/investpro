//! Practice fill prices (IPC.md `paper_submit`): a MARKET BUY fills at the ask and a
//! MARKET SELL at the bid; a LIMIT order fills at once (at the ask / bid) when it is
//! marketable, else it rests. No partial fills, no fees.
//!
//! Quotes come from `GET /v1/market-data/snapshot` through [`ReadOnlyApi`], the only
//! ClearStreet access `paper/` has (SAFETY.md N-9, C-3).

use rust_decimal::Decimal;

use crate::clearstreet::envelope::Envelope;
use crate::clearstreet::models::MarketDataSnapshot;
use crate::clearstreet::read_only::ReadOnlyApi;
use crate::error::AppError;
use crate::paper::ledger::{PaperOrderType, PaperSide};

/// The snapshot endpoint (read-only).
pub const SNAPSHOT_PATH: &str = "/v1/market-data/snapshot";

/// `rejected` reason when there's no usable quote (IPC.md `paper_submit`).
pub const NO_LIVE_PRICE_MESSAGE: &str = "No live price right now.";

/// The two prices a practice fill can use. Missing or ≤ 0 prices are `None`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PaperQuote {
    pub instrument_id: String,
    pub symbol: String,
    pub bid: Option<Decimal>,
    pub ask: Option<Decimal>,
}

impl PaperQuote {
    pub fn from_snapshot(s: &MarketDataSnapshot) -> Self {
        let positive = |p: Option<Decimal>| p.filter(|p| *p > Decimal::ZERO);
        let quote = s.last_quote.as_ref();
        Self {
            instrument_id: s.instrument_id.clone(),
            symbol: s.symbol.clone(),
            bid: positive(quote.and_then(|q| q.bid)),
            ask: positive(quote.and_then(|q| q.ask)),
        }
    }
}

/// A fresh quote for one instrument; `None` when the snapshot doesn't list it.
pub async fn fetch_quote(
    api: &dyn ReadOnlyApi,
    instrument_id: &str,
) -> Result<Option<PaperQuote>, AppError> {
    let env: Envelope<serde_json::Value> = api
        .get_json(
            SNAPSHOT_PATH,
            &[("instrument_ids", instrument_id.to_string())],
        )
        .await?;
    let list: Vec<MarketDataSnapshot> = match env.data {
        Some(data) if !data.is_null() => serde_json::from_value(data)?,
        _ => Vec::new(),
    };
    Ok(list
        .iter()
        .find(|s| s.instrument_id == instrument_id)
        .map(PaperQuote::from_snapshot))
}

/// The price an order fills at against `quote` right now, or `None` if it doesn't fill
/// (no ask/bid on its side, or a limit that isn't marketable yet).
///
/// - BUY uses the ask: MARKET always; LIMIT when `ask ≤ limit`.
/// - SELL uses the bid: MARKET always; LIMIT when `bid ≥ limit`.
///
/// A LIMIT without a limit price never fills (the ledger refuses such orders anyway).
pub fn fill_price(
    side: PaperSide,
    order_type: PaperOrderType,
    limit_price: Option<Decimal>,
    quote: &PaperQuote,
) -> Option<Decimal> {
    let px = match side {
        PaperSide::Buy => quote.ask?,
        PaperSide::Sell => quote.bid?,
    };
    match order_type {
        PaperOrderType::Market => Some(px),
        PaperOrderType::Limit => {
            let limit = limit_price?;
            let marketable = match side {
                PaperSide::Buy => px <= limit,
                PaperSide::Sell => px >= limit,
            };
            marketable.then_some(px)
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use rust_decimal_macros::dec;
    use serde_json::json;

    use super::*;
    use crate::clearstreet::read_only::ReadOnlyClient;
    use crate::testing::fake_api::{AAPL_ID, FakeApi};

    fn quote(bid: Option<Decimal>, ask: Option<Decimal>) -> PaperQuote {
        PaperQuote {
            instrument_id: AAPL_ID.into(),
            symbol: "AAPL".into(),
            bid,
            ask,
        }
    }

    #[test]
    fn market_buy_at_ask_sell_at_bid() {
        let q = quote(Some(dec!(214.90)), Some(dec!(215.10)));
        assert_eq!(
            fill_price(PaperSide::Buy, PaperOrderType::Market, None, &q),
            Some(dec!(215.10))
        );
        assert_eq!(
            fill_price(PaperSide::Sell, PaperOrderType::Market, None, &q),
            Some(dec!(214.90))
        );
    }

    #[test]
    fn limit_fills_only_when_marketable_at_the_quote() {
        let q = quote(Some(dec!(214.90)), Some(dec!(215.10)));
        let buy = |l| fill_price(PaperSide::Buy, PaperOrderType::Limit, Some(l), &q);
        let sell = |l| fill_price(PaperSide::Sell, PaperOrderType::Limit, Some(l), &q);
        assert_eq!(
            buy(dec!(216)),
            Some(dec!(215.10)),
            "fills at the ask, not the limit"
        );
        assert_eq!(buy(dec!(215.10)), Some(dec!(215.10)));
        assert_eq!(buy(dec!(215.09)), None, "rests");
        assert_eq!(sell(dec!(214)), Some(dec!(214.90)));
        assert_eq!(sell(dec!(214.91)), None, "rests");
        assert_eq!(
            fill_price(PaperSide::Buy, PaperOrderType::Limit, None, &q),
            None
        );
    }

    #[test]
    fn no_price_on_the_side_means_no_fill() {
        let q = quote(None, Some(dec!(215.10)));
        assert_eq!(
            fill_price(PaperSide::Sell, PaperOrderType::Market, None, &q),
            None
        );
        let q = quote(Some(dec!(214.90)), None);
        assert_eq!(
            fill_price(PaperSide::Buy, PaperOrderType::Market, None, &q),
            None
        );
    }

    fn snapshot(bid: Option<&str>, ask: Option<&str>) -> serde_json::Value {
        json!({
            "instrument_id": AAPL_ID,
            "symbol": "AAPL",
            "session": { "ohlv_applicable": true },
            "last_quote": { "bid": bid, "ask": ask },
            "short_sale_restricted": false
        })
    }

    #[tokio::test]
    async fn fetch_quote_reads_the_snapshot_and_drops_non_positive_prices() {
        let fake =
            Arc::new(FakeApi::new().with_snapshots(vec![snapshot(Some("0"), Some("215.10"))]));
        let ro = ReadOnlyClient::new(fake.clone());
        let q = fetch_quote(&ro, AAPL_ID)
            .await
            .expect("ok")
            .expect("listed");
        assert_eq!(q, quote(None, Some(dec!(215.10))));
        assert_eq!(fetch_quote(&ro, "other").await.expect("ok"), None);
        assert!(
            fake.calls()
                .iter()
                .all(|c| c.method == reqwest::Method::GET && c.path == SNAPSHOT_PATH)
        );
    }
}
