//! `AnthropicClient`: the real [`AnthropicApi`] (SAFETY.md C-1, C-2 and §9.4's retry rule).
//!
//! The retries here are only for coach requests, which change nothing. Order requests go
//! through a different client and are never retried (CLAUDE.md rule 5).

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::header::{ACCEPT, HeaderValue, RETRY_AFTER};
use reqwest::{RequestBuilder, Response};
use secrecy::{ExposeSecret, SecretString};
use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::api::{
    AnthropicApi, CoachError, FALLBACK_BETA, MessagesResponse, StreamEvent, check_body,
};
use super::sse::{Assembler, SseParser};

/// Supplies the Anthropic key, or `None` when none is set. Read for every attempt, so a
/// removed key stops working at once.
pub type CoachKeySupplier = Arc<dyn Fn() -> Option<SecretString> + Send + Sync>;

const ANTHROPIC_VERSION: &str = "2026-10-21";

/// A whole non-streamed call; for a stream, the wait for the response to start.
pub const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
/// The longest silence inside a stream (any byte counts, `ping` included).
pub const STREAM_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
/// A whole streamed call.
pub const STREAM_TOTAL_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

/// SAFETY.md §9.4: at most two more attempts, only before any byte of an answer.
const MAX_RETRIES: u32 = 2;
const RETRY_BASE: Duration = Duration::from_millis(500);
/// A longer `retry-after` isn't waited for; the request fails right away.
const MAX_RETRY_AFTER: Duration = Duration::from_secs(10);

/// The longest reply body. The longest real one is a few hundred kilobytes.
const MAX_BODY_BYTES: usize = 4 * 1024 * 1024;
const MAX_ERROR_BODY_BYTES: usize = 64 * 1024;
/// A whole stream, its events and `ping`s included.
const MAX_STREAM_BYTES: usize = 16 * 1024 * 1024;

/// The fields `count_tokens` takes; it has no `max_tokens` or `fallbacks`.
const COUNT_FIELDS: [&str; 6] = [
    "model",
    "system",
    "tools",
    "tool_choice",
    "messages",
    "output_config",
];

#[derive(Debug, Clone, Copy)]
struct Timings {
    request: Duration,
    stream_idle: Duration,
    stream_total: Duration,
    retry_base: Duration,
}

impl Default for Timings {
    fn default() -> Self {
        Self {
            request: REQUEST_TIMEOUT,
            stream_idle: STREAM_IDLE_TIMEOUT,
            stream_total: STREAM_TOTAL_TIMEOUT,
            retry_base: RETRY_BASE,
        }
    }
}

pub struct AnthropicClient {
    base_url: String,
    http: reqwest::Client,
    key: CoachKeySupplier,
    timings: Timings,
}

impl AnthropicClient {
    /// A client for this build's fixed endpoint ([`crate::config::COACH_BASE_URL`]). There
    /// is no way to pass another URL outside tests.
    pub fn new(key: CoachKeySupplier) -> Result<Self, CoachError> {
        Self::with_base_url(crate::config::COACH_BASE_URL, key)
    }

