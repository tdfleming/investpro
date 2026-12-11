//! `HttpClient`: the real `ClearStreetApi` (PLAN.md §5 retry rules, SAFETY.md S-1/S-12).

use std::sync::{Arc, RwLock};
use std::time::Duration;

use async_trait::async_trait;
use reqwest::{Method, StatusCode, header};
use secrecy::{ExposeSecret, SecretString};
use serde_json::Value;
use url::Url;

use crate::clearstreet::api::{ClearStreetApi, is_instruction_submit, is_order_mutation};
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
/// App-wide check run right before **every** guarded (order-changing) request is sent,
/// after the guard's own [`TradingGuard::precheck`]. Set in `lib.rs`: the session must be
/// connected and no pasted key may be under validation. `Err` → nothing is sent.
pub type GuardedPrecheck = Arc<dyn Fn() -> Result<(), AppError> + Send + Sync>;

pub const GET_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_RETRY_AFTER: Duration = Duration::from_secs(5);
/// A guarded request waits at most this long for a rate-limit token (the bucket's normal
/// spacing), and never for a 429 pause: a confirmed order must not sit in a queue and go
/// out minutes later, after live trading was turned off or the account changed.
pub const GUARDED_MAX_LIMITER_WAIT: Duration = Duration::from_secs(1);
/// What a guarded request returns when the limiter would make it wait.
pub const MSG_SLOW_DOWN: &str =
    "ClearStreet asked us to slow down. Nothing was sent. Try again in a moment.";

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
    guarded_precheck: RwLock<Option<GuardedPrecheck>>,
}

