//! The Anthropic seam: the [`AnthropicApi`] trait, the request body rules (SAFETY.md C-2),
//! the response types and the `stop_reason` gate (C-9).

use std::time::Duration;

use async_trait::async_trait;
use secrecy::SecretString;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};

use crate::error::{AppError, ErrorKind};

/// UI copy (UI_SPEC.md §10.9, SAFETY.md C-9).
pub const MSG_UNAVAILABLE: &str = "Coach unavailable. Try again in a moment.";
pub const MSG_CUT_OFF: &str = "The coach's answer was cut off. Try a shorter question.";
pub const MSG_ANSWER_TOO_LONG: &str =
    "The coach's answer was too long to show. Try a shorter question.";
pub const MSG_REFUSED: &str = "The coach can't help with that one.";
pub const MSG_KEY_REJECTED: &str = "That Anthropic key was rejected.";
pub const MSG_KEY_NEEDS_WORKSPACE: &str = "This key covers your whole Anthropic organization. \
    Create one for a single workspace and paste that instead.";

/// `anthropic-beta` value that `fallbacks: "default"` needs.
pub const FALLBACK_BETA: &str = "server-side-fallback-2026-07-01";

/// The only models the coach may ask for (IPC.md `CoachModel`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CoachModel {
    #[serde(rename = "claude-opus-5-5")]
    Opus,
    #[serde(rename = "claude-sonnet-5-5")]
    Sonnet,
    #[serde(rename = "claude-haiku-5-5")]
    Haiku,
}

impl CoachModel {
    pub const ALL: [CoachModel; 3] = [Self::Opus, Self::Sonnet, Self::Haiku];

    pub fn id(self) -> &'static str {
        match self {
            Self::Opus => "claude-opus-5-5",
            Self::Sonnet => "claude-sonnet-5-5",
            Self::Haiku => "claude-haiku-5-5",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|m| m.id() == id)
    }

    /// Haiku 5.5 has no server-side refusal fallback; asking for one is a 400.
    pub fn supports_fallback(self) -> bool {
        self != Self::Haiku
    }
}

/// `output_config.effort` (IPC.md `CoachEffort`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CoachEffort {
    Low,
    Medium,
    High,
    Xhigh,
    Max,
}

/// Builds a request body that satisfies C-2. Build bodies with this rather than by hand.
#[derive(Debug, Clone)]
pub struct MessagesRequest {
    pub model: CoachModel,
    pub max_tokens: u32,
    pub effort: CoachEffort,
    /// `system` text blocks (the last stable one may carry `cache_control`).
    pub system: Vec<Value>,
    pub tools: Vec<Value>,
    pub messages: Vec<Value>,
    /// `output_config.format`, for structured output.
    pub format: Option<Value>,
}

impl MessagesRequest {
    pub fn body(&self) -> Value {
        let mut output_config = json!({ "effort": self.effort });
        if let Some(format) = &self.format {
            output_config["format"] = format.clone();
        }
        let mut body = json!({
            "model": self.model.id(),
            "max_tokens": self.max_tokens,
            "messages": self.messages,
            "output_config": output_config,
        });
        if !self.system.is_empty() {
            body["system"] = json!(self.system);
        }
        if !self.tools.is_empty() {
            body["tools"] = json!(self.tools);
        }
        if self.model.supports_fallback() {
            body["fallbacks"] = json!("default");
        }
        body
    }
}

/// Every top-level body field the coach may send. `stream` is set by the client. Notably
/// absent: sampling parameters, `thinking` and `inference_geo`.
const ALLOWED_BODY_FIELDS: [&str; 8] = [
    "model",
    "max_tokens",
    "system",
    "tools",
    "tool_choice",
    "messages",
    "output_config",
    "fallbacks",
];

