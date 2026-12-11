//! Server-sent events from `POST /v1/messages` with `"stream": true`: a byte-level parser
//! and the assembler that rebuilds the final message. Event, block and delta types this
//! code doesn't know are skipped, as the API's versioning policy asks.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::api::{CoachError, MessagesResponse, StreamEvent, short_code};

/// More than any real event; stops a broken stream from filling memory.
const MAX_EVENT_BYTES: usize = 4 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SseEvent {
    /// The `event:` name (empty when the event had none).
    pub name: String,
    pub data: String,
}

/// Splits bytes into events. Chunks may end anywhere, even inside a UTF-8 character.
#[derive(Debug, Default)]
pub struct SseParser {
    line: Vec<u8>,
    name: String,
    data: String,
    /// The last line ended with `\r`: a following `\n` belongs to it.
    after_cr: bool,
}

impl SseParser {
    pub fn push(&mut self, bytes: &[u8]) -> Result<Vec<SseEvent>, CoachError> {
        let mut events = Vec::new();
        for &b in bytes {
            let after_cr = std::mem::take(&mut self.after_cr);
            match b {
                b'\n' if after_cr => {}
                b'\n' | b'\r' => {
                    self.after_cr = b == b'\r';
                    let line = std::mem::take(&mut self.line);
                    events.extend(self.end_line(&String::from_utf8_lossy(&line)));
                }
                _ => self.line.push(b),
            }
            if self.line.len() + self.data.len() > MAX_EVENT_BYTES {
                return Err(CoachError::BadResponse("stream event too large"));
            }
        }
        Ok(events)
    }

    fn end_line(&mut self, line: &str) -> Option<SseEvent> {
        if line.is_empty() {
            let name = std::mem::take(&mut self.name);
            let mut data = std::mem::take(&mut self.data);
            // `data` ends with the newline added below; without one there was no data.
            return data.pop().map(|_| SseEvent { name, data });
        }
        let (field, value) = line.split_once(':').unwrap_or((line, ""));
        let value = value.strip_prefix(' ').unwrap_or(value);
        match field {
            "event" => self.name = value.to_owned(),
            "data" => {
                self.data.push_str(value);
                self.data.push('\n');
            }
            // Comments (an empty field name), `id`, `retry`, anything else.
            _ => {}
        }
        None
    }
}

struct Block {
    value: Value,
    /// Accumulated `input_json_delta` pieces.
    input_json: String,
}

/// Rebuilds the message from its events.
#[derive(Default)]
pub struct Assembler {
    message: Option<Map<String, Value>>,
    blocks: BTreeMap<u64, Block>,
    stopped: bool,
}

const KNOWN_EVENTS: [&str; 7] = [
    "message_start",
    "content_block_start",
    "content_block_delta",
    "content_block_stop",
    "message_delta",
    "message_stop",
    "error",
];

impl Assembler {
    /// True after `message_stop`.
    pub fn is_complete(&self) -> bool {
        self.stopped
    }

    /// Applies one event; returns the progress to show, if any.
    pub fn apply(&mut self, event: &SseEvent) -> Result<Option<StreamEvent>, CoachError> {
        let data: Value = match serde_json::from_str(&event.data) {
            Ok(data) => data,
            Err(_) if !event.name.is_empty() && !KNOWN_EVENTS.contains(&event.name.as_str()) => {
                return Ok(None);
            }
            Err(_) => return Err(CoachError::BadResponse("stream event isn't JSON")),
        };
        match data["type"].as_str().unwrap_or(&event.name) {
            "message_start" => {
                let message = data["message"]
                    .as_object()
                    .ok_or(CoachError::BadResponse("message_start without a message"))?;
                self.message = Some(message.clone());
                Ok(None)
            }
            "content_block_start" => self.block_start(&data),
            "content_block_delta" => self.block_delta(&data),
            "content_block_stop" => {
                self.block_stop(&data)?;
                Ok(None)
            }
            "message_delta" => {
                self.message_delta(&data)?;
                Ok(None)
            }
            "message_stop" => {
                self.message()?;
                self.stopped = true;
                Ok(None)
            }
            "error" => Err(CoachError::Stream {
                error_type: short_code(&data["error"]["type"]),
            }),
            // `ping` and event types added later.
            _ => Ok(None),
        }
    }

