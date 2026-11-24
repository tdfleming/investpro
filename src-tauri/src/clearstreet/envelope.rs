//! The response envelope every ClearStreet endpoint uses: `{ data, error, metadata }`
//! (PLAN.md §5; spec schemas `BaseResponse`, `ApiError`, `ResponseMetadata`).

use serde::{Deserialize, Serialize};

/// `metadata` block. `request_id` is logged on every error.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResponseMetadata {
    /// Spec-required, but defaulted so a malformed gateway error still parses.
    #[serde(default)]
    pub request_id: String,
    #[serde(default)]
    pub next_page_token: Option<String>,
    #[serde(default)]
    pub previous_page_token: Option<String>,
    #[serde(default)]
    pub page_number: Option<i32>,
    #[serde(default)]
    pub total_items: Option<i64>,
    #[serde(default)]
    pub total_pages: Option<i32>,
}

/// The `error` object. `details` is free-form per the spec (`ErrorDetails` = array of
/// objects); order risk checks put `{ subject: "order:<id>", type, description }` there.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ApiError {
    pub code: i32,
    pub message: String,
    #[serde(default)]
    pub details: Option<Vec<serde_json::Value>>,
}

/// A parsed ClearStreet response.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Envelope<T> {
    #[serde(default = "none")]
    pub data: Option<T>,
    #[serde(default)]
    pub error: Option<ApiError>,
    #[serde(default)]
    pub metadata: ResponseMetadata,
    /// HTTP status of the response. Not part of the JSON; set by the client.
    #[serde(skip)]
    pub http_status: u16,
}

fn none<T>() -> Option<T> {
    None
}

impl<T> Envelope<T> {
    /// Request ID for logs and `AppError.requestId`; `None` when the server sent none.
    pub fn request_id(&self) -> Option<&str> {
        (!self.metadata.request_id.is_empty()).then_some(self.metadata.request_id.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn parses_a_success_envelope() {
        let body = json!({
            "data": [{ "id": 19816 }],
            "error": null,
            "metadata": { "request_id": "ea0b1c2d", "next_page_token": "abc", "total_items": 3 }
        });
        let env: Envelope<Vec<Value>> = serde_json::from_value(body).expect("parses");
        assert_eq!(env.data.as_ref().map(Vec::len), Some(1));
        assert!(env.error.is_none());
        assert_eq!(env.request_id(), Some("ea0b1c2d"));
        assert_eq!(env.metadata.next_page_token.as_deref(), Some("abc"));
        assert_eq!(env.metadata.total_items, Some(3));
    }

    #[test]
    fn parses_an_error_envelope_with_details() {
        // Shape of the spec's NoBuyingPower example (POST /orders 400).
        let body = json!({
            "error": {
                "code": 400,
                "message": "Risk check failed",
                "details": [{ "subject": "order:019d", "type": "BUYING_POWER",
                              "description": "Buying Power: required > available" }]
            },
            "metadata": { "request_id": "00bf689a" }
        });
        let env: Envelope<Value> = serde_json::from_value(body).expect("parses");
        assert!(env.data.is_none());
        let err = env.error.expect("error present");
        assert_eq!(err.code, 400);
        assert_eq!(err.details.expect("details")[0]["type"], "BUYING_POWER");
    }

    #[test]
    fn tolerates_missing_metadata() {
        let env: Envelope<Value> =
            serde_json::from_value(json!({ "error": { "code": 502, "message": "Bad gateway" } }))
                .expect("parses");
        assert_eq!(env.request_id(), None);
    }
}
