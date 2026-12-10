//! The one error type every command returns (docs/IPC.md § Errors).
//!
//! Serialised to the UI as `{ kind, message, requestId?, details? }`. `message` is a
//! user-facing sentence; technical detail goes to the logs, never into `message`.

use std::collections::BTreeMap;

use serde::Serialize;

/// What went wrong, as the UI sees it. Serialised in `snake_case` to match IPC.md.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    /// 401: key expired or revoked.
    Unauthorized,
    /// 403: key not allowed to do this.
    Forbidden,
    /// Our own validation failed; `details` holds field errors.
    Validation,
    /// ClearStreet 4xx with an envelope error.
    Api,
    /// 429.
    RateLimited,
    /// Timeout, DNS, TLS or connection failure.
    Network,
    /// ClearStreet 5xx after retries (GET only).
    Server,
    /// A safety gate refused the action (live off, short not allowed, token expired…).
    Blocked,
    /// The user pressed the safe button in a native dialog.
    CancelledByUser,
    /// An order-changing request timed out; see SAFETY.md §5.
    OutcomeUnknown,
    /// No API key loaded.
    NotConnected,
    /// A bug or unexpected state on our side.
    Internal,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, thiserror::Error)]
#[serde(rename_all = "camelCase")]
#[error("{message}")]
pub struct AppError {
    pub kind: ErrorKind,
    pub message: String,
    /// ClearStreet `metadata.request_id`, when there was a response.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    /// Extra structured detail, e.g. `{ "limitPrice": "Required for limit orders." }`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<BTreeMap<String, String>>,
    /// HTTP status of the ClearStreet response that caused this error, when there was one.
    /// Lets services treat e.g. a 404 as "none", and the UI tell a 409 "already exists"
    /// apart without matching message text (IPC.md § Errors `httpStatus`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
}

impl AppError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
            request_id: None,
            details: None,
            http_status: None,
        }
    }

    pub fn with_request_id(mut self, request_id: impl Into<String>) -> Self {
        self.request_id = Some(request_id.into());
        self
    }

    pub fn with_http_status(mut self, status: u16) -> Self {
        self.http_status = Some(status);
        self
    }

    /// True when ClearStreet answered 404.
    pub fn is_not_found(&self) -> bool {
        self.http_status == Some(404)
    }

    pub fn with_details(mut self, details: BTreeMap<String, String>) -> Self {
        self.details = Some(details);
        self
    }

    pub fn unauthorized() -> Self {
        Self::new(
            ErrorKind::Unauthorized,
            "Key expired or revoked. Paste a new key to reconnect.",
        )
    }

    /// UI_SPEC §6.2: ClearStreet's own reason goes in brackets when it gave one.
    pub fn forbidden(api_message: &str) -> Self {
        let reason = api_message.trim();
        let message = if reason.is_empty() {
            MSG_FORBIDDEN.to_string()
        } else {
            format!("{MSG_FORBIDDEN} ({reason})")
        };
        Self::new(ErrorKind::Forbidden, message)
    }

    pub fn validation(details: BTreeMap<String, String>) -> Self {
        Self::new(ErrorKind::Validation, "Some fields need attention.").with_details(details)
    }

    pub fn api(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Api, message)
    }

    pub fn rate_limited() -> Self {
        Self::new(
            ErrorKind::RateLimited,
            "ClearStreet is rate limiting requests. Wait a moment, then try again.",
        )
    }

    pub fn network(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Network, message)
    }

    pub fn server() -> Self {
        Self::new(
            ErrorKind::Server,
            "ClearStreet had a problem. Try again in a moment.",
        )
    }

    pub fn blocked(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Blocked, message)
    }

    pub fn cancelled_by_user() -> Self {
        Self::new(ErrorKind::CancelledByUser, "Cancelled. Nothing was sent.")
    }

    pub fn outcome_unknown() -> Self {
        Self::new(
            ErrorKind::OutcomeUnknown,
            "ClearStreet didn't confirm in time, so it may or may not have gone through. Nothing was retried. Check the order list before you act on it again.",
        )
    }

    pub fn not_connected() -> Self {
        Self::new(
            ErrorKind::NotConnected,
            "Connect your ClearStreet account first.",
        )
    }

    /// `internal` with a user-facing `message`; must not carry technical detail.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Internal, message)
    }

    /// `internal` whose technical `cause` (an IO error, a path…) goes to the log only;
    /// the UI gets the plain `message`.
    pub fn internal_with_cause(message: impl Into<String>, cause: impl std::fmt::Display) -> Self {
        let message = message.into();
        tracing::error!(error = %cause, %message, "internal error");
        Self::internal(message)
    }

    /// A state that should be impossible. `detail` is for the log; the UI gets
    /// [`MSG_BUG`]. Deliberately says nothing about retrying.
    pub fn bug(detail: impl std::fmt::Display) -> Self {
        tracing::error!(detail = %detail, "unexpected state (bug)");
        Self::internal(MSG_BUG)
    }
}