    fn message(&mut self) -> Result<&mut Map<String, Value>, CoachError> {
        self.message.as_mut().ok_or(CoachError::BadResponse(
            "stream didn't begin with a message",
        ))
    }

    fn block(&mut self, data: &Value) -> Result<&mut Block, CoachError> {
        data["index"]
            .as_u64()
            .and_then(|i| self.blocks.get_mut(&i))
            .ok_or(CoachError::BadResponse("event for an unknown block"))
    }

    fn block_start(&mut self, data: &Value) -> Result<Option<StreamEvent>, CoachError> {
        let message = self.message()?;
        let value = data["content_block"].clone();
        let (Some(index), true) = (data["index"].as_u64(), value.is_object()) else {
            return Err(CoachError::BadResponse("malformed content_block_start"));
        };
        // A model that declines mid-answer hands over on the same stream; `message_start`
        // named the first model, so the block is what says who is answering now.
        if value["type"] == "fallback" && value["to"]["model"].is_string() {
            message.insert("model".into(), value["to"]["model"].clone());
        }
        let progress = match value["type"].as_str() {
            Some("text") => text_delta(&value["text"]),
            Some("tool_use") => value["name"]
                .as_str()
                .map(|name| StreamEvent::ToolStart { name: name.into() }),
            _ => None,
        };
        self.blocks.insert(
            index,
            Block {
                value,
                input_json: String::new(),
            },
        );
        Ok(progress)
    }

    fn block_delta(&mut self, data: &Value) -> Result<Option<StreamEvent>, CoachError> {
        let block = self.block(data)?;
        let delta = &data["delta"];
        match delta["type"].as_str() {
            Some("text_delta") => {
                append(&mut block.value, "text", &delta["text"]);
                return Ok(text_delta(&delta["text"]));
            }
            Some("thinking_delta") => append(&mut block.value, "thinking", &delta["thinking"]),
            Some("signature_delta") => block.value["signature"] = delta["signature"].clone(),
            Some("input_json_delta") => block
                .input_json
                .push_str(delta["partial_json"].as_str().unwrap_or_default()),
            _ => {}
        }
        Ok(None)
    }

    fn block_stop(&mut self, data: &Value) -> Result<(), CoachError> {
        let block = self.block(data)?;
        if !block.input_json.is_empty() {
            // Cut-off JSON becomes `null`: `stop_reason` decides first what this message
            // means, and `finish` refuses a tool call whose input isn't an object.
            block.value["input"] = serde_json::from_str(&block.input_json).unwrap_or(Value::Null);
        }
        Ok(())
    }

    fn message_delta(&mut self, data: &Value) -> Result<(), CoachError> {
        let message = self.message()?;
        if let Some(delta) = data["delta"].as_object() {
            message.extend(delta.clone());
        }
        if let Some(new) = data["usage"].as_object() {
            // Cumulative counts: they replace the ones from `message_start`.
            let usage = message.entry("usage").or_insert(Value::Null);
            if !usage.is_object() {
                *usage = json!({});
            }
            for (key, value) in new.iter().filter(|(_, v)| !v.is_null()) {
                usage[key] = value.clone();
            }
        }
        Ok(())
    }

    /// The final message. A stream that ended before `message_stop` is `Interrupted`.
    pub fn into_response(self) -> Result<MessagesResponse, CoachError> {
        if !self.stopped {
            return Err(CoachError::Interrupted);
        }
        let mut message = self.message.ok_or(CoachError::Interrupted)?;
        let content = self.blocks.into_values().map(|b| b.value).collect();
        message.insert("content".into(), Value::Array(content));
        serde_json::from_value(Value::Object(message))
            .map_err(|_| CoachError::BadResponse("unexpected message shape"))
    }
}

fn append(block: &mut Value, field: &str, piece: &Value) {
    let piece = piece.as_str().unwrap_or_default();
    if let Value::String(text) = &mut block[field] {
        text.push_str(piece);
    } else {
        block[field] = Value::String(piece.to_owned());
    }
}

