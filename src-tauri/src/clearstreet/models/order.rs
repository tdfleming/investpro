//! Orders: `Order`, `NewOrderRequest`, `ReplaceOrderRequest`, `OrderStrategy` and the
//! preview types (`OrderPreviewEntry`, `OrderPreview`, …).

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use super::{
    OrderStatus, OrderType, PositionIntent, SecurityType, Side, TimeInForce, TrailingOffsetType,
    dec, dec_opt,
};
use crate::clearstreet::envelope::ApiError;

/// Execution strategy object (spec `OrderStrategy`), tagged by `type`. **Not** a bare
/// string: the API wants `{"type":"SOR"}`. DMA requires a `destination`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum OrderStrategy {
    Sor,
    Vwap {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_at: Option<DateTime<Utc>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_at: Option<DateTime<Utc>>,
    },
    Twap {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        start_at: Option<DateTime<Utc>>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        end_at: Option<DateTime<Utc>>,
    },
    Dma {
        destination: String,
    },
    #[serde(other)]
    Other,
}

/// Request body item for `POST …/orders` and `POST …/orders/preview`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NewOrderRequest {
    /// Client order ID (`ip-<uuidv7>`, max 64 chars, unique per account). Comes back in
    /// responses as `client_order_id` (SAFETY.md S-11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Ticker or OSI symbol, exact. Either this or `instrument_id`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub symbol: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_id: Option<String>,
    pub side: Side,
    #[serde(with = "dec")]
    pub quantity: Decimal,
    pub order_type: OrderType,
    pub time_in_force: TimeInForce,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "dec_opt")]
    pub limit_price: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "dec_opt")]
    pub stop_price: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "dec_opt")]
    pub trailing_offset: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailing_offset_type: Option<TrailingOffsetType>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "dec_opt")]
    pub limit_offset: Option<Decimal>,
    /// Required when `time_in_force` is `GOOD_TILL_DATE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended_hours: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy: Option<OrderStrategy>,
    /// Always set explicitly by the core (SAFETY.md S-10).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position_intent: Option<PositionIntent>,
}

/// Body of `PATCH …/orders/{order_id}`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ReplaceOrderRequest {
    #[serde(default, skip_serializing_if = "Option::is_none", with = "dec_opt")]
    pub quantity: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "dec_opt")]
    pub limit_price: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "dec_opt")]
    pub stop_price: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "dec_opt")]
    pub trailing_offset: Option<Decimal>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailing_offset_type: Option<TrailingOffsetType>,
    #[serde(default, skip_serializing_if = "Option::is_none", with = "dec_opt")]
    pub limit_offset: Option<Decimal>,
}

/// An order as returned by the API.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Order {
    pub id: String,
    pub client_order_id: String,
    pub account_id: i64,
    #[serde(default)]
    pub symbol: Option<String>,
    #[serde(default)]
    pub instrument_id: Option<String>,
    #[serde(default)]
    pub instrument_type: Option<SecurityType>,
    pub side: Side,
    pub status: OrderStatus,
    pub order_type: OrderType,
    pub time_in_force: TimeInForce,
    #[serde(with = "dec")]
    pub quantity: Decimal,
    #[serde(with = "dec")]
    pub filled_quantity: Decimal,
    #[serde(with = "dec")]
    pub leaves_quantity: Decimal,
    #[serde(default, with = "dec_opt")]
    pub average_fill_price: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub limit_price: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub stop_price: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub limit_offset: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub trailing_offset: Option<Decimal>,
    #[serde(default)]
    pub trailing_offset_type: Option<TrailingOffsetType>,
    #[serde(default, with = "dec_opt")]
    pub trailing_limit_px: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub trailing_stop_px: Option<Decimal>,
    #[serde(default, with = "dec_opt")]
    pub trailing_watermark_px: Option<Decimal>,
    #[serde(default)]
    pub trailing_watermark_ts: Option<DateTime<Utc>>,
    #[serde(default)]
    pub strategy: Option<OrderStrategy>,
    #[serde(default)]
    pub extended_hours: Option<bool>,
    #[serde(default)]
    pub expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub releases_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub details: Vec<String>,
    pub venue: String,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub underlying_instrument_id: Option<String>,
    #[serde(default)]
    pub underlying_instrument_type: Option<SecurityType>,
}

/// One entry of the preview response, matched to our order by `id` (the client ID).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderPreviewEntry {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(flatten)]
    pub outcome: OrderPreviewOutcome,
}