/// `forbidden` text (UI_SPEC §6.2), before ClearStreet's reason.
pub const MSG_FORBIDDEN: &str = "ClearStreet says this key isn't allowed to do that.";

/// Generic `internal` text for a bug on our side. It never suggests trying again: the
/// failed step might have been part of an order change.
pub const MSG_BUG: &str = "Something went wrong inside InvestPro. This is a bug; please report it.";

impl From<tokio::task::JoinError> for AppError {
    fn from(err: tokio::task::JoinError) -> Self {
        AppError::bug(format_args!("background task failed: {err}"))
    }
}

impl From<reqwest::Error> for AppError {
    fn from(err: reqwest::Error) -> Self {
        // Technical detail goes to the log only; the UI gets a plain sentence.
        tracing::warn!(error = %err, "http request failed");
        if err.is_timeout() {
            AppError::network(
                "ClearStreet didn't respond in time. Check your connection and try again.",
            )
        } else {
            AppError::network("Couldn't reach ClearStreet. Check your connection and try again.")
        }
    }
}

impl From<serde_json::Error> for AppError {
    fn from(err: serde_json::Error) -> Self {
        tracing::error!(error = %err, "unexpected JSON shape");
        AppError::internal("Got an unexpected response. This is a bug; please report it.")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kind_of(err: AppError) -> serde_json::Value {
        serde_json::to_value(err).expect("serialisable")["kind"].clone()
    }

    #[test]
    fn every_constructor_serialises_the_right_kind() {
        let cases = [
            (AppError::unauthorized(), "unauthorized"),
            (AppError::forbidden("nope"), "forbidden"),
            (AppError::validation(BTreeMap::new()), "validation"),
            (AppError::api("bad"), "api"),
            (AppError::rate_limited(), "rate_limited"),
            (AppError::network("down"), "network"),
            (AppError::server(), "server"),
            (AppError::blocked("no"), "blocked"),
            (AppError::cancelled_by_user(), "cancelled_by_user"),
            (AppError::outcome_unknown(), "outcome_unknown"),
            (AppError::not_connected(), "not_connected"),
            (AppError::internal("bug"), "internal"),
        ];
        for (err, kind) in cases {
            assert_eq!(kind_of(err), json!(kind));
        }
    }

    #[test]
    fn optional_fields_are_omitted_when_absent() {
        let v = serde_json::to_value(AppError::api("Bad request")).expect("serialisable");
        assert_eq!(v, json!({ "kind": "api", "message": "Bad request" }));
    }

    #[test]
    fn request_id_and_details_use_camel_case() {
        let mut details = BTreeMap::new();
        details.insert(
            "limitPrice".to_string(),
            "Required for limit orders.".to_string(),
        );
        let v = serde_json::to_value(AppError::validation(details).with_request_id("ea0b1c2d"))
            .expect("serialisable");
        assert_eq!(v["requestId"], json!("ea0b1c2d"));
        assert_eq!(
            v["details"]["limitPrice"],
            json!("Required for limit orders.")
        );
    }

    #[test]
    fn http_status_is_sent_when_known() {
        let v = serde_json::to_value(AppError::api("Already there").with_http_status(409))
            .expect("serialisable");
        assert_eq!(
            v,
            json!({ "kind": "api", "message": "Already there", "httpStatus": 409 })
        );
    }

    #[test]
    fn display_is_the_user_message() {
        assert_eq!(AppError::api("Bad request").to_string(), "Bad request");
    }

    /// The exact wire names from IPC.md § Errors (and `AppErrorKind` in src/lib/types.ts).
    /// The match is exhaustive, so a new variant fails to compile until it is listed here.
    fn ipc_name(kind: ErrorKind) -> &'static str {
        match kind {
            ErrorKind::Unauthorized => "unauthorized",
            ErrorKind::Forbidden => "forbidden",
            ErrorKind::Validation => "validation",
            ErrorKind::Api => "api",
            ErrorKind::RateLimited => "rate_limited",
            ErrorKind::Network => "network",
            ErrorKind::Server => "server",
            ErrorKind::Blocked => "blocked",
            ErrorKind::CancelledByUser => "cancelled_by_user",
            ErrorKind::OutcomeUnknown => "outcome_unknown",
            ErrorKind::NotConnected => "not_connected",
            ErrorKind::Internal => "internal",
        }
    }

