//! `FakeAnthropic`: a scripted [`AnthropicApi`] (docs/TESTING.md §7.1). It applies the same
//! body rules as the real client, records every request body, and streams through the real
//! assembler. It never opens a socket.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use async_trait::async_trait;
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::coach::api::{AnthropicApi, CoachError, MessagesResponse, StreamEvent, check_body};
use crate::coach::sse::{Assembler, SseEvent};

/// `validate_key` rejects this key, like the mock server.
pub const BAD_KEY: &str = "bad";

/// One scripted answer to `messages` or `messages_stream`.
#[derive(Debug, Clone)]
pub struct Reply(Result<Value, CoachError>);

impl Reply {
    /// `model: null` is filled in with the requested model.
    fn message(stop_reason: &str, content: Value) -> Self {
        Self(Ok(json!({
            "id": "msg_fake", "type": "message", "role": "assistant", "model": null,
            "content": content, "stop_reason": stop_reason, "stop_sequence": null,
            "stop_details": null,
            "usage": {
                "input_tokens": 100, "output_tokens": 20,
                "cache_creation_input_tokens": 0, "cache_read_input_tokens": 0
            }
        })))
    }

    /// Any content blocks, e.g. a thinking block before a tool call.
    pub fn content(stop_reason: &str, content: Value) -> Self {
        Self::message(stop_reason, content)
    }

    pub fn text(text: &str) -> Self {
        Self::message("end_turn", json!([{ "type": "text", "text": text }]))
    }

    /// A structured-output answer: the JSON is the text.
    pub fn json(value: Value) -> Self {
        Self::text(&value.to_string())
    }

    pub fn tool_use(name: &str, input: Value) -> Self {
        Self::message(
            "tool_use",
            json!([{ "type": "tool_use", "id": format!("toolu_{name}"), "name": name, "input": input }]),
        )
    }

    pub fn refusal(category: &str) -> Self {
        let mut reply = Self::message("refusal", json!([]));
        if let Ok(m) = &mut reply.0 {
            m["stop_details"] =
                json!({ "type": "refusal", "category": category, "explanation": "Declined." });
        }
        reply
    }

    pub fn max_tokens(partial: &str) -> Self {
        Self::message("max_tokens", json!([{ "type": "text", "text": partial }]))
    }

    /// An HTTP error, as the real client reports it (after its retries).
    pub fn status(status: u16) -> Self {
        Self(Err(CoachError::from_status(status, &Value::Null)))
    }

    pub fn timeout() -> Self {
        Self(Err(CoachError::Timeout))
    }

    /// The requested model declined before any output and `model` answered.
    pub fn fallback(model: &str, text: &str) -> Self {
        let mut reply = Self::message(
            "end_turn",
            json!([
                { "type": "fallback", "from": { "model": null }, "to": { "model": model },
                  "trigger": { "type": "refusal", "category": "cyber" } },
                { "type": "text", "text": text }
            ]),
        );
        if let Ok(m) = &mut reply.0 {
            m["model"] = json!(model);
            m["usage"]["iterations"] = json!([
                { "type": "message", "model": null, "input_tokens": 100, "output_tokens": 0 },
                { "type": "fallback_message", "model": model, "input_tokens": 100, "output_tokens": 20 }
            ]);
        }
        reply
    }

    /// An answer whose `model` is spelled `model` (the API may add a date), no fallback.
    pub fn served_as(model: &str, text: &str) -> Self {
        let mut reply = Self::text(text);
        if let Ok(m) = &mut reply.0 {
            m["model"] = json!(model);
        }
        reply
    }

    /// A short answer with exactly these token counts.
    pub fn usage(input: u64, output: u64, cache_write: u64, cache_read: u64) -> Self {
        let mut reply = Self::text("OK.");
        if let Ok(m) = &mut reply.0 {
            m["usage"] = json!({
                "input_tokens": input, "output_tokens": output,
                "cache_creation_input_tokens": cache_write, "cache_read_input_tokens": cache_read
            });
        }
        reply
    }

    fn into_message(self, requested: &Value) -> Result<Value, CoachError> {
        let mut m = self.0?;
        let fill = |slot: Option<&mut Value>| {
            if let Some(slot) = slot.filter(|s| s.is_null()) {
                *slot = requested.clone();
            }
        };
        fill(m.pointer_mut("/model"));
        fill(m.pointer_mut("/content/0/from/model"));
        fill(m.pointer_mut("/usage/iterations/0/model"));
        Ok(m)
    }
}