/// C-2: refuses a body the API would reject or the app must never send. Run by the real
/// client and the fake before every request; nothing is sent on `Err`.
pub fn check_body(body: &Value) -> Result<(), CoachError> {
    let bad = |what: &str| Err(CoachError::InvalidBody(what.to_owned()));
    let Some(fields) = body.as_object() else {
        return bad("body isn't an object");
    };
    if let Some(name) = fields
        .keys()
        .find(|k| !ALLOWED_BODY_FIELDS.contains(&k.as_str()))
    {
        return bad(&format!("field not allowed: {name}"));
    }
    let Some(model) = body["model"].as_str().and_then(CoachModel::from_id) else {
        return bad("unknown model");
    };
    if body["max_tokens"].as_u64().is_none_or(|n| n == 0) {
        return bad("max_tokens missing");
    }
    match body["messages"].as_array().and_then(|m| m.last()) {
        None => return bad("no messages"),
        Some(last) if last["role"] == "assistant" => return bad("assistant prefill"),
        Some(_) => {}
    }
    if let Some(choice) = fields.get("tool_choice")
        && choice["type"] != "auto"
    {
        return bad("tool_choice must be auto");
    }
    if let Some(fallbacks) = fields.get("fallbacks") {
        if !model.supports_fallback() {
            return bad("fallbacks isn't supported by this model");
        }
        if fallbacks != "default" {
            return bad("fallbacks must be \"default\"");
        }
    }
    Ok(())
}

