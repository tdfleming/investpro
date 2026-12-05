//! `HttpClient`: the real `ClearStreetApi` (PLAN.md §5 retry rules, SAFETY.md S-1/S-12).

use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::{Method, StatusCode, header};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use url::Url;

use crate::clearstreet::api::{ClearStreetApi, is_order_mutation};
use crate::clearstreet::envelope::Envelope;
use crate::clearstreet::rate_limit::RateLimiter;
use crate::error::AppError;
use crate::safety::TradingGuard;

/// Supplies the current API key, or `None` when not connected. Called per request so a
/// replaced key takes effect immediately; the key never leaves Rust.
pub type KeySupplier = Arc<dyn Fn() -> Option<SecretString> + Send + Sync>;
/// Called once per 401 (session module stops pollers and asks for a new key).
pub type UnauthorizedHook = Arc<dyn Fn() + Send + Sync>;
/// Called on 429 with the pause length (UI emits `rate-limited`).
pub type RateLimitedHook = Arc<dyn Fn(Duration) + Send + Sync>;

pub const GET_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(5);

/// GET retry policy: `max_retries` extra attempts, backoff `base × 2ⁿ ± 20 %`.
#[derive(Debug, Clone, Copy)]
pub struct RetryPolicy {
    pub max_retries: u32,
    pub base: Duration,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_retries: 3,
            base: Duration::from_millis(500),
        }
    }
}

impl RetryPolicy {
    fn backoff(&self, attempt: u32) -> Duration {
        let jitter = rand::random_range(0.8..=1.2);
        self.base
            .mul_f64(f64::from(2u32.saturating_pow(attempt)) * jitter)
    }
}

pub struct HttpClient {
    base_url: Url,
    http: reqwest::Client,
    key: KeySupplier,
    limiter: Arc<RateLimiter>,
    retry: RetryPolicy,
    on_unauthorized: RwLock<Option<UnauthorizedHook>>,
    on_rate_limited: RwLock<Option<RateLimitedHook>>,
}