    fn with_base_url(base_url: &str, key: CoachKeySupplier) -> Result<Self, CoachError> {
        let mut builder = reqwest::Client::builder();
        // The local mock (and tests): a proxy from the environment can't reach this machine,
        // and would see the key. The real host keeps the user's proxy settings.
        let host = url::Url::parse(base_url)
            .ok()
            .and_then(|u| u.host_str().map(str::to_owned));
        if matches!(host.as_deref(), Some("localhost" | "127.0.0.1" | "[::1]")) {
            builder = builder.no_proxy();
        }
        let http = builder
            .user_agent(concat!("InvestPro/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(CONNECT_TIMEOUT)
            // Our own loop below is the only retry.
            .retry(reqwest::retry::never())
            // A redirect would send the key and the user's data to another URL.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| {
                tracing::error!(error = %e, "couldn't create the coach HTTP client");
                CoachError::Network
            })?;
        Ok(Self {
            base_url: base_url.to_owned(),
            http,
            key,
            timings: Timings::default(),
        })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base_url)
    }

    /// The headers every request carries. The key is marked sensitive, so `Debug` output
    /// of a request or header map hides it.
    fn with_headers(
        builder: RequestBuilder,
        key: &SecretString,
    ) -> Result<RequestBuilder, CoachError> {
        let mut key =
            HeaderValue::from_str(key.expose_secret()).map_err(|_| CoachError::KeyRejected)?;
        key.set_sensitive(true);
        Ok(builder
            .header("x-api-key", key)
            .header("anthropic-version", ANTHROPIC_VERSION))
    }

    fn post(&self, path: &str, body: &Value) -> Result<RequestBuilder, CoachError> {
        let key = (self.key)().ok_or(CoachError::NoKey)?;
        let mut builder = Self::with_headers(self.http.post(self.url(path)), &key)?;
        if body.get("fallbacks").is_some() {
            builder = builder.header("anthropic-beta", FALLBACK_BETA);
        }
        // Sets `content-type: application/json`.
        Ok(builder.json(body))
    }

    /// Sends until a 2xx response starts, retrying as §9.4 allows. `build` runs for every
    /// attempt; `limit` bounds each one. Once this returns `Ok`, nothing is sent again.
    async fn start(
        &self,
        path: &str,
        limit: Duration,
        build: impl Fn() -> Result<RequestBuilder, CoachError>,
    ) -> Result<Response, CoachError> {
        let mut attempt = 0;
        let mut dropped = false;
        loop {
            // The key may be gone by now.
            let request = build().map_err(|e| if dropped { e.after_dropped() } else { e })?;
            let (err, retry_after) = match tokio::time::timeout(limit, send_once(path, request))
                .await
                .unwrap_or(Err((CoachError::Timeout, None)))
            {
                Ok(response) => return Ok(response),
                Err(failure) => failure,
            };
            dropped |= err == CoachError::Dropped;
            let wait = retry_after.unwrap_or_else(|| self.backoff(attempt));
            if attempt >= MAX_RETRIES || !err.is_retryable() || wait > MAX_RETRY_AFTER {
                // An earlier attempt may have been billed: don't end on a free error.
                return Err(if dropped { err.after_dropped() } else { err });
            }
            tracing::debug!(
                path,
                attempt,
                wait_ms = wait.as_millis() as u64,
                "retrying coach request"
            );
            tokio::time::sleep(wait).await;
            attempt += 1;
        }
    }

    fn backoff(&self, attempt: u32) -> Duration {
        self.timings
            .retry_base
            .mul_f64(f64::from(2u32.saturating_pow(attempt)) * rand::random_range(0.8..=1.2))
    }

    /// A non-streamed call: start, then read the whole JSON body.
    async fn call(
        &self,
        path: &str,
        timeout: Duration,
        build: impl Fn() -> Result<RequestBuilder, CoachError>,
    ) -> Result<Value, CoachError> {
        let whole = async {
            let response = self.start(path, timeout, build).await?;
            let bytes = read_body(response, MAX_BODY_BYTES).await?;
            serde_json::from_slice(&bytes).map_err(|_| CoachError::BadResponse("body isn't JSON"))
        };
        tokio::time::timeout(timeout, whole)
            .await
            .unwrap_or(Err(CoachError::Timeout))
    }

    async fn stream(
        &self,
        body: &Value,
        tx: &mpsc::Sender<StreamEvent>,
    ) -> Result<MessagesResponse, CoachError> {
        const PATH: &str = "/v1/messages";
        let mut response = self
            .start(PATH, self.timings.request, || self.post(PATH, body))
            .await?;
        let mut parser = SseParser::default();
        let mut assembler = Assembler::default();
        let mut size = 0;
        while !assembler.is_complete() {
            let chunk = tokio::time::timeout(self.timings.stream_idle, response.chunk())
                .await
                .map_err(|_| CoachError::Timeout)?
                .map_err(|e| {
                    tracing::warn!(error = %e, "coach stream interrupted");
                    CoachError::Interrupted
                })?;
            let Some(chunk) = chunk else { break };
            size += chunk.len();
            if size > MAX_STREAM_BYTES {
                return Err(CoachError::TooLarge);
            }
            for event in parser.push(&chunk)? {
                if let Some(progress) = assembler.apply(&event)? {
                    tx.send(progress).await.map_err(|_| CoachError::Cancelled)?;
                }
            }
        }
        assembler.into_response()
    }
}