    const ALL_KINDS: [ErrorKind; 12] = [
        ErrorKind::Unauthorized,
        ErrorKind::Forbidden,
        ErrorKind::Validation,
        ErrorKind::Api,
        ErrorKind::RateLimited,
        ErrorKind::Network,
        ErrorKind::Server,
        ErrorKind::Blocked,
        ErrorKind::CancelledByUser,
        ErrorKind::OutcomeUnknown,
        ErrorKind::NotConnected,
        ErrorKind::Internal,
    ];

    #[test]
    fn every_kind_serialises_as_documented() {
        for kind in ALL_KINDS {
            assert_eq!(
                serde_json::to_value(kind).expect("serialisable"),
                json!(ipc_name(kind))
            );
        }
    }

    #[test]
    fn full_error_shape_uses_the_documented_keys() {
        let mut details = BTreeMap::new();
        details.insert("quantity".to_string(), "Enter a quantity.".to_string());
        let v = serde_json::to_value(
            AppError::validation(details)
                .with_request_id("rid-1")
                .with_http_status(400),
        )
        .expect("serialisable");
        let mut keys: Vec<&str> = v
            .as_object()
            .expect("object")
            .keys()
            .map(String::as_str)
            .collect();
        keys.sort_unstable();
        assert_eq!(
            keys,
            ["details", "httpStatus", "kind", "message", "requestId"]
        );
    }

    /// Default copy for each kind, as listed in UI_SPEC §6.4. Every one is a plain
    /// sentence: no Rust/serde/HTTP jargon, no placeholders.
    #[test]
    fn default_messages_are_plain_sentences() {
        let defaults = [
            AppError::unauthorized(),
            AppError::forbidden(""),
            AppError::validation(BTreeMap::new()),
            AppError::rate_limited(),
            AppError::server(),
            AppError::cancelled_by_user(),
            AppError::outcome_unknown(),
            AppError::not_connected(),
            AppError::bug("x"),
        ];
        for e in defaults {
            let m = &e.message;
            assert!(m.ends_with('.'), "{m}");
            for jargon in [
                "{", "Error", "error:", "HTTP", "http", "serde", "panicked", "JSON",
            ] {
                assert!(!m.contains(jargon), "{m} contains {jargon}");
            }
        }
    }

    #[test]
    fn forbidden_adds_clearstreets_reason_only_when_there_is_one() {
        assert_eq!(
            AppError::forbidden("Trading not permitted").message,
            "ClearStreet says this key isn't allowed to do that. (Trading not permitted)"
        );
        assert_eq!(
            AppError::forbidden("  ").message,
            "ClearStreet says this key isn't allowed to do that."
        );
    }

    #[test]
    fn outcome_unknown_never_suggests_retrying() {
        let m = AppError::outcome_unknown().message;
        assert!(m.contains("Check the order list"), "{m}");
        assert!(m.contains("Nothing was retried"), "{m}");
        assert!(!m.to_lowercase().contains("try again"), "{m}");
    }

    #[test]
    fn causes_stay_out_of_the_message() {
        let e = AppError::internal_with_cause(
            "Couldn't save the key file.",
            "Permission denied (os error 13) at /home/u/.local/share/key.json",
        );
        assert_eq!(e.kind, ErrorKind::Internal);
        assert_eq!(e.message, "Couldn't save the key file.");
        let b = AppError::bug("audit row 7 already has an outcome");
        assert_eq!(b.message, MSG_BUG);
        assert!(!b.message.to_lowercase().contains("try again"));
    }

    #[tokio::test]
    async fn a_panicked_background_task_becomes_a_plain_bug_message() {
        let join_err = tokio::spawn(async { panic!("boom at src/x.rs:1") })
            .await
            .expect_err("task panicked");
        let e = AppError::from(join_err);
        assert_eq!(e.kind, ErrorKind::Internal);
        assert_eq!(e.message, MSG_BUG);
    }

    #[test]
    fn json_errors_become_internal_without_serde_detail() {
        let err = serde_json::from_str::<u32>("\"x\"").expect_err("bad json");
        let e = AppError::from(err);
        assert_eq!(e.kind, ErrorKind::Internal);
        assert!(!e.message.contains("invalid type"), "{}", e.message);
    }

    #[tokio::test]
    async fn reqwest_errors_become_network() {
        // Port 9 (discard) on localhost is closed on CI and dev machines alike.
        let err = reqwest::Client::new()
            .get("http://127.0.0.1:9/")
            .send()
            .await
            .expect_err("connection should fail");
        assert_eq!(AppError::from(err).kind, ErrorKind::Network);
    }
}