impl HttpClient {
    pub fn new(
        base_url: &str,
        key: KeySupplier,
        limiter: Arc<RateLimiter>,
    ) -> Result<Self, AppError> {
        let base_url = Url::parse(base_url)
            .map_err(|e| AppError::internal(format!("Invalid ClearStreet base URL: {e}")))?;
        let http = reqwest::Client::builder()
            .user_agent(concat!("InvestPro/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(CONNECT_TIMEOUT)
            .build()
            .map_err(|e| AppError::internal(format!("Couldn't create the HTTP client: {e}")))?;
        Ok(Self {
            base_url,
            http,
            key,
            limiter,
            retry: RetryPolicy::default(),
            on_unauthorized: RwLock::new(None),
            on_rate_limited: RwLock::new(None),
        })
    }

    /// For tests: shorter backoff.
    pub fn with_retry_policy(mut self, retry: RetryPolicy) -> Self {
        self.retry = retry;
        self
    }

    pub fn set_on_unauthorized(&self, hook: UnauthorizedHook) {
        if let Ok(mut slot) = self.on_unauthorized.write() {
            *slot = Some(hook);
        }
    }

    pub fn set_on_rate_limited(&self, hook: RateLimitedHook) {
        if let Ok(mut slot) = self.on_rate_limited.write() {
            *slot = Some(hook);
        }
    }

    fn url(&self, path: &str) -> Result<Url, AppError> {
        self.base_url
            .join(path)
            .map_err(|e| AppError::internal(format!("Invalid API path {path}: {e}")))
    }

    fn bearer(&self) -> Result<String, AppError> {
        let key = (self.key)().ok_or_else(AppError::not_connected)?;
        Ok(format!("Bearer {}", key.expose_secret()))
    }

    /// Sends one request (no retry) and classifies the outcome.
    async fn send_once(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
        timeout: Duration,
    ) -> Result<Response, AppError> {
        let auth = self.bearer()?;
        self.limiter.acquire().await;
        let mut req = self
            .http
            .request(method.clone(), self.url(path)?)
            .header(header::AUTHORIZATION, auth)
            .header(header::ACCEPT, "application/json")
            .timeout(timeout);
        if !query.is_empty() {
            req = req.query(query);
        }
        if let Some(body) = body {
            req = req.json(body);
        }
        let res = req.send().await?;
        let status = res.status();
        let retry_after = res
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.trim().parse::<u64>().ok())
            .map(Duration::from_secs);
        let bytes = res.bytes().await?;
        let mut envelope: Envelope<Value> = if bytes.is_empty() {
            Envelope {
                data: None,
                error: None,
                metadata: Default::default(),
                http_status: 0,
            }
        } else {
            serde_json::from_slice(&bytes)?
        };
        envelope.http_status = status.as_u16();
        Ok(Response {
            status,
            retry_after,
            envelope,
        })
    }

    /// Turns the statuses every method treats the same into errors (401, 403, 429, 5xx).
    /// Returns the envelope for 2xx and other 4xx.
    async fn classify(
        &self,
        method: &Method,
        path: &str,
        r: Response,
    ) -> Result<Envelope<Value>, AppError> {
        let request_id = r.envelope.request_id().map(str::to_owned);
        let attach = |e: AppError| match &request_id {
            Some(id) => e.with_request_id(id.clone()),
            None => e,
        };
        let api_message = r.envelope.error.as_ref().map(|e| e.message.clone());
        match r.status {
            s if s.is_success() => Ok(r.envelope),
            StatusCode::UNAUTHORIZED => {
                tracing::warn!(%method, path, request_id = ?request_id, "401 from ClearStreet");
                let hook = self.on_unauthorized.read().ok().and_then(|h| h.clone());
                if let Some(hook) = hook {
                    hook();
                }
                Err(attach(AppError::unauthorized()))
            }
            StatusCode::FORBIDDEN => {
                tracing::warn!(%method, path, request_id = ?request_id, "403 from ClearStreet");
                Err(attach(AppError::forbidden(
                    api_message.as_deref().unwrap_or("forbidden"),
                )))
            }
            StatusCode::TOO_MANY_REQUESTS => {
                let pause = r.retry_after.unwrap_or(DEFAULT_RETRY_AFTER);
                tracing::warn!(%method, path, pause_secs = pause.as_secs(), "429 from ClearStreet");
                self.limiter.pause_for(pause).await;
                let hook = self.on_rate_limited.read().ok().and_then(|h| h.clone());
                if let Some(hook) = hook {
                    hook(pause);
                }
                Err(attach(AppError::rate_limited()))
            }
            s if s.is_server_error() => {
                tracing::warn!(%method, path, status = s.as_u16(), request_id = ?request_id, "5xx from ClearStreet");
                Err(attach(AppError::server()))
            }
            s => {
                tracing::info!(%method, path, status = s.as_u16(), request_id = ?request_id, "4xx from ClearStreet");
                Ok(r.envelope)
            }
        }
    }
}

struct Response {
    status: StatusCode,
    retry_after: Option<Duration>,
    envelope: Envelope<Value>,
}

fn retryable(result: &Result<Response, AppError>) -> bool {
    match result {
        Err(e) => e.kind == crate::error::ErrorKind::Network,
        Ok(r) => r.status.is_server_error(),
    }
}

#[async_trait]
impl ClearStreetApi for HttpClient {
    async fn get_json(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Envelope<Value>, AppError> {
        let mut attempt = 0;
        let result = loop {
            let result = self
                .send_once(Method::GET, path, query, None, GET_TIMEOUT)
                .await;
            if attempt < self.retry.max_retries && retryable(&result) {
                let wait = self.retry.backoff(attempt);
                tracing::debug!(
                    path,
                    attempt,
                    wait_ms = wait.as_millis() as u64,
                    "retrying GET"
                );
                tokio::time::sleep(wait).await;
                attempt += 1;
                continue;
            }
            break result;
        };
        let envelope = self.classify(&Method::GET, path, result?).await?;
        match &envelope.error {
            // A 4xx on a read: surface ClearStreet's message.
            Some(err) if envelope.http_status >= 400 => {
                let e = AppError::api(err.message.clone()).with_http_status(envelope.http_status);
                Err(match envelope.request_id() {
                    Some(id) => e.with_request_id(id),
                    None => e,
                })
            }
            _ => Ok(envelope),
        }
    }

    async fn send_json(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        guard: Option<&TradingGuard>,
        timeout: Duration,
    ) -> Result<Envelope<Value>, AppError> {
        if guard.is_none() && is_order_mutation(&method, path) {
            tracing::error!(%method, path, "order-changing request without TradingGuard blocked");
            return Err(AppError::blocked(
                "Order changes can only be sent through the confirmation flow.",
            ));
        }
        let response = self
            .send_once(method.clone(), path, &[], body.as_ref(), timeout)
            .await?;
        self.classify(&method, path, response).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::clearstreet::test_server::{Reply, TestServer};
    use crate::error::ErrorKind;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn key() -> KeySupplier {
        Arc::new(|| Some(SecretString::from("test-key-123".to_string())))
    }

    fn client(server: &TestServer) -> HttpClient {
        HttpClient::new(&server.base_url(), key(), Arc::new(RateLimiter::default()))
            .expect("client")
            .with_retry_policy(RetryPolicy {
                max_retries: 3,
                base: Duration::from_millis(1),
            })
    }

    fn ok(data: Value) -> Reply {
        Reply::json(
            200,
            json!({ "data": data, "error": null, "metadata": { "request_id": "rid-1" } }),
        )
    }

    #[tokio::test]
    async fn get_parses_envelope_and_sends_auth_headers() {
        let server = TestServer::start(vec![ok(json!([{ "id": 19816 }]))]).await;
        let env = client(&server)
            .get_json("/v1/accounts", &[("page_size", "10".into())])
            .await
            .expect("ok");
        assert_eq!(env.data, Some(json!([{ "id": 19816 }])));
        assert_eq!(env.request_id(), Some("rid-1"));
        let req = &server.requests()[0];
        assert_eq!(req.method, "GET");
        assert_eq!(req.target, "/v1/accounts?page_size=10");
        assert_eq!(
            req.header("authorization").as_deref(),
            Some("Bearer test-key-123")
        );
        assert!(
            req.header("user-agent")
                .unwrap_or_default()
                .starts_with("InvestPro/")
        );
    }

    #[tokio::test]
    async fn get_retries_three_times_on_500_then_fails_with_server() {
        let server = TestServer::start(vec![Reply::status(500); 4]).await;
        let err = client(&server)
            .get_json("/v1/accounts", &[])
            .await
            .expect_err("fails");
        assert_eq!(err.kind, ErrorKind::Server);
        assert_eq!(server.requests().len(), 4);
    }

    #[tokio::test]
    async fn get_recovers_after_a_transient_500() {
        let server = TestServer::start(vec![Reply::status(503), ok(json!([]))]).await;
        client(&server)
            .get_json("/v1/accounts", &[])
            .await
            .expect("ok");
        assert_eq!(server.requests().len(), 2);
    }

    #[tokio::test]
    async fn get_does_not_retry_4xx_and_returns_api_message() {
        let server = TestServer::start(vec![Reply::json(
            404,
            json!({ "error": { "code": 404, "message": "Instrument not found" }, "metadata": { "request_id": "rid-404" } }),
        )])
        .await;
        let err = client(&server)
            .get_json("/v1/instruments/x", &[])
            .await
            .expect_err("fails");
        assert_eq!(err.kind, ErrorKind::Api);
        assert_eq!(err.message, "Instrument not found");
        assert_eq!(err.request_id.as_deref(), Some("rid-404"));
        assert!(err.is_not_found());
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test]
    async fn s12_post_is_not_retried_on_500() {
        let server = TestServer::start(vec![Reply::status(500); 4]).await;
        let err = client(&server)
            .send_json(
                Method::POST,
                "/v1/watchlists",
                Some(json!({ "name": "x" })),
                None,
                GET_TIMEOUT,
            )
            .await
            .expect_err("fails");
        assert_eq!(err.kind, ErrorKind::Server);
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test]
    async fn send_returns_4xx_envelope_with_details_and_status() {
        let server = TestServer::start(vec![Reply::json(
            400,
            json!({ "error": { "code": 400, "message": "Risk check failed",
                     "details": [{ "subject": "order:019d", "type": "BUYING_POWER" }] },
                    "metadata": { "request_id": "rid-400" } }),
        )])
        .await;
        let guard = crate::safety::test_support::guard();
        let env = client(&server)
            .send_json(
                Method::POST,
                "/v1/accounts/1/orders",
                Some(json!([])),
                Some(&guard),
                GET_TIMEOUT,
            )
            .await
            .expect("ClearStreet answered");
        assert_eq!(env.http_status, 400);
        assert_eq!(
            env.error.expect("error").details.expect("details")[0]["type"],
            "BUYING_POWER"
        );
        assert_eq!(server.requests()[0].body, "[]");
    }

    #[tokio::test]
    async fn s1_order_mutation_without_guard_is_blocked() {
        let server = TestServer::start(vec![]).await;
        let c = client(&server);
        let cases = [
            (Method::POST, "/v1/accounts/1/orders"),
            (Method::DELETE, "/v1/accounts/1/orders"),
            (Method::PATCH, "/v1/accounts/1/orders/abc"),
            (Method::DELETE, "/v1/accounts/1/orders/abc"),
            (Method::POST, "/v1/accounts/1/positions/instructions"),
        ];
        for (method, path) in cases {
            let err = c
                .send_json(method, path, None, None, GET_TIMEOUT)
                .await
                .expect_err("blocked");
            assert_eq!(err.kind, ErrorKind::Blocked, "{path}");
        }
        assert!(server.requests().is_empty(), "nothing may reach the server");
    }

    #[tokio::test]
    async fn unauthorized_calls_the_hook_and_is_not_retried() {
        let server = TestServer::start(vec![Reply::status(401); 2]).await;
        let c = client(&server);
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = calls.clone();
        c.set_on_unauthorized(Arc::new(move || {
            seen.fetch_add(1, Ordering::SeqCst);
        }));
        let err = c.get_json("/v1/accounts", &[]).await.expect_err("401");
        assert_eq!(err.kind, ErrorKind::Unauthorized);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(server.requests().len(), 1);
    }

    #[tokio::test]
    async fn forbidden_maps_to_forbidden() {
        let server = TestServer::start(vec![Reply::json(
            403,
            json!({ "error": { "code": 403, "message": "no permission" }, "metadata": { "request_id": "r" } }),
        )])
        .await;
        let err = client(&server)
            .get_json("/v1/accounts", &[])
            .await
            .expect_err("403");
        assert_eq!(err.kind, ErrorKind::Forbidden);
        assert!(err.message.contains("no permission"));
    }

    #[tokio::test]
    async fn rate_limited_honours_retry_after_and_calls_hook() {
        let server =
            TestServer::start(vec![Reply::status(429).with_header("Retry-After", "2")]).await;
        let limiter = Arc::new(RateLimiter::default());
        let c = HttpClient::new(&server.base_url(), key(), limiter.clone()).expect("client");
        let paused = Arc::new(std::sync::Mutex::new(None));
        let seen = paused.clone();
        c.set_on_rate_limited(Arc::new(move |d| {
            if let Ok(mut slot) = seen.lock() {
                *slot = Some(d);
            }
        }));
        let err = c.get_json("/v1/accounts", &[]).await.expect_err("429");
        assert_eq!(err.kind, ErrorKind::RateLimited);
        assert_eq!(*paused.lock().expect("lock"), Some(Duration::from_secs(2)));
        let until = limiter.paused_until().await.expect("limiter paused");
        let remaining = until - tokio::time::Instant::now();
        assert!(
            remaining > Duration::from_millis(1500) && remaining <= Duration::from_secs(2),
            "{remaining:?}"
        );
        assert_eq!(server.requests().len(), 1, "429 is not retried");
    }

    #[tokio::test]
    async fn not_connected_without_a_key_and_nothing_is_sent() {
        let server = TestServer::start(vec![]).await;
        let c = HttpClient::new(
            &server.base_url(),
            Arc::new(|| None),
            Arc::new(RateLimiter::default()),
        )
        .expect("client");
        let err = c.get_json("/v1/accounts", &[]).await.expect_err("no key");
        assert_eq!(err.kind, ErrorKind::NotConnected);
        assert!(server.requests().is_empty());
    }

    #[tokio::test]
    async fn network_errors_are_retried_then_reported() {
        // Nothing listens on the port: every attempt fails to connect.
        let c = HttpClient::new(
            "http://127.0.0.1:9",
            key(),
            Arc::new(RateLimiter::default()),
        )
        .expect("client")
        .with_retry_policy(RetryPolicy {
            max_retries: 2,
            base: Duration::from_millis(1),
        });
        let err = c.get_json("/v1/accounts", &[]).await.expect_err("network");
        assert_eq!(err.kind, ErrorKind::Network);
    }

    #[test]
    fn backoff_doubles_with_jitter() {
        let p = RetryPolicy::default();
        for attempt in 0..3 {
            let d = p.backoff(attempt).as_millis();
            let nominal = 500 * 2u128.pow(attempt);
            assert!(
                d >= nominal * 8 / 10 && d <= nominal * 12 / 10,
                "attempt {attempt}: {d}"
            );
        }
    }
}