/// What can go wrong with a coach request. Never carries the key, the prompt, or any text
/// the API returned (only its short machine codes).
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoachError {
    #[error("no Anthropic key is set")]
    NoKey,
    /// 401, or a key that can't be an HTTP header.
    #[error("the Anthropic key was rejected")]
    KeyRejected,
    /// A key scoped to the whole organization: the API wants a workspace named on every
    /// request, which the app doesn't do. Trying again can't help.
    #[error("the Anthropic key isn't scoped to one workspace")]
    KeyNeedsWorkspace,
    /// Our own bug: the body breaks C-2. Nothing was sent.
    #[error("invalid request body: {0}")]
    InvalidBody(String),
    #[error("HTTP {status} ({error_type:?}, {error_code:?})")]
    Status {
        status: u16,
        error_type: Option<String>,
        /// e.g. `enforced_spend_limit_reached` (the account's own monthly cap).
        error_code: Option<String>,
    },
    /// The connection couldn't be made (DNS, TLS, refused): nothing was sent.
    #[error("couldn't reach the API")]
    Network,
    /// The connection was lost after the request went out, before any response. The API
    /// may have processed (and billed) it.
    #[error("the connection was lost")]
    Dropped,
    /// The request, the stream's idle limit or the total limit ran out.
    #[error("timed out")]
    Timeout,
    /// The connection ended after the response had started.
    #[error("the response was interrupted")]
    Interrupted,
    /// An `error` event inside a stream.
    #[error("error in the stream ({error_type:?})")]
    Stream { error_type: Option<String> },
    #[error("unexpected response: {0}")]
    BadResponse(&'static str),
    /// A reply, a stream or an answer past the app's size limits.
    #[error("the response was too large")]
    TooLarge,
    /// An attempt that would be free, after one that was `Dropped` and may have been billed.
    #[error("{0} (after a lost connection)")]
    AfterDropped(Box<CoachError>),
    /// The stream's receiver was dropped.
    #[error("cancelled")]
    Cancelled,
    /// `stop_reason: "max_tokens"`.
    #[error("the answer was cut off")]
    CutOff,
    /// `stop_reason: "refusal"`.
    #[error("refused ({category:?})")]
    Refused { category: Option<String> },
    #[error("unexpected stop_reason {0:?}")]
    UnexpectedStop(Option<String>),
}

/// The monthly spend cap of the user's own Anthropic account: retrying can't help.
const SPEND_LIMIT_CODE: &str = "enforced_spend_limit_reached";

/// How the API's message for a key that isn't scoped to one workspace starts. The 400 has no
/// code of its own (platform.claude.com/docs/en/manage-claude/api-keys#select-a-workspace).
/// If the wording changes, the user gets the general message again.
const NEEDS_WORKSPACE: &str = "This API key is not scoped to a workspace";

impl CoachError {
    /// From a non-2xx response. Its `message` is dropped, as it may quote the request; it is
    /// only compared with [`NEEDS_WORKSPACE`].
    pub fn from_status(status: u16, body: &Value) -> Self {
        if status == 401 {
            return Self::KeyRejected;
        }
        if status == 400
            && body["error"]["message"]
                .as_str()
                .is_some_and(|m| m.starts_with(NEEDS_WORKSPACE))
        {
            return Self::KeyNeedsWorkspace;
        }
        Self::Status {
            status,
            error_type: short_code(&body["error"]["type"]),
            error_code: short_code(&body["error"]["details"]["error_code"]),
        }
    }

    /// The last error of a call whose earlier attempt was `Dropped`. That attempt may have
    /// been billed, so the whole call must not settle as free.
    pub fn after_dropped(self) -> Self {
        match self {
            Self::Network => Self::Dropped,
            // These count at the worst case already.
            Self::Dropped | Self::Timeout | Self::AfterDropped(_) => self,
            err => Self::AfterDropped(Box::new(err)),
        }
    }

    /// SAFETY.md §9.4: only these, and only before any byte of an answer has arrived.
    pub fn is_retryable(&self) -> bool {
        match self {
            Self::Network | Self::Dropped => true,
            Self::Status {
                status, error_code, ..
            } => {
                matches!(status, 429 | 500 | 529) && error_code.as_deref() != Some(SPEND_LIMIT_CODE)
            }
            _ => false,
        }
    }
}

/// A short machine code (`overloaded_error`, `cyber`). Anything else becomes `other`, so
/// free text from the API can't reach a log line through these fields.
pub(super) fn short_code(value: &Value) -> Option<String> {
    let s = value.as_str()?;
    let ok = !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'));
    Some(if ok { s } else { "other" }.to_owned())
}

impl From<CoachError> for AppError {
    /// `unauthorized` and `not_connected` are never used: they mean the ClearStreet session.
    fn from(err: CoachError) -> Self {
        let err = match err {
            CoachError::AfterDropped(last) => *last,
            err => err,
        };
        let (kind, message) = match &err {
            CoachError::NoKey => (ErrorKind::Blocked, MSG_UNAVAILABLE),
            CoachError::KeyRejected => (ErrorKind::Validation, MSG_KEY_REJECTED),
            CoachError::KeyNeedsWorkspace => (ErrorKind::Validation, MSG_KEY_NEEDS_WORKSPACE),
            CoachError::Status { status: 429, .. } => (ErrorKind::RateLimited, MSG_UNAVAILABLE),
            CoachError::Status { status, .. } if *status >= 500 => {
                (ErrorKind::Server, MSG_UNAVAILABLE)
            }
            CoachError::Status { .. } => (ErrorKind::Api, MSG_UNAVAILABLE),
            CoachError::Stream { .. } => (ErrorKind::Server, MSG_UNAVAILABLE),
            CoachError::Network
            | CoachError::Dropped
            | CoachError::Timeout
            | CoachError::Interrupted => (ErrorKind::Network, MSG_UNAVAILABLE),
            CoachError::Cancelled => (ErrorKind::CancelledByUser, "Cancelled."),
            CoachError::CutOff => (ErrorKind::Api, MSG_CUT_OFF),
            CoachError::TooLarge => (ErrorKind::Api, MSG_ANSWER_TOO_LONG),
            CoachError::Refused { .. } => (ErrorKind::Api, MSG_REFUSED),
            CoachError::InvalidBody(_)
            | CoachError::BadResponse(_)
            // Never nested.
            | CoachError::AfterDropped(_)
            | CoachError::UnexpectedStop(_) => (ErrorKind::Internal, MSG_UNAVAILABLE),
        };
        AppError::new(kind, message)
    }
}

fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// Token counts of one attempt, or of the attempt that produced the message.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub struct TokenCounts {
    #[serde(default, deserialize_with = "null_default")]
    pub input_tokens: u64,
    #[serde(default, deserialize_with = "null_default")]
    pub output_tokens: u64,
    #[serde(default, deserialize_with = "null_default")]
    pub cache_creation_input_tokens: u64,
    #[serde(default, deserialize_with = "null_default")]
    pub cache_read_input_tokens: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Usage {
    #[serde(flatten)]
    pub tokens: TokenCounts,
    /// Per attempt, when the API sent it: this is what is billed (the top-level counts
    /// leave out an attempt that declined).
    #[serde(default, deserialize_with = "null_default")]
    pub iterations: Vec<UsageIteration>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct UsageIteration {
    /// `message`, `fallback_message`, or a type added later.
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(flatten)]
    pub tokens: TokenCounts,
}

#[derive(Debug, Clone, Deserialize)]
struct StopDetails {
    #[serde(default)]
    category: Value,
}

/// A finished Messages API response. The content is only reachable through
/// [`MessagesResponse::finish`], which checks `stop_reason` first (C-9). `usage` is always
/// readable: a refused or cut-off answer can still cost money.
#[derive(Clone, Deserialize)]
pub struct MessagesResponse {
    #[serde(default)]
    pub id: String,
    /// The model that produced the message (differs from the request after a fallback).
    pub model: String,
    #[serde(default, deserialize_with = "null_default")]
    content: Vec<Value>,
    #[serde(default)]
    stop_reason: Option<String>,
    #[serde(default)]
    stop_details: Option<StopDetails>,
    #[serde(default, deserialize_with = "null_default")]
    pub usage: Usage,
}

/// Leaves out the content, so a `?response` in a log line can't write the answer.
impl std::fmt::Debug for MessagesResponse {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MessagesResponse")
            .field("id", &self.id)
            .field("model", &self.model)
            .field("stop_reason", &self.stop_reason)
            .field("usage", &self.usage)
            .finish_non_exhaustive()
    }
}