fn text_delta(text: &Value) -> Option<StreamEvent> {
    text.as_str()
        .filter(|t| !t.is_empty())
        .map(|t| StreamEvent::TextDelta(t.to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::coach::api::Finish;

    fn parse(bytes: &[u8], step: usize) -> Vec<SseEvent> {
        let mut parser = SseParser::default();
        bytes
            .chunks(step)
            .flat_map(|c| parser.push(c).expect("parse"))
            .collect()
    }

    /// Runs a raw stream through both halves.
    fn run(raw: &str) -> (Vec<StreamEvent>, Result<MessagesResponse, CoachError>) {
        let mut assembler = Assembler::default();
        let mut progress = Vec::new();
        for event in parse(raw.as_bytes(), 7) {
            match assembler.apply(&event) {
                Ok(p) => progress.extend(p),
                Err(e) => return (progress, Err(e)),
            }
        }
        (progress, assembler.into_response())
    }

    #[test]
    fn parser_gives_the_same_events_for_any_chunking_and_line_ending() {
        let raw = ": comment\nevent: a\ndata: {\"t\":\"é €\"}\n\ndata: one\ndata:two\nid: 4\n\nevent: empty\n\ndata: cut off";
        let expected = vec![
            SseEvent {
                name: "a".into(),
                data: "{\"t\":\"é €\"}".into(),
            },
            SseEvent {
                name: String::new(),
                data: "one\ntwo".into(),
            },
        ];
        for ending in ["\n", "\r\n", "\r"] {
            let raw = raw.replace('\n', ending);
            for step in 1..=raw.len() {
                assert_eq!(parse(raw.as_bytes(), step), expected, "{ending:?} {step}");
            }
        }
    }

    #[test]
    fn parser_refuses_an_endless_event() {
        let mut parser = SseParser::default();
        let err = parser.push(&vec![b'x'; MAX_EVENT_BYTES + 1]);
        assert!(matches!(err, Err(CoachError::BadResponse(_))));
    }

    /// The documented example stream, plus a thinking block, a ping, and an event, block
    /// and delta type that don't exist yet.
    const STREAM: &str = r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_1","type":"message","role":"assistant","model":"claude-opus-5-5","stop_sequence":null,"usage":{"input_tokens":472,"output_tokens":2,"cache_read_input_tokens":9},"content":[],"stop_reason":null}}

event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"","signature":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"EqQB"}}

event: content_block_stop
data: {"type":"content_block_stop","index":0}

event: ping
data: {"type": "ping"}

event: brand_new_event
data: not even json

event: content_block_start
data: {"type":"content_block_start","index":1,"content_block":{"type":"brand_new_block","x":1}}

event: content_block_delta
data: {"type":"content_block_delta","index":1,"delta":{"type":"brand_new_delta","y":2}}

event: content_block_stop
data: {"type":"content_block_stop","index":1}

event: content_block_start
data: {"type":"content_block_start","index":2,"content_block":{"type":"text","text":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":"Okay"}}

event: content_block_delta
data: {"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":", wait."}}

event: content_block_stop
data: {"type":"content_block_stop","index":2}

event: content_block_start
data: {"type":"content_block_start","index":3,"content_block":{"type":"tool_use","id":"toolu_1","name":"get_quote","input":{}}}

event: content_block_delta
data: {"type":"content_block_delta","index":3,"delta":{"type":"input_json_delta","partial_json":""}}

event: content_block_delta
data: {"type":"content_block_delta","index":3,"delta":{"type":"input_json_delta","partial_json":"{\"symbol\": \"AA"}}

event: content_block_delta
data: {"type":"content_block_delta","index":3,"delta":{"type":"input_json_delta","partial_json":"PL\"}"}}

event: content_block_stop
data: {"type":"content_block_stop","index":3}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"tool_use","stop_sequence":null},"usage":{"output_tokens":89}}

event: message_stop
data: {"type":"message_stop"}