/// Either a successful preview or why it failed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OrderPreviewOutcome {
    Preview { preview: Box<OrderPreview> },
    Error { error: ApiError },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderPreview {
    pub account_id: i64,
    pub currency: String,
    pub amount: OrderPreviewAmount,
    pub buying_power: OrderPreviewDelta,
    pub equity: OrderPreviewDelta,
    /// Non-blocking warnings from the risk engine.
    pub errors: Vec<OrderPreviewError>,
    pub margin_details: OrderPreviewMarginDetails,
    pub positions: Vec<OrderPreviewPosition>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderPreviewAmount {
    #[serde(with = "dec")]
    pub gross_amount: Decimal,
    #[serde(with = "dec")]
    pub net_amount: Decimal,
}

/// Before/after values as if the order fully filled.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderPreviewDelta {
    #[serde(with = "dec")]
    pub before: Decimal,
    #[serde(with = "dec")]
    pub after: Decimal,
    #[serde(with = "dec")]
    pub change: Decimal,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderPreviewError {
    #[serde(rename = "type")]
    pub error_type: String,
    pub description: String,
    #[serde(default)]
    pub metadata: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderPreviewMarginDetails {
    pub initial_margin_excess: OrderPreviewDelta,
    pub initial_margin_requirement: OrderPreviewDelta,
    pub maintenance_margin_excess: OrderPreviewDelta,
    pub maintenance_margin_requirement: OrderPreviewDelta,
    pub overnight_margin_excess: OrderPreviewDelta,
    pub overnight_margin_requirement: OrderPreviewDelta,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OrderPreviewPosition {
    pub instrument_id: String,
    pub symbol: String,
    pub quantity: OrderPreviewDelta,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;
    use rust_decimal_macros::dec;
    use serde_json::json;

    #[test]
    fn parses_order_list_and_submit_examples() {
        let lists: Vec<Vec<Order>> = data_of_all("orders");
        assert!(!lists[0].is_empty());
        let submitted: Vec<Vec<Order>> = data_of_all("submit_orders");
        assert!(
            submitted
                .iter()
                .flatten()
                .any(|o| o.order_type == OrderType::TrailingStopLimit
                    && o.limit_offset == Some(dec!(0.50)))
        );
        assert!(
            submitted
                .iter()
                .flatten()
                .all(|o| o.client_order_id.starts_with("my-ref-id"))
        );
    }

    #[test]
    fn parses_preview_examples_including_per_order_errors() {
        let all: Vec<Vec<OrderPreviewEntry>> = data_of_all("preview");
        let entries: Vec<&OrderPreviewEntry> = all.iter().flatten().collect();
        assert!(
            entries
                .iter()
                .any(|e| matches!(e.outcome, OrderPreviewOutcome::Preview { .. }))
        );
        assert!(
            entries
                .iter()
                .any(|e| matches!(e.outcome, OrderPreviewOutcome::Error { .. }))
        );
        let preview = entries.iter().find_map(|e| match &e.outcome {
            OrderPreviewOutcome::Preview { preview } => Some(preview),
            _ => None,
        });
        let bp = &preview.expect("a preview").buying_power;
        assert_eq!(bp.after - bp.before, bp.change);
    }

    #[test]
    fn new_order_request_round_trips_with_string_prices() {
        let req = NewOrderRequest {
            id: Some("ip-0193a7f2-0000-7000-8000-000000000000".into()),
            symbol: Some("TSLA  250117C00190000".into()),
            instrument_id: None,
            side: Side::Sell,
            quantity: dec!(2),
            order_type: OrderType::Limit,
            time_in_force: TimeInForce::Day,
            limit_price: Some(dec!(17.85)),
            stop_price: None,
            trailing_offset: None,
            trailing_offset_type: None,
            limit_offset: None,
            expires_at: None,
            extended_hours: Some(false),
            strategy: Some(OrderStrategy::Dma {
                destination: "XNAS".into(),
            }),
            position_intent: Some(PositionIntent::Close),
        };
        let v = serde_json::to_value(&req).expect("serialises");
        assert_eq!(
            v,
            json!({
                "id": "ip-0193a7f2-0000-7000-8000-000000000000",
                "symbol": "TSLA  250117C00190000",
                "side": "SELL",
                "quantity": "2",
                "order_type": "LIMIT",
                "time_in_force": "DAY",
                "limit_price": "17.85",
                "extended_hours": false,
                "strategy": { "type": "DMA", "destination": "XNAS" },
                "position_intent": "CLOSE"
            })
        );
        let back: NewOrderRequest = serde_json::from_value(v).expect("parses");
        assert_eq!(back, req);
    }

    #[test]
    fn strategy_shapes() {
        assert_eq!(
            serde_json::to_value(OrderStrategy::Sor).ok(),
            Some(json!({ "type": "SOR" }))
        );
        let vwap: OrderStrategy =
            serde_json::from_value(json!({ "type": "VWAP" })).expect("parses");
        assert_eq!(
            vwap,
            OrderStrategy::Vwap {
                start_at: None,
                end_at: None
            }
        );
        let unknown: OrderStrategy =
            serde_json::from_value(json!({ "type": "ICEBERG" })).expect("parses");
        assert_eq!(unknown, OrderStrategy::Other);
    }

    #[test]
    fn replace_request_omits_unset_fields() {
        let req = ReplaceOrderRequest {
            limit_price: Some(dec!(178.00)),
            ..Default::default()
        };
        assert_eq!(
            serde_json::to_value(req).ok(),
            Some(json!({ "limit_price": "178.00" }))
        );
    }
}