/// One tool the model asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolUse {
    pub id: String,
    pub name: String,
    pub input: Map<String, Value>,
}

/// What a response with a usable `stop_reason` means.
#[derive(Debug, Clone, PartialEq)]
pub enum Finish {
    /// `end_turn`: the whole answer.
    Answer { text: String },
    /// `tool_use`: run `tools`, then continue with an assistant message holding exactly
    /// `assistant_content`, followed by a user message with the results.
    ToolUse {
        tools: Vec<ToolUse>,
        assistant_content: Vec<Value>,
    },
}

impl MessagesResponse {
    /// The stop reason as a short machine code, for the usage row. Use
    /// [`MessagesResponse::finish`] to decide what the answer means.
    pub fn stop_code(&self) -> Option<String> {
        short_code(&json!(self.stop_reason))
    }

    /// The content blocks as sent, for the live eval's transcripts. Use
    /// [`MessagesResponse::finish`] for the answer.
    pub fn content(&self) -> &[Value] {
        &self.content
    }

    /// C-9: `stop_reason` first, content second. `route` is only for the log line.
    pub fn finish(&self, route: &str) -> Result<Finish, CoachError> {
        match self.stop_reason.as_deref() {
            Some("end_turn") => Ok(Finish::Answer {
                text: self.content.iter().filter_map(text_of).collect(),
            }),
            Some("tool_use") => self.tool_use(),
            Some("max_tokens") => {
                tracing::info!(route, "coach answer cut off at max_tokens");
                Err(CoachError::CutOff)
            }
            Some("refusal") => {
                let category = self
                    .stop_details
                    .as_ref()
                    .and_then(|d| short_code(&d.category));
                tracing::info!(
                    route,
                    category = category.as_deref().unwrap_or("none"),
                    "coach request refused"
                );
                Err(CoachError::Refused { category })
            }
            other => {
                let reason = other.and_then(|r| short_code(&json!(r)));
                tracing::error!(route, stop_reason = ?reason, "unexpected coach stop_reason");
                Err(CoachError::UnexpectedStop(reason))
            }
        }
    }