impl HttpClient {
    pub fn new(
        base_url: &str,
        key: KeySupplier,
        limiter: Arc<RateLimiter>,
    ) -> Result<Self, AppError> {
        let base_url = Url::parse(base_url)
            .map_err(|e| AppError::bug(format_args!("invalid ClearStreet base URL: {e}")))?;
        let builder = reqwest::Client::builder();
        // The mock build only talks to this machine: a proxy from the environment can't reach
        // it, and would see the requests. The prod build keeps the user's proxy settings.
        #[cfg(not(feature = "prod"))]
        let builder = builder.no_proxy();
        let http = builder
            .user_agent(concat!("InvestPro/", env!("CARGO_PKG_VERSION")))
            .connect_timeout(CONNECT_TIMEOUT)
            // S-12: no automatic resend of any kind. reqwest's default policy retries
            // protocol NACKs (e.g. HTTP/2 REFUSED_STREAM); our own GET retry is the only
            // retry, and it never touches POST/PATCH/DELETE.
            .retry(reqwest::retry::never())
            // A redirect would resend the request (a 307/308 even re-POSTs the body) to
            // another URL. ClearStreet doesn't redirect API calls, so never follow one.
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| AppError::bug(format_args!("couldn't create the HTTP client: {e}")))?;
        Ok(Self {
            base_url,
            http,
            key,
            limiter,
            retry: RetryPolicy::default(),
            on_unauthorized: RwLock::new(None),
            on_rate_limited: RwLock::new(None),
            guarded_precheck: RwLock::new(None),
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

    pub fn set_guarded_precheck(&self, check: GuardedPrecheck) {
        if let Ok(mut slot) = self.guarded_precheck.write() {
            *slot = Some(check);
        }
    }

    /// Waits for the limiter. A guarded request never waits out a 429 pause and waits for
    /// a token only up to [`GUARDED_MAX_LIMITER_WAIT`]; otherwise it is refused (`blocked`,
    /// nothing sent).
    async fn wait_for_limiter(
        &self,
        method: &Method,
        path: &str,
        guarded: bool,
    ) -> Result<(), AppError> {
        if !guarded {
            self.limiter.acquire().await;
            return Ok(());
        }
        self.limiter
            .try_acquire(GUARDED_MAX_LIMITER_WAIT)
            .await
            .map_err(|wait| {
                tracing::warn!(%method, path, wait_ms = wait.as_millis() as u64, "order change refused while rate limited; nothing sent");
                AppError::blocked(MSG_SLOW_DOWN)
            })
    }

    /// The guard's own check, then the app-wide one.
    fn guarded_prechecks(&self, guard: &TradingGuard<'_>) -> Result<(), AppError> {
        guard.precheck()?;
        let global = self.guarded_precheck.read().ok().and_then(|h| h.clone());
        match global {
            Some(check) => check(),
            None => Ok(()),
        }
    }

    fn url(&self, path: &str) -> Result<Url, AppError> {
        self.base_url
            .join(path)
            .map_err(|e| AppError::bug(format_args!("invalid API path {path}: {e}")))
    }

    fn bearer(&self) -> Result<String, AppError> {
        let key = (self.key)().ok_or_else(AppError::not_connected)?;
        Ok(format!("Bearer {}", key.expose_secret()))
    }

    /// Sends one request (no retry) and classifies the outcome. A guarded request is
    /// refused (`blocked`, nothing sent) if the limiter would make it wait or a precheck
    /// fails. The prechecks and the key are read after the limiter, right before sending.
    async fn send_once(
        &self,
        method: Method,
        url: Url,
        query: &[(&str, String)],
        body: Option<&Value>,
        timeout: Duration,
        guard: Option<&TradingGuard<'_>>,
    ) -> Result<Response, AppError> {
        self.send_once_with(method, url, query, body, timeout, guard, false)
            .await
    }

    /// [`Self::send_once`]; with `tolerate_5xx_body`, a 5xx whose body isn't JSON comes
    /// back as a `Response` with an empty envelope (and `body_parsed: false`) instead of a
    /// parse error, so the caller still sees the 5xx. Only
    /// [`ClearStreetApi::send_instruction_json`] sets it.
    #[allow(clippy::too_many_arguments)]
    async fn send_once_with(
        &self,
        method: Method,
        url: Url,
        query: &[(&str, String)],
        body: Option<&Value>,
        timeout: Duration,
        guard: Option<&TradingGuard<'_>>,
        tolerate_5xx_body: bool,
    ) -> Result<Response, AppError> {
        let path = url.path().to_owned();
        // Not connected: fail before taking a rate-limit token.
        self.bearer()?;
        self.wait_for_limiter(&method, &path, guard.is_some())
            .await?;
        // No `.await` from here until `send()`: what was checked is what goes out.
        if let Some(guard) = guard
            && let Err(e) = self.guarded_prechecks(guard)
        {
            tracing::warn!(%method, path, reason = %e.message, "order change refused before sending");
            return Err(e);
        }
        let auth = self.bearer()?;
        let mut req = self
            .http
            .request(method.clone(), url)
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
        let empty = || Envelope {
            data: None,
            error: None,
            metadata: Default::default(),
            http_status: 0,
        };
        let mut body_parsed = false;
        let mut envelope: Envelope<Value> = if bytes.is_empty() {
            empty()
        } else if tolerate_5xx_body && status.is_server_error() {
            match serde_json::from_slice(&bytes) {
                Ok(env) => {
                    body_parsed = true;
                    env
                }
                Err(e) => {
                    tracing::warn!(%method, path, status = status.as_u16(), error = %e, "5xx body isn't an envelope");
                    empty()
                }
            }
        } else {
            let env = serde_json::from_slice(&bytes)?;
            body_parsed = true;
            env
        };
        envelope.http_status = status.as_u16();
        Ok(Response {
            status,
            retry_after,
            envelope,
            body_parsed,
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
                    api_message.as_deref().unwrap_or(""),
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
    /// The body was a JSON envelope (`false` for an empty body, or a non-JSON 5xx body
    /// read by [`ClearStreetApi::send_instruction_json`]).
    body_parsed: bool,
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
                .send_once(Method::GET, self.url(path)?, query, None, GET_TIMEOUT, None)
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
        guard: Option<&TradingGuard<'_>>,
        timeout: Duration,
    ) -> Result<Envelope<Value>, AppError> {
        // S-1 on what would actually be requested: the joined, normalised URL path (so
        // `..`, `%2e%2e` or doubled slashes can't disguise an order endpoint), and on the
        // raw string as well.
        let url = self.url(path)?;
        let mutation = is_order_mutation(&method, path) || is_order_mutation(&method, url.path());
        if guard.is_none() && mutation {
            tracing::error!(%method, path, "order-changing request without TradingGuard blocked");
            return Err(AppError::blocked(
                "Order changes can only be sent through the confirmation flow.",
            ));
        }
        let response = self
            .send_once(method.clone(), url, &[], body.as_ref(), timeout, guard)
            .await?;
        self.classify(&method, path, response).await
    }

    async fn send_instruction_json(
        &self,
        path: &str,
        body: Option<Value>,
        guard: Option<&TradingGuard<'_>>,
        timeout: Duration,
    ) -> Result<Envelope<Value>, AppError> {
        let method = Method::POST;
        let url = self.url(path)?;
        // Only the instruction POST may read a 5xx body; order endpoints never do.
        if !is_instruction_submit(&method, path) || !is_instruction_submit(&method, url.path()) {
            tracing::error!(
                path,
                "send_instruction_json used for another endpoint; refused"
            );
            return Err(AppError::internal(
                "Only option instructions can be sent this way. Nothing was sent.",
            ));
        }
        if guard.is_none() {
            tracing::error!(path, "order-changing request without TradingGuard blocked");
            return Err(AppError::blocked(
                "Order changes can only be sent through the confirmation flow.",
            ));
        }
        let response = self
            .send_once_with(
                method.clone(),
                url,
                &[],
                body.as_ref(),
                timeout,
                guard,
                true,
            )
            .await?;
        if response.status.is_server_error()
            && response.body_parsed
            && response.envelope.data.as_ref().is_some_and(Value::is_array)
        {
            tracing::warn!(
                path,
                status = response.status.as_u16(),
                request_id = ?response.envelope.request_id(),
                "5xx from ClearStreet with instruction rows"
            );
            return Ok(response.envelope);
        }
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

    /// A request to this machine must never go through a proxy from the environment: it would
    /// see the key and the account data. The test runs itself again with the proxy variables set, since
    /// they are read once per process.
    #[cfg(not(feature = "prod"))]
    #[tokio::test]
    async fn a_local_base_url_ignores_the_proxy_settings() {
        const CHILD: &str = "INVESTPRO_PROXY_TEST_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let server = TestServer::start(vec![ok(json!([]))]).await;
            client(&server)
                .get_json("/v1/accounts", &[])
                .await
                .expect("direct");
            return;
        }
        let proxy = TestServer::start(vec![Reply::status(502); 8]).await;
        let url = proxy.base_url();
        let child = tokio::task::spawn_blocking(move || {
            std::process::Command::new(std::env::current_exe().expect("test binary"))
                .args([
                    "--exact",
                    "clearstreet::client::tests::a_local_base_url_ignores_the_proxy_settings",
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
            (Method::DELETE, "/v1/accounts/1/positions/instructions/abc"),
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
    async fn s1_dot_segments_cannot_disguise_an_order_mutation() {
        let server = TestServer::start(vec![]).await;
        let c = client(&server);
        let cases = [
            (Method::POST, "/v1/accounts/1/watchlists/../orders"),
            (Method::POST, "/v1/accounts/1/x/%2e%2e/orders"),
            (Method::POST, "/v1/accounts/1/x/.%2E/orders"),
            (Method::DELETE, "/v1/accounts/1/orders/preview/../abc"),
            (Method::PATCH, "/v1/accounts/1/orders/./abc"),
            (Method::POST, "/v1/accounts/1/positions/x/../instructions"),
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
    async fn s12_redirects_are_not_followed() {
        // A 307 would make reqwest re-POST the body to the new location.
        let server = TestServer::start(vec![
            Reply::status(307).with_header("Location", "/v1/elsewhere"),
            Reply::status(308).with_header("Location", "/v1/elsewhere"),
            ok(json!([])),
        ])
        .await;
        let c = client(&server);
        let res = c
            .send_json(
                Method::POST,
                "/v1/watchlists",
                Some(json!({ "name": "x" })),
                None,
                GET_TIMEOUT,
            )
            .await;
        assert_eq!(server.requests().len(), 1, "redirect not followed");
        assert_eq!(res.expect("passed through").http_status, 307);
        let guard = crate::safety::test_support::guard();
        let env = guarded_post(&c, &guard).await.expect("passed through");
        assert_eq!(env.http_status, 308);
        assert_eq!(server.requests().len(), 2);
        assert_eq!(server.requests()[1].target, "/v1/accounts/1/orders");
    }

    fn guarded_post<'a>(
        c: &'a HttpClient,
        guard: &'a TradingGuard<'a>,
    ) -> impl std::future::Future<Output = Result<Envelope<Value>, AppError>> + 'a {
        c.send_json(
            Method::POST,
            "/v1/accounts/1/orders",
            Some(json!([])),
            Some(guard),
            GET_TIMEOUT,
        )
    }

    #[tokio::test]
    async fn s12_guarded_request_never_waits_out_a_429_pause() {
        // A read gets 429 with a long Retry-After: every request is paused for 300 s.
        let server = TestServer::start(vec![
            Reply::status(429).with_header("Retry-After", "300"),
            ok(json!([])),
        ])
        .await;
        let c = client(&server);
        let err = c.get_json("/v1/accounts", &[]).await.expect_err("429");
        assert_eq!(err.kind, ErrorKind::RateLimited);

        // A confirmed order now: refused at once, nothing leaves the app.
        let guard = crate::safety::test_support::guard();
        let err = tokio::time::timeout(Duration::from_secs(2), guarded_post(&c, &guard))
            .await
            .expect("refused at once, not after the 300 s pause")
            .expect_err("refused");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(err.message, MSG_SLOW_DOWN);
        assert_eq!(
            server.requests().len(),
            1,
            "only the GET reached the server"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn s12_guarded_request_waits_only_for_normal_spacing_then_prechecks() {
        let server = TestServer::start(vec![]).await;
        // Burst of one: the next token is 125 ms away (within the bound).
        let limiter = Arc::new(RateLimiter::new(8.0, 1.0));
        let c = HttpClient::new(&server.base_url(), key(), limiter.clone()).expect("client");
        limiter.acquire().await;
        let start = tokio::time::Instant::now();
        let checked_at = Arc::new(std::sync::Mutex::new(None));
        let seen = checked_at.clone();
        let check = move || -> Result<(), AppError> {
            *seen.lock().expect("lock") = Some(tokio::time::Instant::now());
            Err(AppError::blocked("Turn on live trading to submit."))
        };
        let guard = crate::safety::test_support::guard_with(&check);
        let err = guarded_post(&c, &guard).await.expect_err("precheck");
        assert_eq!(err.message, "Turn on live trading to submit.");
        let at = checked_at.lock().expect("lock").expect("precheck ran");
        assert!(
            at - start >= Duration::from_millis(124),
            "precheck runs after the limiter wait"
        );
        assert!(server.requests().is_empty(), "nothing sent");
    }

    #[tokio::test]
    async fn guarded_prechecks_block_before_sending() {
        let server = TestServer::start(vec![ok(json!([]))]).await;
        let c = client(&server);
        // The app-wide precheck (session) refuses.
        c.set_guarded_precheck(Arc::new(|| {
            Err(AppError::blocked("Checking your new API key…"))
        }));
        let guard = crate::safety::test_support::guard();
        let err = guarded_post(&c, &guard).await.expect_err("global precheck");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert!(server.requests().is_empty());
        // The app-wide precheck doesn't touch unguarded requests.
        c.get_json("/v1/accounts", &[])
            .await
            .expect("reads still work");
        assert_eq!(server.requests().len(), 1);
    }

    /// SAFETY.md S-15 / §8: real requests (success and error paths) through the app's own
    /// log layer, at TRACE for every crate (reqwest, hyper…): the key never shows up.
    #[tokio::test]
    async fn s15_key_not_in_logs() {
        use tracing_subscriber::Layer as _;
        use tracing_subscriber::layer::SubscriberExt as _;
        const KEY: &str = "fake-s15-key.eyJzdWIiOiJ0ZXN0In0.c2lnbmF0dXJl";

        let buf = crate::logging::test_support::Buf::default();
        let writer = buf.clone();
        let subscriber = tracing_subscriber::registry().with(
            crate::logging::fmt_layer(move || writer.clone())
                .with_ansi(false)
                .with_filter(tracing_subscriber::EnvFilter::new("trace")),
        );
        // current_thread runtime: the server and hyper tasks log on this thread too.
        let dispatch = tracing::Dispatch::new(subscriber);
        // tracing-core caches per-callsite interest globally. With a single registered
        // dispatcher it asks only the *calling thread's* default, so parallel tests (no
        // subscriber) would cache "never" for the client's callsites. A second live
        // dispatcher makes it consult every registered one, including ours.
        let _second = tracing::Dispatch::new(tracing_subscriber::registry());
        let _log = tracing::dispatcher::set_default(&dispatch);

        let server = TestServer::start(vec![
            ok(json!([])),
            Reply::json(
                401,
                json!({ "error": { "code": 401, "message": "bad token" }, "metadata": { "request_id": "rid-401" } }),
            ),
            Reply::status(500),
            Reply::status(500),
            Reply::json(
                400,
                json!({ "error": { "code": 400, "message": "Risk check failed" }, "metadata": { "request_id": "rid-400" } }),
            ),
        ])
        .await;
        let c = HttpClient::new(
            &server.base_url(),
            Arc::new(|| Some(SecretString::from(KEY.to_string()))),
            Arc::new(RateLimiter::default()),
        )
        .expect("client")
        .with_retry_policy(RetryPolicy {
            max_retries: 1,
            base: Duration::from_millis(1),
        });
        c.get_json("/v1/accounts", &[]).await.expect("200");
        let e = c.get_json("/v1/accounts", &[]).await.expect_err("401");
        tracing::warn!(error = ?e, "logged like the app logs errors");
        let e = c.get_json("/v1/accounts", &[]).await.expect_err("500");
        tracing::warn!(error = ?e, "logged like the app logs errors");
        let guard = crate::safety::test_support::guard();
        let env = guarded_post(&c, &guard).await.expect("400 passed through");
        assert_eq!(env.http_status, 400);
        // A transport failure too.
        let down = HttpClient::new(
            "http://127.0.0.1:9",
            Arc::new(|| Some(SecretString::from(KEY.to_string()))),
            Arc::new(RateLimiter::default()),
        )
        .expect("client")
        .with_retry_policy(RetryPolicy {
            max_retries: 0,
            base: Duration::from_millis(1),
        });
        let e = down.get_json("/v1/accounts", &[]).await.expect_err("down");
        tracing::warn!(error = ?e, "logged like the app logs errors");

        // The key really was sent...
        assert_eq!(
            server.requests()[0].header("authorization"),
            Some(format!("Bearer {KEY}"))
        );
        // ...and the log captured these requests, but never the key.
        let out = buf.text();
        assert!(out.contains("401 from ClearStreet"), "{out}");
        assert!(out.contains("5xx from ClearStreet"), "{out}");
        assert!(out.contains("4xx from ClearStreet"), "{out}");
        assert!(!out.contains(KEY), "key in logs:\n{out}");
        assert!(
            !out.contains("c2lnbmF0dXJl"),
            "part of the key in logs:\n{out}"
        );
        assert!(!out.contains(&format!("Bearer {KEY}")), "{out}");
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

    #[tokio::test]
    async fn instruction_post_reads_a_5xx_body_with_rows_once() {
        use crate::safety::test_support::guard;
        let rows = json!([{ "client_instruction_id": "ipi-1", "status": "REJECTED" }]);
        let server = TestServer::start(vec![Reply::json(
            500,
            json!({ "data": rows, "error": { "code": 500, "message": "Internal" }, "metadata": { "request_id": "rid-5" } }),
        )])
        .await;
        let env = client(&server)
            .send_instruction_json(
                "/v1/accounts/19816/positions/instructions",
                Some(json!([])),
                Some(&guard()),
                Duration::from_secs(5),
            )
            .await
            .expect("5xx body passed through");
        assert_eq!(env.http_status, 500);
        assert_eq!(env.data, Some(rows));
        assert_eq!(server.requests().len(), 1, "never retried");
    }

    #[tokio::test]
    async fn instruction_post_5xx_without_rows_is_a_server_error() {
        use crate::safety::test_support::guard;
        for reply in [
            Reply::text(503, "<html>Service Unavailable</html>"),
            Reply::status(502),
            Reply::json(
                500,
                json!({ "error": { "code": 500, "message": "x" }, "metadata": { "request_id": "r" } }),
            ),
        ] {
            let server = TestServer::start(vec![reply]).await;
            let err = client(&server)
                .send_instruction_json(
                    "/v1/accounts/19816/positions/instructions",
                    Some(json!([])),
                    Some(&guard()),
                    Duration::from_secs(5),
                )
                .await
                .expect_err("server");
            assert_eq!(err.kind, ErrorKind::Server);
            assert_eq!(server.requests().len(), 1, "never retried");
        }
    }

    #[tokio::test]
    async fn order_paths_keep_5xx_as_errors_and_cant_use_the_instruction_send() {
        use crate::safety::test_support::guard;
        let rows = json!({ "data": [{ "id": "x" }], "metadata": { "request_id": "r" } });
        let server = TestServer::start(vec![Reply::json(500, rows)]).await;
        let c = client(&server);
        let err = c
            .send_json(
                Method::POST,
                "/v1/accounts/19816/orders",
                Some(json!([])),
                Some(&guard()),
                Duration::from_secs(5),
            )
            .await
            .expect_err("5xx on orders stays an error");
        assert_eq!(err.kind, ErrorKind::Server);
        assert_eq!(server.requests().len(), 1);
        // The instruction-only send refuses every other endpoint before sending.
        for path in [
            "/v1/accounts/19816/orders",
            "/v1/accounts/19816/orders/abc",
            "/v1/accounts/19816/positions/instructions/../../orders",
        ] {
            let err = c
                .send_instruction_json(
                    path,
                    Some(json!([])),
                    Some(&guard()),
                    Duration::from_secs(5),
                )
                .await
                .expect_err(path);
            assert_eq!(err.kind, ErrorKind::Internal, "{path}");
        }
        // And needs a guard.
        let err = c
            .send_instruction_json(
                "/v1/accounts/19816/positions/instructions",
                Some(json!([])),
                None,
                Duration::from_secs(5),
            )
            .await
            .expect_err("no guard");
        assert_eq!(err.kind, ErrorKind::Blocked);
        assert_eq!(server.requests().len(), 1, "nothing more was sent");
    }
}
