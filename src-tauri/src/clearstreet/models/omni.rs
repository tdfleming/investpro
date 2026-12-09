//! Omni AI: threads, messages, pollable responses and structured actions.
//! Chart, suggested-action, custom and screener payloads are kept as raw JSON until a UI
//! needs them.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::{NewOrderRequest, ReplaceOrderRequest, lenient_datetime};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ResponseStatus {
    Queued,
    Running,
    Succeeded,
    Failed,
    Canceled,
    Steered,
    Merged,
    #[serde(other)]
    Other,
}

impl ResponseStatus {
    /// Polling stops on these (PLAN.md §11). `Steered`/`Merged` continue in another
    /// response (`continued_in_response_id`).
    pub fn is_final(self) -> bool {
        matches!(self, Self::Succeeded | Self::Failed | Self::Canceled)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationMode {
    Instant,
    DeepInsights,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Capability {
    PrefillOrder,
    OpenChart,
    OpenScreener,
    OpenEntitlementConsent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum MessageRole {
    User,
    Assistant,
    #[serde(other)]
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MessageOutcome {
    Completed,
    Errored,
    Canceled,
    Steered,
    Merged,
    #[serde(other)]
    Other,
}

/// `ErrorStatus`: Omni's error payload. `code == "execution_interrupted"` means "send again".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OmniError {
    pub code: String,
    pub message: String,
    #[serde(default)]
    pub details: Option<serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Response {
    pub id: String,
    pub thread_id: String,
    pub status: ResponseStatus,
    #[serde(default)]
    pub content: Option<Content>,
    #[serde(default)]
    pub continued_in_response_id: Option<String>,
    #[serde(default)]
    pub error: Option<OmniError>,
    #[serde(default)]
    pub output_message_id: Option<String>,
    #[serde(default)]
    pub output_message_seq: Option<i64>,
    #[serde(default)]
    pub user_message_id: Option<String>,
    #[serde(default)]
    pub user_message_seq: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Content {
    pub parts: Vec<ContentPart>,
}

/// A response/message content part, tagged by `type`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ContentPart {
    Text {
        text: String,
    },
    Thinking {
        thoughts: Vec<String>,
    },
    StructuredAction(StructuredActionPart),
    Chart {
        payload: serde_json::Value,
    },
    SuggestedActions {
        payload: serde_json::Value,
    },
    Custom {
        payload: serde_json::Value,
    },
    #[serde(other)]
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StructuredActionPart {
    pub action_id: String,
    pub action: StructuredAction,
    pub clicked: bool,
    #[serde(default)]
    pub clicked_item_ids: Vec<String>,
    #[serde(default)]
    pub item_id: Option<String>,
}

/// Keyed by the action name (`{"prefill_order": {...}}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StructuredAction {
    PrefillOrder(PrefillOrderAction),
    OpenChart(OpenChartAction),
    /// Passed through, with filter literals rewritten from numbers to exact decimal text
    /// (`screener::stringify_filter_numbers`) so the UI never sees a float there.
    #[serde(deserialize_with = "open_screener_action")]
    OpenScreener(serde_json::Value),
    OpenEntitlementConsent(OpenEntitlementConsentAction),
}

fn open_screener_action<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<serde_json::Value, D::Error> {
    let mut v = serde_json::Value::deserialize(d)?;
    super::screener::stringify_filter_numbers(&mut v);
    Ok(v)
}

/// Tagged by `action_type`. All three only fill in forms (SAFETY.md S-13).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action_type", rename_all = "SCREAMING_SNAKE_CASE")]
pub enum PrefillOrderAction {
    New {
        orders: Vec<PrefillNewOrderRequest>,
    },
    Cancel {
        orders: Vec<PrefillCancelOrderRequest>,
    },
    Modify {
        orders: Vec<PrefillModifyOrderRequest>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrefillNewOrderRequest {
    #[serde(flatten)]
    pub order: NewOrderRequest,
    #[serde(default)]
    pub item_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrefillCancelOrderRequest {
    pub account_id: i64,
    pub order_id: String,
    #[serde(default)]
    pub item_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PrefillModifyOrderRequest {
    #[serde(default)]
    pub account_id: Option<i64>,
    pub order_id: String,
    #[serde(flatten)]
    pub changes: ReplaceOrderRequest,
    #[serde(default)]
    pub item_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenChartAction {
    pub symbol: String,
    #[serde(default)]
    pub timeframe: Option<String>,
    #[serde(default)]
    pub item_id: Option<String>,
    #[serde(default)]
    pub extras: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OpenEntitlementConsentAction {
    pub account_ids: Vec<i64>,
    pub agreement_key: String,
    pub entitlement_codes: Vec<String>,
    pub reason: String,
    #[serde(default)]
    pub item_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Thread {
    pub id: String,
    pub title: String,
    #[serde(with = "lenient_datetime")]
    pub created_at: DateTime<Utc>,
    #[serde(with = "lenient_datetime")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub id: String,
    pub thread_id: String,
    pub seq: i64,
    pub role: MessageRole,
    pub outcome: MessageOutcome,
    pub content: Content,
    /// The API sends `2026-04-16 09:20:17 +0000` here, not RFC 3339.
    #[serde(with = "lenient_datetime")]
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub error: Option<OmniError>,
    #[serde(default)]
    pub context: Option<serde_json::Value>,
}

/// `EntitlementAgreementResource`: a signable agreement for the consent screen. Passed to
/// the UI unchanged (snake_case).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntitlementAgreementResource {
    pub agreement_id: String,
    pub agreement_key: String,
    pub version: i32,
    pub title: String,
    pub document_content: String,
    pub document_sha256: String,
    pub entitlement_codes: Vec<String>,
}

/// `EntitlementStatusResource`: whether one entitlement is on for one account.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct EntitlementStatusResource {
    pub account_id: i64,
    pub entitlement_code: String,
    pub enabled: bool,
}

/// `CreateThreadResponse` / `CreateMessageResponse` (the fields we use).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CreateTurnResponse {
    pub response_id: String,
    pub thread_id: String,
    #[serde(default)]
    pub user_message_id: Option<String>,
    #[serde(default)]
    pub user_message_seq: Option<i64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::models::fixtures::data_of_all;
    use crate::clearstreet::models::{OrderType, Side};
    use rust_decimal_macros::dec;
    use serde_json::json;

    #[test]
    fn parses_response_examples() {
        let all: Vec<Response> = data_of_all("omni_response");
        assert!(all.iter().any(|r| r.status == ResponseStatus::Succeeded));
        assert!(
            all.iter().any(
                |r| r.status == ResponseStatus::Steered && r.continued_in_response_id.is_some()
            )
        );
        let parts = &all
            .iter()
            .find(|r| r.status == ResponseStatus::Succeeded)
            .expect("one")
            .content
            .as_ref()
            .expect("content")
            .parts;
        assert!(matches!(parts[0], ContentPart::Text { .. }));
        assert!(matches!(parts[1], ContentPart::Thinking { .. }));
    }

    #[test]
    fn open_screener_filter_numbers_reach_the_ui_as_strings() {
        let part: ContentPart = serde_json::from_value(json!({
            "type": "structured_action",
            "action_id": "a5", "clicked": false,
            "action": { "open_screener": {
                "filters": [
                    { "left": { "name": "market_cap" }, "op": { "name": "GREATER_OR_EQUAL" },
                      "right": [{ "value": 1000000000.0 }] },
                    { "left": { "name": "sector" }, "op": { "name": "EQUAL" },
                      "right": [{ "value": "Technology" }] }
                ],
                "unknown_key": 1
            }}
        }))
        .expect("parses");
        let out = serde_json::to_value(&part).expect("serialises");
        let filters = &out["action"]["open_screener"]["filters"];
        assert_eq!(filters[0]["right"][0]["value"], json!("1000000000"));
        assert_eq!(filters[1]["right"][0]["value"], json!("Technology"));
        assert_eq!(out["action"]["open_screener"]["unknown_key"], json!(1));

        // A malformed payload still parses (the UI shows "Unsupported suggestion.").
        let odd: ContentPart = serde_json::from_value(json!({
            "type": "structured_action", "action_id": "a6", "clicked": false,
            "action": { "open_screener": "nope" }
        }))
        .expect("parses");
        assert!(matches!(odd, ContentPart::StructuredAction(_)));
    }

    #[test]
    fn parses_threads_and_messages_with_space_timestamps() {
        let threads: Vec<Vec<Thread>> = data_of_all("omni_threads");
        assert!(!threads[0].is_empty());
        let messages: Vec<Vec<Message>> = data_of_all("omni_messages");
        assert!(messages[0].iter().any(|m| m.role == MessageRole::Assistant));
    }

    #[test]
    fn parses_a_prefill_new_order_action() {
        let part: ContentPart = serde_json::from_value(json!({
            "type": "structured_action",
            "action_id": "a1", "clicked": false,
            "action": { "prefill_order": { "action_type": "NEW", "orders": [{
                "symbol": "AAPL", "side": "BUY", "quantity": "1", "order_type": "LIMIT",
                "time_in_force": "DAY", "limit_price": "150.00"
            }]}}
        }))
        .expect("parses");
        let ContentPart::StructuredAction(part) = part else {
            panic!("structured action")
        };
        let StructuredAction::PrefillOrder(PrefillOrderAction::New { orders }) = part.action else {
            panic!("prefill new")
        };
        assert_eq!(orders[0].order.side, Side::Buy);
        assert_eq!(orders[0].order.order_type, OrderType::Limit);
        assert_eq!(orders[0].order.limit_price, Some(dec!(150.00)));
    }

    #[test]
    fn parses_prefill_modify_and_cancel() {
        let modify: PrefillOrderAction = serde_json::from_value(json!({
            "action_type": "MODIFY",
            "orders": [{ "account_id": 100019, "limit_price": "178.00", "order_id": "019d" }]
        }))
        .expect("parses");
        let PrefillOrderAction::Modify { orders } = modify else {
            panic!("modify")
        };
        assert_eq!(orders[0].changes.limit_price, Some(dec!(178.00)));
        let cancel: PrefillOrderAction = serde_json::from_value(json!({
            "action_type": "CANCEL", "orders": [{ "account_id": 1, "order_id": "019d" }]
        }))
        .expect("parses");
        assert!(matches!(cancel, PrefillOrderAction::Cancel { .. }));
    }

    #[test]
    fn unknown_part_types_do_not_break_parsing() {
        let part: ContentPart =
            serde_json::from_value(json!({ "type": "video", "url": "x" })).expect("parses");
        assert_eq!(part, ContentPart::Unknown);
    }

    #[test]
    fn final_statuses() {
        assert!(ResponseStatus::Succeeded.is_final());
        assert!(!ResponseStatus::Steered.is_final());
        assert!(!ResponseStatus::Running.is_final());
    }
}