"#;

    #[test]
    fn assembles_text_thinking_and_tools_and_skips_unknown_types() {
        let (progress, result) = run(STREAM);
        assert_eq!(
            progress,
            [
                StreamEvent::TextDelta("Okay".into()),
                StreamEvent::TextDelta(", wait.".into()),
                StreamEvent::ToolStart {
                    name: "get_quote".into()
                },
            ]
        );
        let response = result.expect("complete");
        let usage = response.usage.tokens;
        assert_eq!((usage.input_tokens, usage.output_tokens), (472, 89));
        assert_eq!(usage.cache_read_input_tokens, 9);
        let Ok(Finish::ToolUse {
            tools,
            assistant_content,
        }) = response.finish("ask")
        else {
            panic!("tool use");
        };
        assert_eq!(tools[0].input["symbol"], "AAPL");
        assert_eq!(assistant_content[0]["signature"], "EqQB");
        assert_eq!(assistant_content[2]["text"], "Okay, wait.");
    }

    #[test]
    fn a_stream_without_message_stop_is_interrupted() {
        let cut = STREAM.rsplit_once("event: message_stop").expect("stop").0;
        assert_eq!(run(cut).1.expect_err("cut"), CoachError::Interrupted);
        assert_eq!(run("").1.expect_err("empty"), CoachError::Interrupted);
    }

    #[test]
    fn an_error_event_ends_the_stream() {
        let start = STREAM.split_once("event: ping").expect("ping").0;
        let raw = format!(
            "{start}event: error\ndata: {{\"type\": \"error\", \"error\": {{\"type\": \"overloaded_error\", \"message\": \"Overloaded\"}}}}\n\n"
        );
        assert_eq!(
            run(&raw).1.expect_err("error"),
            CoachError::Stream {
                error_type: Some("overloaded_error".into())
            }
        );
    }

    #[test]
    fn malformed_known_events_are_errors_not_panics() {
        let start = STREAM.split_once("event: ping").expect("ping").0;
        for bad in [
            "event: content_block_delta\ndata: {oops\n\n",
            "data: {oops\n\n",
            "data: {\"type\":\"content_block_delta\",\"index\":99,\"delta\":{}}\n\n",
            "data: {\"type\":\"content_block_start\",\"index\":5}\n\n",
        ] {
            let err = run(&format!("{start}{bad}")).1.expect_err(bad);
            assert!(matches!(err, CoachError::BadResponse(_)), "{bad}: {err:?}");
        }
        let early = "data: {\"type\":\"message_stop\"}\n\n";
        assert!(matches!(run(early).1, Err(CoachError::BadResponse(_))));
    }

    #[test]
    fn a_mid_stream_fallback_changes_the_serving_model() {
        let raw = r#"data: {"type":"message_start","message":{"id":"m","model":"claude-opus-5-5","content":[],"usage":{"input_tokens":5,"output_tokens":1}}}

data: {"type":"content_block_start","index":0,"content_block":{"type":"text","text":"One "}}

data: {"type":"content_block_stop","index":0}

data: {"type":"content_block_start","index":1,"content_block":{"type":"fallback","from":{"model":"claude-opus-5-5"},"to":{"model":"claude-opus-4-8"},"trigger":{"type":"refusal","category":"cyber"}}}

data: {"type":"content_block_stop","index":1}

data: {"type":"content_block_start","index":2,"content_block":{"type":"text","text":"two"}}

data: {"type":"content_block_stop","index":2}

data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":4,"iterations":[{"type":"message","model":"claude-opus-5-5","input_tokens":5,"output_tokens":2},{"type":"fallback_message","model":"claude-opus-4-8","input_tokens":7,"output_tokens":4}]}}

data: {"type":"message_stop"}

"#;
        let response = run(raw).1.expect("complete");
        assert_eq!(
            response.answered_by_label().as_deref(),
            Some("Answered by claude-opus-4-8")
        );
        assert_eq!(response.usage.iterations.len(), 2);
        assert_eq!(response.usage.iterations[1].tokens.input_tokens, 7);
        assert_eq!(
            response.finish("ask"),
            Ok(Finish::Answer {
                text: "One two".into()
            })
        );
    }

    /// `max_tokens` can cut a tool call's JSON in half; the stop reason still decides.
    #[test]
    fn cut_off_tool_json_is_reported_as_cut_off() {
        let raw = STREAM.replace(r#""PL\"}""#, r#""PL""#).replace(
            r#""stop_reason":"tool_use""#,
            r#""stop_reason":"max_tokens""#,
        );
        assert_ne!(raw, STREAM);
        assert_eq!(
            run(&raw).1.expect("complete").finish("ask"),
            Err(CoachError::CutOff)
        );
    }
}