/// The whole body, or `TooLarge` as soon as it passes `limit`.
async fn read_body(mut response: Response, limit: usize) -> Result<Vec<u8>, CoachError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| {
        tracing::warn!(error = %e, "coach response interrupted");
        CoachError::Interrupted
    })? {
        if body.len() + chunk.len() > limit {
            return Err(CoachError::TooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

/// One attempt. A failure comes with the response's `retry-after`, if any.
async fn send_once(
    path: &str,
    request: RequestBuilder,
) -> Result<Response, (CoachError, Option<Duration>)> {
    let response = request.send().await.map_err(|e| {
        // The error text holds the URL and the cause, never a header or the body.
        tracing::warn!(path, error = %e, "coach request failed");
        let err = if e.is_connect() {
            CoachError::Network
        } else {
            CoachError::Dropped
        };
        (err, None)
    })?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let retry_after = response
        .headers()
        .get(RETRY_AFTER)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.trim().parse().ok())
        .map(Duration::from_secs);
    // Only its short codes are used; without them the status decides.
    let body = read_body(response, MAX_ERROR_BODY_BYTES)
        .await
        .unwrap_or_default();
    let body: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    let err = CoachError::from_status(status.as_u16(), &body);
    tracing::warn!(
        path,
        status = status.as_u16(),
        request_id = super::api::short_code(&body["request_id"]).as_deref(),
        error = %err,
        "coach request refused by the API"
    );
    Err((err, retry_after))
}

#[async_trait]
impl AnthropicApi for AnthropicClient {
    async fn messages(
        &self,
        body: Value,
        timeout: Duration,
    ) -> Result<MessagesResponse, CoachError> {
        check_body(&body)?;
        const PATH: &str = "/v1/messages";
        let value = self.call(PATH, timeout, || self.post(PATH, &body)).await?;
        serde_json::from_value(value)
            .map_err(|_| CoachError::BadResponse("unexpected message shape"))
    }

    async fn messages_stream(
        &self,
        mut body: Value,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<MessagesResponse, CoachError> {
        check_body(&body)?;
        body["stream"] = json!(true);
        tokio::select! {
            result = tokio::time::timeout(self.timings.stream_total, self.stream(&body, &tx)) => {
                result.unwrap_or(Err(CoachError::Timeout))
            }
            // The receiver is gone: stop at once, even while the model is silent.
            () = tx.closed() => Err(CoachError::Cancelled),
        }
    }

    async fn count_tokens(&self, mut body: Value) -> Result<u64, CoachError> {
        check_body(&body)?;
        if let Some(fields) = body.as_object_mut() {
            fields.retain(|k, _| COUNT_FIELDS.contains(&k.as_str()));
        }
        const PATH: &str = "/v1/messages/count_tokens";
        self.call(PATH, self.timings.request, || self.post(PATH, &body))
            .await?["input_tokens"]
            .as_u64()
            .ok_or(CoachError::BadResponse("no input_tokens"))
    }

    async fn validate_key(&self, key: &SecretString) -> Result<(), CoachError> {
        const PATH: &str = "/v1/models?limit=1";
        self.call(PATH, self.timings.request, || {
            let builder = self
                .http
                .get(self.url(PATH))
                .header(ACCEPT, "application/json");
            Self::with_headers(builder, key)
        })
        .await
        .map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::test_server::{Reply, TestServer};
    use crate::coach::api::{
        CoachEffort, CoachModel, Finish, MSG_ANSWER_TOO_LONG, MSG_KEY_NEEDS_WORKSPACE,
        MSG_KEY_REJECTED, MSG_UNAVAILABLE, MessagesRequest,
    };
    use crate::coach::spend::Settlement;
    use crate::error::{AppError, ErrorKind};
    use crate::logging::test_support::{Buf, subscriber};
    use crate::testing::fake_anthropic;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Instant;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tracing::instrument::WithSubscriber;

    const KEY: &str = "sk-ant-api03-TESTONLY_abc-123";

    fn client_at(url: &str) -> AnthropicClient {
        let mut client =
            AnthropicClient::with_base_url(url, Arc::new(|| Some(KEY.to_owned().into())))
                .expect("client");
        client.timings = Timings {
            request: Duration::from_secs(5),
            stream_idle: Duration::from_millis(300),
            stream_total: Duration::from_secs(5),
            retry_base: Duration::from_millis(1),
        };
        client
    }

    fn client(server: &TestServer) -> AnthropicClient {
        client_at(&server.base_url())
    }

    fn body(model: CoachModel) -> Value {
        MessagesRequest {
            model,
            max_tokens: 2000,
            effort: CoachEffort::Medium,
            system: vec![],
            tools: vec![],
            messages: vec![json!({ "role": "user", "content": "PROMPT TEXT" })],
            format: None,
        }
        .body()
    }

    fn message(text: &str) -> Value {
        json!({
            "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-opus-5-5",
            "content": [{ "type": "text", "text": text }],
            "stop_reason": "end_turn", "stop_sequence": null,
            "usage": { "input_tokens": 12, "output_tokens": 3 }
        })
    }

    fn api_error(status: u16, kind: &str) -> Reply {
        Reply::json(
            status,
            json!({ "type": "error", "error": { "type": kind, "message": "ECHOED PROMPT" }, "request_id": "req_1" }),
        )
    }

    fn answer(r: Result<MessagesResponse, CoachError>) -> String {
        match r.expect("response").finish("ask") {
            Ok(Finish::Answer { text }) => text,
            other => panic!("not an answer: {other:?}"),
        }
    }

    enum Step {
        Write(String),
        Wait(u64),
    }

    /// Answers every connection with a 200 event stream made of `steps`, then closes it.
    async fn stream_server(steps: Vec<Step>) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                counter.fetch_add(1, Ordering::SeqCst);
                // The test requests fit in one read.
                let _ = socket.read(&mut [0u8; 8192]).await;
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\nconnection: close\r\n\r\n";
                let _ = socket.write_all(head.as_bytes()).await;
                for step in &steps {
                    match step {
                        Step::Write(text) => {
                            let _ = socket.write_all(text.as_bytes()).await;
                        }
                        Step::Wait(ms) => tokio::time::sleep(Duration::from_millis(*ms)).await,
                    }
                }
            }
        });
        (url, hits)
    }

    fn sse(message: &Value) -> String {
        fake_anthropic::sse_events(message)
            .iter()
            .map(|e| format!("event: {}\ndata: {}\n\n", e.name, e.data))
            .collect()
    }

    #[test]
    fn c2_base_url_fixed_per_build_profile() {
        let client = AnthropicClient::new(Arc::new(|| None)).expect("client");
        assert_eq!(client.base_url, crate::config::COACH_BASE_URL);
        #[cfg(not(feature = "prod"))]
        assert_eq!(
            client.url("/v1/messages"),
            "http://localhost:4011/coach/v1/messages"
        );
        #[cfg(feature = "prod")]
        assert!(client.base_url.starts_with("https://"));
    }

    #[tokio::test]
    async fn c2_request_headers_version_and_fallback_beta() {
        let server = TestServer::start(vec![
            Reply::json(200, message("a")),
            Reply::json(200, message("b")),
        ])
        .await;
        let client = client(&server);
        for model in [CoachModel::Opus, CoachModel::Haiku] {
            client
                .messages(body(model), REQUEST_TIMEOUT)
                .await
                .expect("ok");
        }
        let requests = server.requests();
        for r in &requests {
            assert_eq!(
                (r.method.as_str(), r.target.as_str()),
                ("POST", "/v1/messages")
            );
            assert_eq!(r.header("x-api-key").as_deref(), Some(KEY));
            assert_eq!(r.header("anthropic-version").as_deref(), Some("2026-10-21"));
            assert_eq!(
                r.header("content-type").as_deref(),
                Some("application/json")
            );
            assert_eq!(r.header("authorization"), None);
        }
        let sent: Vec<Value> = requests
            .iter()
            .map(|r| serde_json::from_str(&r.body).expect("json"))
            .collect();
        assert_eq!(
            requests[0].header("anthropic-beta").as_deref(),
            Some("server-side-fallback-2026-07-01")
        );
        assert_eq!(sent[0]["fallbacks"], "default");
        assert_eq!(requests[1].header("anthropic-beta"), None);
        assert_eq!(sent[1].get("fallbacks"), None);
    }

    #[tokio::test]
    async fn a_body_that_breaks_c2_is_never_sent() {
        let server = TestServer::start(vec![]).await;
        let client = client(&server);
        let mut bad = body(CoachModel::Opus);
        bad["temperature"] = json!(0);
        let (tx, _rx) = mpsc::channel(8);
        let invalid = |e: CoachError| assert!(matches!(e, CoachError::InvalidBody(_)), "{e:?}");
        invalid(
            client
                .messages(bad.clone(), REQUEST_TIMEOUT)
                .await
                .expect_err("refused"),
        );
        invalid(
            client
                .messages_stream(bad.clone(), tx)
                .await
                .expect_err("refused"),
        );
        invalid(client.count_tokens(bad).await.expect_err("refused"));
        assert!(server.requests().is_empty());
    }

    #[tokio::test]
    async fn no_key_sends_nothing() {
        let server = TestServer::start(vec![]).await;
        let mut client = client(&server);
        client.key = Arc::new(|| None);
        let r = client
            .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
            .await;
        assert_eq!(r.expect_err("no key"), CoachError::NoKey);
        assert!(server.requests().is_empty());
    }

    /// Every path that logs: success, API error, dropped connection, bad key, and a log
    /// line that contains the key by mistake.
    #[tokio::test]
    async fn c1_anthropic_key_not_in_logs() {
        let buf = Buf::default();
        async {
            let server = TestServer::start(vec![
                Reply::json(200, message("ANSWER TEXT")),
                api_error(400, "invalid_request_error"),
                api_error(401, "authentication_error"),
            ])
            .await;
            let client = client(&server);
            for _ in 0..2 {
                let _ = client
                    .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
                    .await;
            }
            let _ = client.validate_key(&KEY.to_owned().into()).await;
            let _ = client_at("http://127.0.0.1:1")
                .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
                .await;
            let request = client
                .post("/v1/messages", &body(CoachModel::Opus))
                .expect("request")
                .build()
                .expect("request");
            tracing::warn!(headers = ?request.headers(), "request dump");
            tracing::warn!(raw = %format!("x-api-key: {KEY}"), "a mistake: {KEY}");
            tracing::info_span!("call", "x-api-key" = KEY).in_scope(|| tracing::info!("in a span"));
        }
        .with_subscriber(subscriber(&buf))
        .await;
        let log = buf.text();
        for expected in [
            "invalid_request_error",
            "req_1",
            "coach request failed",
            "in a span",
        ] {
            assert!(log.contains(expected), "no {expected} in {log}");
        }
        for secret in [
            KEY,
            "sk-ant-",
            "TESTONLY",
            "PROMPT TEXT",
            "ECHOED PROMPT",
            "ANSWER TEXT",
        ] {
            assert!(!log.contains(secret), "{secret} in {log}");
        }
    }

    /// The client half of `c1_set_key_validates_with_models_list_and_never_echoes` (the
    /// command is N4-02).
    #[tokio::test]
    async fn c1_validate_key_uses_the_models_list_and_never_echoes() {
        let server = TestServer::start(vec![
            Reply::json(200, json!({ "data": [{ "id": "claude-opus-5-5" }] })),
            api_error(401, "authentication_error"),
        ])
        .await;
        let mut client = client(&server);
        // The key under test is the one passed in, not the stored one.
        client.key = Arc::new(|| None);
        let candidate = SecretString::from("sk-ant-candidate".to_owned());
        assert_eq!(client.validate_key(&candidate).await, Ok(()));
        let err = client.validate_key(&candidate).await.expect_err("401");
        assert_eq!(err, CoachError::KeyRejected);
        assert!(!format!("{err:?} {err}").contains("candidate"));
        let requests = server.requests();
        assert_eq!(requests.len(), 2, "a 401 isn't retried");
        assert_eq!(
            (requests[0].method.as_str(), requests[0].target.as_str()),
            ("GET", "/v1/models?limit=1")
        );
        assert_eq!(
            requests[0].header("x-api-key").as_deref(),
            Some("sk-ant-candidate")
        );
        // A key that can't be a header is rejected without sending anything.
        let broken = SecretString::from("two\nlines".to_owned());
        assert_eq!(
            client.validate_key(&broken).await,
            Err(CoachError::KeyRejected)
        );
        assert_eq!(server.requests().len(), 2);
    }

    /// An organization-wide key is told apart from a passing problem, on the key check and on
    /// a question; nothing is retried, and any other 400 keeps the general message.
    #[tokio::test]
    async fn c1_a_key_without_a_workspace_is_explained() {
        let refused = |message: &str| {
            Reply::json(
                400,
                json!({ "type": "error", "error": {
                    "type": "invalid_request_error", "message": message
                } }),
            )
        };
        let no_workspace = "This API key is not scoped to a workspace, so this request must \
            include the anthropic-workspace-id header with the ID of the workspace to use.";
        let server = TestServer::start(vec![
            refused(no_workspace),
            refused(no_workspace),
            refused("messages: This API key is not scoped to a workspace"),
        ])
        .await;
        let client = client(&server);
        let err = client
            .validate_key(&KEY.to_owned().into())
            .await
            .expect_err("400");
        assert_eq!(err, CoachError::KeyNeedsWorkspace);
        let shown = AppError::from(err);
        assert_eq!(shown.kind, ErrorKind::Validation);
        assert_eq!(shown.message, MSG_KEY_NEEDS_WORKSPACE);
        let ask = || client.messages(body(CoachModel::Opus), REQUEST_TIMEOUT);
        let asked = ask().await;
        assert_eq!(Settlement::of(&asked), Settlement::Release, "not billed");
        assert_eq!(asked.expect_err("400"), CoachError::KeyNeedsWorkspace);
        let other = AppError::from(ask().await.expect_err("400"));
        assert_eq!(other.message, MSG_UNAVAILABLE);
        assert_eq!(server.requests().len(), 3, "a 400 isn't retried");
    }

    #[tokio::test]
    async fn retries_429_500_and_529_at_most_twice() {
        for status in [429, 500, 529] {
            let server = TestServer::start(vec![
                api_error(status, "x"),
                api_error(status, "x"),
                Reply::json(200, message("ok")),
            ])
            .await;
            let r = client(&server)
                .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
                .await;
            assert_eq!(answer(r), "ok");

            let server = TestServer::start(vec![api_error(status, "x"); 5]).await;
            let r = client(&server)
                .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
                .await;
            assert!(
                matches!(r, Err(CoachError::Status { status: s, .. }) if s == status),
                "{r:?}"
            );
            assert_eq!(server.requests().len(), 3, "{status}");
        }
    }

    #[tokio::test]
    async fn other_statuses_are_not_retried() {
        for status in [400, 401, 402, 403, 404, 413, 503, 504] {
            let server = TestServer::start(vec![api_error(status, "x"); 3]).await;
            let r = client(&server)
                .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
                .await;
            assert!(r.is_err());
            assert_eq!(server.requests().len(), 1, "{status}");
        }
    }

    #[tokio::test]
    async fn the_accounts_own_spend_cap_is_not_retried() {
        let capped = json!({ "type": "error", "error": {
            "type": "rate_limit_error", "message": "x",
            "details": { "error_code": "enforced_spend_limit_reached" }
        } });
        let server = TestServer::start(vec![Reply::json(429, capped); 3]).await;
        let r = client(&server)
            .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
            .await;
        assert!(
            matches!(r, Err(CoachError::Status { error_code: Some(c), .. }) if c == "enforced_spend_limit_reached")
        );
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test]
    async fn retry_after_is_honoured_up_to_ten_seconds() {
        let limited = |secs| api_error(429, "rate_limit_error").with_header("retry-after", secs);
        let server = TestServer::start(vec![limited("1"), Reply::json(200, message("ok"))]).await;
        let started = Instant::now();
        let r = client(&server)
            .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
            .await;
        assert_eq!(answer(r), "ok");
        assert!(started.elapsed() >= Duration::from_secs(1));

        let server = TestServer::start(vec![limited("11"); 3]).await;
        let started = Instant::now();
        let r = client(&server)
            .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
            .await;
        assert!(matches!(r, Err(CoachError::Status { status: 429, .. })));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert_eq!(server.requests().len(), 1);
    }

    /// Accepts connections and closes them without answering.
    #[tokio::test]
    async fn a_connection_error_before_any_byte_is_retried_twice() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                counter.fetch_add(1, Ordering::SeqCst);
                let _ = socket.read(&mut [0u8; 8192]).await;
            }
        });
        let r = client_at(&url)
            .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
            .await;
        assert_eq!(r.expect_err("dropped"), CoachError::Dropped);
        assert_eq!(hits.load(Ordering::SeqCst), 3);
    }

    /// Nothing listens there: the request never went out, so it can't have been billed.
    #[tokio::test]
    async fn a_refused_connection_is_network_not_dropped() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        drop(listener);
        let r = client_at(&url)
            .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
            .await;
        assert_eq!(r.expect_err("refused"), CoachError::Network);
    }

    #[tokio::test]
    async fn a_request_that_times_out_is_not_retried() {
        let (url, hits) = stream_server(vec![Step::Wait(2000)]).await;
        let r = client_at(&url)
            .messages(body(CoachModel::Opus), Duration::from_millis(200))
            .await;
        assert_eq!(r.expect_err("slow"), CoachError::Timeout);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn streams_progress_and_returns_the_message() {
        let (url, _) = stream_server(vec![Step::Write(sse(&message("Hello there, friend")))]).await;
        let (tx, mut rx) = mpsc::channel(64);
        let r = client_at(&url)
            .messages_stream(body(CoachModel::Opus), tx)
            .await;
        let mut shown = String::new();
        let mut pieces = 0;
        while let Some(event) = rx.recv().await {
            if let StreamEvent::TextDelta(t) = event {
                shown.push_str(&t);
                pieces += 1;
            }
        }
        assert!(pieces > 1);
        assert_eq!(shown, "Hello there, friend");
        assert_eq!(answer(r), "Hello there, friend");
    }

    #[tokio::test]
    async fn a_stream_request_says_so_and_retries_before_the_first_byte() {
        let server = TestServer::start(vec![
            api_error(529, "overloaded_error"),
            Reply::text(200, &sse(&message("ok"))),
        ])
        .await;
        let (tx, _rx) = mpsc::channel(64);
        let r = client(&server)
            .messages_stream(body(CoachModel::Opus), tx)
            .await;
        assert_eq!(answer(r), "ok");
        let sent: Value = serde_json::from_str(&server.requests()[1].body).expect("json");
        assert_eq!(sent["stream"], true);
    }

    #[tokio::test]
    async fn a_stream_is_never_retried_after_a_byte() {
        let full = sse(&message("Hello there"));
        let cut = full
            .split_once("event: message_delta")
            .expect("delta")
            .0
            .to_owned();
        let overloaded = "event: error\ndata: {\"type\":\"error\",\"error\":{\"type\":\"overloaded_error\"}}\n\n";
        let cases = [
            (vec![Step::Write(cut.clone())], CoachError::Interrupted),
            (
                vec![Step::Write(cut.clone()), Step::Write(overloaded.into())],
                CoachError::Stream {
                    error_type: Some("overloaded_error".into()),
                },
            ),
            // Silent for longer than the idle limit.
            (
                vec![Step::Write(cut), Step::Wait(3000)],
                CoachError::Timeout,
            ),
        ];
        for (steps, expected) in cases {
            let (url, hits) = stream_server(steps).await;
            let (tx, _rx) = mpsc::channel(64);
            let r = client_at(&url)
                .messages_stream(body(CoachModel::Opus), tx)
                .await;
            assert_eq!(r.expect_err("fails"), expected);
            assert_eq!(hits.load(Ordering::SeqCst), 1, "{expected:?}");
        }
    }

    #[tokio::test]
    async fn pings_keep_a_stream_alive_but_the_total_limit_still_ends_it() {
        let ping = || Step::Write("event: ping\ndata: {\"type\": \"ping\"}\n\n".into());
        let mut steps = Vec::new();
        for _ in 0..40 {
            steps.extend([ping(), Step::Wait(100)]);
        }
        let (url, _) = stream_server(steps).await;
        let mut client = client_at(&url);
        client.timings.stream_total = Duration::from_millis(900);
        let (tx, _rx) = mpsc::channel(8);
        let started = Instant::now();
        let r = client.messages_stream(body(CoachModel::Opus), tx).await;
        assert_eq!(r.expect_err("total"), CoachError::Timeout);
        // Longer than the 300 ms idle limit: the pings counted.
        assert!(started.elapsed() >= Duration::from_millis(900));
    }

    #[tokio::test]
    async fn dropping_the_receiver_cancels_a_silent_stream() {
        let (url, _) = stream_server(vec![Step::Wait(3000)]).await;
        let mut client = client_at(&url);
        client.timings.stream_idle = Duration::from_secs(5);
        let (tx, rx) = mpsc::channel(8);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(50)).await;
            drop(rx);
        });
        let started = Instant::now();
        let r = client.messages_stream(body(CoachModel::Opus), tx).await;
        assert_eq!(r.expect_err("cancelled"), CoachError::Cancelled);
        assert!(started.elapsed() < Duration::from_secs(2));
    }

    #[tokio::test]
    async fn count_tokens_sends_only_the_fields_it_accepts() {
        let server = TestServer::start(vec![Reply::json(200, json!({ "input_tokens": 42 }))]).await;
        let n = client(&server).count_tokens(body(CoachModel::Opus)).await;
        assert_eq!(n, Ok(42));
        let request = &server.requests()[0];
        assert_eq!(request.target, "/v1/messages/count_tokens");
        assert_eq!(request.header("anthropic-beta"), None);
        let sent: Value = serde_json::from_str(&request.body).expect("json");
        let mut fields: Vec<_> = sent.as_object().expect("object").keys().collect();
        fields.sort();
        assert_eq!(fields, ["messages", "model", "output_config"]);
    }

    /// A request to this machine must never go through a proxy from the environment: it would
    /// see the key and the prompt. The test runs itself again with the proxy variables set, since
    /// they are read once per process.
    #[tokio::test]
    async fn a_local_base_url_ignores_the_proxy_settings() {
        const CHILD: &str = "INVESTPRO_PROXY_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let server = TestServer::start(vec![Reply::json(200, message("direct"))]).await;
            let r = client(&server)
                .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
                .await;
            assert_eq!(answer(r), "direct");
            return;
        }
        let proxy = TestServer::start(vec![Reply::status(502); 8]).await;
        let url = proxy.base_url();
        let child = tokio::task::spawn_blocking(move || {
            std::process::Command::new(std::env::current_exe().expect("test binary"))
                .args([
                    "--exact",
                    "coach::client::tests::a_local_base_url_ignores_the_proxy_settings",
                ])
                .env(CHILD, "1")
                .env("HTTP_PROXY", &url)
                .env("http_proxy", &url)
                .env("ALL_PROXY", &url)
                .env_remove("NO_PROXY")
                .env_remove("no_proxy")
                .output()
                .expect("run")
        });
        let out = child.await.expect("joined");
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(out.status.success() && text.contains("1 passed"), "{text}");
        assert!(proxy.requests().is_empty(), "the proxy saw a request");
    }

    /// `Debug` of a request or header map (a log line, a panic) must not show the key.
    #[test]
    fn c1_the_key_header_is_marked_sensitive() {
        let request = client_at("http://127.0.0.1:1")
            .post("/v1/messages", &body(CoachModel::Opus))
            .expect("request")
            .build()
            .expect("request");
        assert!(request.headers()["x-api-key"].is_sensitive());
        assert!(!format!("{request:?}").contains(KEY));
        let candidate = AnthropicClient::with_headers(
            reqwest::Client::new().get("http://127.0.0.1:1"),
            &KEY.to_owned().into(),
        );
        let request = candidate.expect("request").build().expect("request");
        assert!(request.headers()["x-api-key"].is_sensitive());
    }

    /// Closes the first connection without an answer, then sends `replies`.
    async fn drops_first(replies: Vec<(u16, &'static str)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let url = format!("http://{}", listener.local_addr().expect("addr"));
        tokio::spawn(async move {
            let mut replies = std::iter::once(None).chain(replies.into_iter().map(Some));
            while let Ok((mut socket, _)) = listener.accept().await {
                let _ = socket.read(&mut [0u8; 8192]).await;
                if let Some(Some((status, body))) = replies.next() {
                    let text = format!(
                        "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = socket.write_all(text.as_bytes()).await;
                }
            }
        });
        url
    }

    /// The first attempt may have been billed, so nothing that follows makes it free.
    #[tokio::test]
    async fn c10_after_a_dropped_attempt_every_error_counts_at_the_worst_case() {
        let cases = [
            (vec![(400, "{}")], MSG_UNAVAILABLE),
            (vec![(401, "{}")], MSG_KEY_REJECTED),
            (vec![(529, "{}"), (529, "{}")], MSG_UNAVAILABLE),
            (vec![(500, "{}"), (403, "{}")], MSG_UNAVAILABLE),
        ];
        for (replies, message) in cases {
            for stream in [false, true] {
                let client = client_at(&drops_first(replies.clone()).await);
                let (tx, _rx) = mpsc::channel(8);
                let r = if stream {
                    client.messages_stream(body(CoachModel::Opus), tx).await
                } else {
                    client
                        .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
                        .await
                };
                let settlement = Settlement::of(&r);
                assert_eq!(
                    settlement,
                    Settlement::Estimate {
                        stop: "connection_lost"
                    },
                    "{replies:?} {r:?}"
                );
                // The user still reads what went wrong in the end.
                assert_eq!(AppError::from(r.expect_err("failed")).message, message);
            }
        }

        // The key is removed between the attempts.
        let mut client = client_at(&drops_first(vec![]).await);
        let reads = AtomicUsize::new(0);
        client.key = Arc::new(move || {
            (reads.fetch_add(1, Ordering::SeqCst) == 0).then(|| KEY.to_owned().into())
        });
        let r = client
            .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
            .await;
        assert!(
            matches!(Settlement::of(&r), Settlement::Estimate { .. }),
            "{r:?}"
        );

        // Nothing dropped: an error status alone is still free.
        let server = TestServer::start(vec![api_error(400, "x")]).await;
        let r = client_at(&server.base_url())
            .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
            .await;
        assert_eq!(Settlement::of(&r), Settlement::Release);
    }

    /// A reply or a stream that doesn't stop is cut with a clear error, and counted.
    #[tokio::test]
    async fn c10_an_endless_reply_ends_with_a_clear_error() {
        let too_long = |r: Result<MessagesResponse, CoachError>| {
            assert_eq!(
                Settlement::of(&r),
                Settlement::Estimate { stop: "too_large" }
            );
            let err = AppError::from(r.expect_err("too large"));
            assert_eq!(err.message, MSG_ANSWER_TOO_LONG);
        };
        let server =
            TestServer::start(vec![Reply::json(200, message(&"x".repeat(MAX_BODY_BYTES)))]).await;
        too_long(
            client(&server)
                .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
                .await,
        );

        // Many small, valid events that add up.
        let ping = "event: ping\ndata: {\"type\": \"ping\"}\n\n".repeat(25_000);
        let (url, _) = stream_server(
            (0..=MAX_STREAM_BYTES / ping.len())
                .map(|_| Step::Write(ping.clone()))
                .collect(),
        )
        .await;
        let mut slow = client_at(&url);
        slow.timings.stream_total = Duration::from_secs(60);
        let (tx, _rx) = mpsc::channel(8);
        too_long(slow.messages_stream(body(CoachModel::Opus), tx).await);

        // An error body is only read as far as it can matter.
        let huge = Reply::json(
            400,
            json!({ "error": { "type": "x", "message": "x".repeat(200_000) } }),
        );
        let server = TestServer::start(vec![huge]).await;
        let r = client(&server)
            .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
            .await;
        assert!(
            matches!(r, Err(CoachError::Status { status: 400, .. })),
            "{r:?}"
        );
    }

    #[tokio::test]
    async fn a_redirect_is_not_followed() {
        let elsewhere = TestServer::start(vec![Reply::json(200, message("x"))]).await;
        let server = TestServer::start(vec![
            Reply::status(307).with_header("location", &elsewhere.base_url()),
        ])
        .await;
        let r = client(&server)
            .messages(body(CoachModel::Opus), REQUEST_TIMEOUT)
            .await;
        assert!(matches!(r, Err(CoachError::Status { status: 307, .. })));
        assert!(elsewhere.requests().is_empty());
    }

    /// The real client against the real mock endpoint, at this build's fixed URL. Needs
    /// `pnpm mock:state`; run with `cargo test coach_mock_smoke -- --ignored`.
    #[cfg(not(feature = "prod"))]
    #[tokio::test]
    #[ignore = "needs the local mock (pnpm mock:state)"]
    async fn coach_mock_smoke() {
        let client =
            AnthropicClient::new(Arc::new(|| Some("test".to_owned().into()))).expect("client");
        assert_eq!(client.validate_key(&"test".to_owned().into()).await, Ok(()));
        assert_eq!(
            client.validate_key(&"bad".to_owned().into()).await,
            Err(CoachError::KeyRejected)
        );
        assert_eq!(
            client.validate_key(&"org".to_owned().into()).await,
            Err(CoachError::KeyNeedsWorkspace)
        );
        for model in CoachModel::ALL {
            assert!(client.count_tokens(body(model)).await.expect("count") > 0);
            let plain = answer(client.messages(body(model), REQUEST_TIMEOUT).await);
            let (tx, mut rx) = mpsc::channel(256);
            let streamed = answer(client.messages_stream(body(model), tx).await);
            let mut shown = String::new();
            while let Some(StreamEvent::TextDelta(t)) = rx.recv().await {
                shown.push_str(&t);
            }
            assert!(!plain.is_empty());
            assert_eq!((&plain, &plain), (&streamed, &shown));
        }
    }

    #[test]
    fn limits_are_the_documented_ones() {
        let t = Timings::default();
        assert_eq!(t.request, Duration::from_secs(60));
        assert_eq!(t.stream_idle, Duration::from_secs(30));
        assert_eq!(t.stream_total, Duration::from_secs(300));
        assert_eq!((MAX_RETRIES, MAX_RETRY_AFTER.as_secs()), (2, 10));
    }
}