#[derive(Default)]
pub struct FakeAnthropic {
    replies: Mutex<VecDeque<Reply>>,
    calls: Mutex<Vec<Value>>,
    /// Requests of any kind, `count_tokens` and `validate_key` included.
    requests: AtomicUsize,
}

impl FakeAnthropic {
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds replies; each request takes the next one, and running out is a test failure.
    pub fn script(self, replies: impl IntoIterator<Item = Reply>) -> Self {
        self.replies.lock().expect("lock").extend(replies);
        self
    }

    /// Every `messages` / `messages_stream` body so far, as passed in.
    pub fn calls(&self) -> Vec<Value> {
        self.calls.lock().expect("lock").clone()
    }

    /// How many requests of any kind would have reached the network.
    pub fn requests(&self) -> usize {
        self.requests.load(Ordering::SeqCst)
    }

    fn next(&self, body: Value) -> Result<Value, CoachError> {
        check_body(&body)?;
        self.requests.fetch_add(1, Ordering::SeqCst);
        let model = body["model"].clone();
        self.calls.lock().expect("lock").push(body);
        self.replies
            .lock()
            .expect("lock")
            .pop_front()
            .expect("FakeAnthropic ran out of scripted replies")
            .into_message(&model)
    }
}

#[async_trait]
impl AnthropicApi for FakeAnthropic {
    async fn messages(
        &self,
        body: Value,
        _timeout: Duration,
    ) -> Result<MessagesResponse, CoachError> {
        let message = self.next(body)?;
        Ok(serde_json::from_value(message).expect("a valid scripted message"))
    }