    /// After a fallback, the declined model's unfinished work comes before the last
    /// `fallback` block: its tool calls must not run, and only its text may be sent back.
    fn tool_use(&self) -> Result<Finish, CoachError> {
        let handoff = self
            .content
            .iter()
            .rposition(|b| b["type"] == "fallback")
            .unwrap_or(0);
        let tools = self.content[handoff..]
            .iter()
            .filter(|b| b["type"] == "tool_use")
            .map(|b| {
                Some(ToolUse {
                    id: b["id"].as_str()?.to_owned(),
                    name: b["name"].as_str()?.to_owned(),
                    input: b["input"].as_object()?.clone(),
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or(CoachError::BadResponse("malformed tool_use block"))?;
        if tools.is_empty() {
            return Err(CoachError::BadResponse("tool_use without a tool"));
        }
        let assistant_content = self
            .content
            .iter()
            .enumerate()
            .filter(|(i, b)| *i >= handoff || b["type"] == "text" || b["type"] == "fallback")
            .map(|(_, b)| b.clone())
            .collect();
        Ok(Finish::ToolUse {
            tools,
            assistant_content,
        })
    }

    /// True when a fallback model produced this message: a `fallback` block, or (for a
    /// follow-up turn, which has no block) a `fallback_message` usage entry.
    pub fn served_by_fallback(&self) -> bool {
        self.content.iter().any(|b| b["type"] == "fallback")
            || self
                .usage
                .iterations
                .iter()
                .any(|i| i.kind == "fallback_message")
    }

    /// "Answered by {model}" for an answer from the fallback model (C-9).
    pub fn answered_by_label(&self) -> Option<String> {
        self.served_by_fallback()
            .then(|| format!("Answered by {}", self.model))
    }
}

fn text_of(block: &Value) -> Option<&str> {
    if block["type"] == "text" {
        block["text"].as_str()
    } else {
        None
    }
}

/// Progress of a streamed answer. Provisional: show it, but only
/// [`MessagesResponse::finish`] says whether the answer is complete.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StreamEvent {
    TextDelta(String),
    ToolStart { name: String },
}

/// The Messages API, behind a trait so tests use `FakeAnthropic` (TESTING.md §7.1).
#[async_trait]
pub trait AnthropicApi: Send + Sync {
    /// POST /v1/messages, not streamed. `body` is the full request without `stream`
    /// ([`MessagesRequest::body`]); the implementation adds the headers. `timeout` covers
    /// the whole call, retries included (normally [`super::client::REQUEST_TIMEOUT`]).
    async fn messages(
        &self,
        body: Value,
        timeout: Duration,
    ) -> Result<MessagesResponse, CoachError>;

    /// POST /v1/messages with `"stream": true`. Sends progress on `tx` and returns the
    /// assembled message. Dropping the receiver stops the request (`Cancelled`).
    async fn messages_stream(
        &self,
        body: Value,
        tx: tokio::sync::mpsc::Sender<StreamEvent>,
    ) -> Result<MessagesResponse, CoachError>;

    /// POST /v1/messages/count_tokens → `input_tokens`. Takes the same body as
    /// [`AnthropicApi::messages`]; fields that endpoint doesn't have are left out.
    async fn count_tokens(&self, body: Value) -> Result<u64, CoachError>;

    /// GET /v1/models?limit=1 with this key (C-1 validation). Never logs the key.
    async fn validate_key(&self, key: &SecretString) -> Result<(), CoachError>;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::logging::test_support::capture;

    fn request(model: CoachModel) -> MessagesRequest {
        MessagesRequest {
            model,
            max_tokens: 2000,
            effort: CoachEffort::Low,
            system: vec![
                json!({ "type": "text", "text": "S", "cache_control": { "type": "ephemeral" } }),
            ],
            tools: vec![],
            messages: vec![json!({ "role": "user", "content": "What is an ETF?" })],
            format: None,
        }
    }

    fn response(value: Value) -> MessagesResponse {
        serde_json::from_value(value).expect("response")
    }

    #[test]
    fn c2_body_has_no_sampling_thinking_or_prefill_and_tool_choice_auto() {
        for model in CoachModel::ALL {
            let body = request(model).body();
            check_body(&body).expect("valid");
            for absent in [
                "temperature",
                "top_p",
                "top_k",
                "thinking",
                "inference_geo",
                "tool_choice",
                "stream",
            ] {
                assert!(body.get(absent).is_none(), "{model:?} sends {absent}");
            }
            assert_eq!(body["output_config"], json!({ "effort": "low" }));
            let fallbacks = body.get("fallbacks");
            match model {
                CoachModel::Haiku => assert_eq!(fallbacks, None),
                _ => assert_eq!(fallbacks, Some(&json!("default"))),
            }
        }

        let with = |key: &str, value: Value| {
            let mut body = request(CoachModel::Opus).body();
            body[key] = value;
            body
        };
        check_body(&with("tool_choice", json!({ "type": "auto" }))).expect("auto is fine");
        let prefill =
            json!([{ "role": "user", "content": "x" }, { "role": "assistant", "content": "{" }]);
        for bad in [
            with("temperature", json!(1)),
            with("top_p", json!(1)),
            with("top_k", json!(1)),
            with("thinking", json!({ "type": "adaptive" })),
            with("inference_geo", json!("us")),
            with("tool_choice", json!({ "type": "any" })),
            with("tool_choice", json!({ "type": "tool", "name": "x" })),
            with("messages", prefill),
            with("messages", json!([])),
            with("fallbacks", json!([{ "model": "claude-opus-4-8" }])),
            with("model", json!("claude-something-else")),
            // Haiku with the Opus body's `fallbacks`.
            with("model", json!("claude-haiku-5-5")),
            with("max_tokens", json!(0)),
            json!("text"),
        ] {
            assert!(
                matches!(check_body(&bad), Err(CoachError::InvalidBody(_))),
                "{bad}"
            );
        }
    }

    #[test]
    fn tools_and_format_go_where_the_api_expects_them() {
        let mut r = request(CoachModel::Opus);
        r.tools = vec![json!({ "name": "get_quote", "strict": true })];
        r.format = Some(json!({ "type": "json_schema", "schema": {} }));
        let body = r.body();
        assert_eq!(body["tools"][0]["name"], "get_quote");
        assert_eq!(body["output_config"]["format"]["type"], "json_schema");
        assert_eq!(body["output_config"]["effort"], "low");
    }

    /// The cache half of the name is structural here: a cut-off response yields an error
    /// without any text, so there is nothing to cache
    /// (`c9_max_tokens_not_cached_and_message_shown` in `run_tests.rs`).
    #[test]
    fn a_cut_off_answer_is_an_error_without_text() {
        let r = response(json!({
            "model": "claude-opus-5-5", "stop_reason": "max_tokens",
            "content": [{ "type": "text", "text": "PARTIAL" }],
            "usage": { "input_tokens": 10, "output_tokens": 2000 }
        }));
        let err = r.finish("ask").expect_err("cut off");
        assert_eq!(err, CoachError::CutOff);
        assert!(!format!("{err:?} {r:?}").contains("PARTIAL"));
        assert_eq!(
            AppError::from(err).message,
            "The coach's answer was cut off. Try a shorter question."
        );
        // Still paid for.
        assert_eq!(r.usage.tokens.output_tokens, 2000);
    }

    #[test]
    fn c9_refusal_logs_category_only() {
        let r = response(json!({
            "model": "claude-opus-5-5", "stop_reason": "refusal",
            "stop_details": { "type": "refusal", "category": "cyber", "explanation": "EXPLAINED" },
            "content": [{ "type": "text", "text": "PARTIAL" }]
        }));
        let mut result = None;
        let log = capture(|| result = Some(r.finish("ask")));
        let err = result.expect("ran").expect_err("refused");
        assert_eq!(
            err,
            CoachError::Refused {
                category: Some("cyber".into())
            }
        );
        assert!(log.contains("category=\"cyber\""), "{log}");
        assert!(
            !log.contains("EXPLAINED") && !log.contains("PARTIAL"),
            "{log}"
        );
        assert_eq!(
            AppError::from(err).message,
            "The coach can't help with that one."
        );
    }

    #[test]
    fn refusal_without_details_or_content_is_still_a_refusal() {
        for details in [
            json!(null),
            json!({ "type": "refusal", "category": null }),
            json!({}),
        ] {
            let r = response(json!({
                "model": "m", "stop_reason": "refusal", "stop_details": details, "content": []
            }));
            assert_eq!(r.finish("ask"), Err(CoachError::Refused { category: None }));
        }
        // Free text where a code belongs never reaches the log or the error.
        assert_eq!(
            short_code(&json!("user asked about X")),
            Some("other".into())
        );
    }

    #[test]
    fn c9_fallback_answer_labelled() {
        let by_block = response(json!({
            "model": "claude-opus-4-8", "stop_reason": "end_turn",
            "content": [
                { "type": "fallback", "from": { "model": "claude-opus-5-5" }, "to": { "model": "claude-opus-4-8" } },
                { "type": "text", "text": "Hi" }
            ]
        }));
        let sticky = response(json!({
            "model": "claude-opus-4-8", "stop_reason": "end_turn",
            "content": [{ "type": "text", "text": "Hi" }],
            "usage": { "input_tokens": 1, "output_tokens": 1, "iterations": [
                { "type": "fallback_message", "model": "claude-opus-4-8", "input_tokens": 1, "output_tokens": 1 }
            ] }
        }));
        for r in [by_block, sticky] {
            assert_eq!(
                r.answered_by_label().as_deref(),
                Some("Answered by claude-opus-4-8")
            );
            assert_eq!(r.finish("ask"), Ok(Finish::Answer { text: "Hi".into() }));
        }
        let normal = response(json!({
            "model": "claude-opus-5-5", "stop_reason": "end_turn", "content": [],
            "usage": { "iterations": [{ "type": "message", "model": "claude-opus-5-5" }] }
        }));
        assert_eq!(normal.answered_by_label(), None);
    }

    #[test]
    fn other_stop_reasons_are_internal() {
        for reason in [
            json!("pause_turn"),
            json!("stop_sequence"),
            json!("new_one"),
            json!(null),
        ] {
            let r = response(json!({
                "model": "m", "stop_reason": reason, "content": [{ "type": "text", "text": "x" }]
            }));
            let err = r.finish("ask").expect_err("unexpected");
            assert!(matches!(err, CoachError::UnexpectedStop(_)), "{err:?}");
            assert_eq!(AppError::from(err).kind, ErrorKind::Internal);
        }
    }

    #[test]
    fn tool_use_returns_tools_and_the_content_to_send_back() {
        let content = json!([
            { "type": "thinking", "thinking": "", "signature": "sig" },
            { "type": "text", "text": "Checking." },
            { "type": "something_new", "x": 1 },
            { "type": "tool_use", "id": "t1", "name": "get_quote", "input": { "symbol": "AAPL" } }
        ]);
        let r = response(json!({ "model": "m", "stop_reason": "tool_use", "content": content }));
        let Ok(Finish::ToolUse {
            tools,
            assistant_content,
        }) = r.finish("ask")
        else {
            panic!("tool use");
        };
        assert_eq!(tools.len(), 1);
        assert_eq!(
            (tools[0].id.as_str(), tools[0].name.as_str()),
            ("t1", "get_quote")
        );
        assert_eq!(tools[0].input["symbol"], "AAPL");
        assert_eq!(json!(assistant_content), content);

        for bad in [
            json!([]),
            json!([{ "type": "tool_use", "id": "t", "name": "n", "input": null }]),
        ] {
            let r = response(json!({ "model": "m", "stop_reason": "tool_use", "content": bad }));
            assert!(matches!(r.finish("ask"), Err(CoachError::BadResponse(_))));
        }
    }

    #[test]
    fn a_declined_models_tool_calls_never_run() {
        let r = response(
            json!({ "model": "m", "stop_reason": "tool_use", "content": [
            { "type": "thinking", "thinking": "", "signature": "old" },
            { "type": "text", "text": "Part" },
            { "type": "tool_use", "id": "old", "name": "a", "input": {} },
            { "type": "fallback", "from": {}, "to": {} },
            { "type": "thinking", "thinking": "", "signature": "new" },
            { "type": "tool_use", "id": "new", "name": "b", "input": {} }
        ] }),
        );
        let Ok(Finish::ToolUse {
            tools,
            assistant_content,
        }) = r.finish("ask")
        else {
            panic!("tool use");
        };
        assert_eq!(
            tools.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(),
            ["new"]
        );
        let kinds: Vec<_> = assistant_content
            .iter()
            .map(|b| b["type"].as_str().unwrap_or_default())
            .collect();
        assert_eq!(kinds, ["text", "fallback", "thinking", "tool_use"]);
    }

    #[test]
    fn usage_tolerates_nulls_and_missing_fields() {
        let r = response(json!({ "model": "m", "usage": {
            "input_tokens": 5, "output_tokens": 7, "cache_read_input_tokens": 3,
            "cache_creation_input_tokens": null, "iterations": null, "service_tier": "standard"
        } }));
        assert_eq!(
            r.usage.tokens,
            TokenCounts {
                input_tokens: 5,
                output_tokens: 7,
                cache_creation_input_tokens: 0,
                cache_read_input_tokens: 3
            }
        );
        assert!(r.usage.iterations.is_empty());
    }

    #[test]
    fn errors_never_look_like_a_clearstreet_session_problem() {
        let status = |s| CoachError::from_status(s, &json!({}));
        let cases = [
            (CoachError::NoKey, ErrorKind::Blocked),
            (status(401), ErrorKind::Validation),
            (status(403), ErrorKind::Api),
            (status(429), ErrorKind::RateLimited),
            (status(529), ErrorKind::Server),
            (CoachError::Timeout, ErrorKind::Network),
            (CoachError::Stream { error_type: None }, ErrorKind::Server),
            (CoachError::Cancelled, ErrorKind::CancelledByUser),
        ];
        for (err, kind) in cases {
            let app = AppError::from(err);
            assert_eq!(app.kind, kind);
            assert!(!app.message.contains("ClearStreet"));
        }
    }

    #[test]
    fn model_and_effort_names_match_the_ipc_contract() {
        for m in CoachModel::ALL {
            assert_eq!(json!(m), json!(m.id()));
            assert_eq!(CoachModel::from_id(m.id()), Some(m));
        }
        assert_eq!(
            json!([
                CoachEffort::Low,
                CoachEffort::Medium,
                CoachEffort::High,
                CoachEffort::Xhigh,
                CoachEffort::Max
            ]),
            json!(["low", "medium", "high", "xhigh", "max"])
        );
    }
}