    async fn messages_stream(
        &self,
        body: Value,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<MessagesResponse, CoachError> {
        let message = self.next(body)?;
        let mut assembler = Assembler::default();
        for event in sse_events(&message) {
            if let Some(progress) = assembler.apply(&event)? {
                tx.send(progress).await.map_err(|_| CoachError::Cancelled)?;
            }
        }
        assembler.into_response()
    }

    /// Characters ÷ 4, like the mock server.
    async fn count_tokens(&self, body: Value) -> Result<u64, CoachError> {
        check_body(&body)?;
        self.requests.fetch_add(1, Ordering::SeqCst);
        Ok(body.to_string().chars().count() as u64 / 4)
    }

    async fn validate_key(&self, key: &SecretString) -> Result<(), CoachError> {
        self.requests.fetch_add(1, Ordering::SeqCst);
        if key.expose_secret() == BAD_KEY {
            return Err(CoachError::KeyRejected);
        }
        Ok(())
    }
}

/// The documented event stream for a finished `message`: text and tool input are split
/// into several deltas, other blocks arrive whole.
pub fn sse_events(message: &Value) -> Vec<SseEvent> {
    let mut events = Vec::new();
    let mut push = |data: Value| {
        events.push(SseEvent {
            name: data["type"].as_str().expect("type").to_owned(),
            data: data.to_string(),
        });
    };
    let mut start = message.clone();
    start["content"] = json!([]);
    start["stop_reason"] = Value::Null;
    start["stop_details"] = Value::Null;
    start["usage"]["output_tokens"] = json!(1);
    push(json!({ "type": "message_start", "message": start }));
    push(json!({ "type": "ping" }));
    for (index, block) in message["content"]
        .as_array()
        .expect("content")
        .iter()
        .enumerate()
    {
        let mut opened = block.clone();
        let (text, delta_type, field) = match block["type"].as_str() {
            Some("text") => {
                opened["text"] = json!("");
                (
                    block["text"].as_str().expect("text").to_owned(),
                    "text_delta",
                    "text",
                )
            }
            Some("tool_use") => {
                opened["input"] = json!({});
                (
                    block["input"].to_string(),
                    "input_json_delta",
                    "partial_json",
                )
            }
            _ => (String::new(), "", ""),
        };
        push(json!({ "type": "content_block_start", "index": index, "content_block": opened }));
        for piece in text.chars().collect::<Vec<_>>().chunks(8) {
            let piece: String = piece.iter().collect();
            push(json!({
                "type": "content_block_delta", "index": index,
                "delta": { "type": delta_type, field: piece }
            }));
        }
        push(json!({ "type": "content_block_stop", "index": index }));
    }
    push(json!({
        "type": "message_delta",
        "delta": {
            "stop_reason": message["stop_reason"], "stop_sequence": null,
            "stop_details": message["stop_details"]
        },
        "usage": message["usage"]
    }));
    push(json!({ "type": "message_stop" }));
    events
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coach::api::{CoachEffort, CoachModel, Finish, MessagesRequest};

    fn body() -> Value {
        MessagesRequest {
            model: CoachModel::Opus,
            max_tokens: 1000,
            effort: CoachEffort::Low,
            system: vec![],
            tools: vec![],
            messages: vec![json!({ "role": "user", "content": "Hi" })],
            format: None,
        }
        .body()
    }

    /// Each scripted reply means the same whether it is streamed or not.
    #[tokio::test]
    async fn every_reply_kind_works_streamed_and_not() {
        let replies = [
            Reply::text("Hello, é world"),
            Reply::json(json!({ "summary": "x" })),
            Reply::tool_use("get_quote", json!({ "symbol": "AAPL" })),
            Reply::refusal("cyber"),
            Reply::max_tokens("partial…"),
            Reply::fallback("claude-opus-4-8", "Hi"),
            Reply::usage(1, 2, 3, 4),
            Reply::status(529),
            Reply::status(401),
            Reply::timeout(),
        ];
        let count = replies.len();
        let plain = FakeAnthropic::new().script(replies.clone());
        let streamed = FakeAnthropic::new().script(replies);
        let mut outcomes = Vec::new();
        for _ in 0..count {
            let a = plain.messages(body(), Duration::from_secs(1)).await;
            let (tx, _rx) = mpsc::channel(64);
            let b = streamed.messages_stream(body(), tx).await;
            let outcome = |r: Result<MessagesResponse, CoachError>| {
                r.and_then(|r| Ok((r.finish("ask")?, r.usage.clone(), r.answered_by_label())))
            };
            let (a, b) = (outcome(a), outcome(b));
            assert_eq!(a, b);
            outcomes.push(a);
        }
        assert!(
            matches!(&outcomes[0], Ok((Finish::Answer { text }, _, None)) if text == "Hello, é world")
        );
        assert!(
            matches!(&outcomes[2], Ok((Finish::ToolUse { tools, .. }, _, _)) if tools[0].name == "get_quote")
        );
        assert!(matches!(&outcomes[3], Err(CoachError::Refused { .. })));
        assert_eq!(outcomes[4], Err(CoachError::CutOff));
        let (_, usage, label) = outcomes[5].clone().expect("fallback");
        assert_eq!(label.as_deref(), Some("Answered by claude-opus-4-8"));
        assert_eq!(
            usage.iterations[0].model.as_deref(),
            Some("claude-opus-5-5")
        );
        let tokens = outcomes[6].clone().expect("usage").1.tokens;
        assert_eq!(
            (
                tokens.input_tokens,
                tokens.output_tokens,
                tokens.cache_creation_input_tokens,
                tokens.cache_read_input_tokens
            ),
            (1, 2, 3, 4)
        );
        assert_eq!(outcomes[8], Err(CoachError::KeyRejected));
        assert_eq!(outcomes[9], Err(CoachError::Timeout));
        assert_eq!(plain.calls().len(), count);
        assert_eq!(plain.calls()[0], body());
    }

    #[tokio::test]
    async fn refuses_the_bodies_the_real_client_refuses() {
        let fake = FakeAnthropic::new();
        let mut bad = body();
        bad["top_p"] = json!(1);
        let r = fake.messages(bad, Duration::from_secs(1)).await;
        assert!(matches!(r, Err(CoachError::InvalidBody(_))));
        assert!(fake.calls().is_empty());
    }

    #[tokio::test]
    async fn counts_tokens_and_checks_keys() {
        let fake = FakeAnthropic::new();
        assert!(fake.count_tokens(body()).await.expect("count") > 0);
        assert_eq!(fake.validate_key(&"good".to_owned().into()).await, Ok(()));
        assert_eq!(
            fake.validate_key(&BAD_KEY.to_owned().into()).await,
            Err(CoachError::KeyRejected)
        );
    }
}
