//! The read-only view of ClearStreet (SAFETY.md C-3, N-9; TESTING.md §7.1).
//!
//! [`ReadOnlyApi`] is the only API the practice engine (`paper/`) and, later, the coach
//! tools get. It has exactly two methods: [`ReadOnlyApi::get_json`] and
//! [`ReadOnlyApi::screener_search`] (`POST /v1/screener`, which only reads). There is no
//! method that takes a method, a path to write to, or a `TradingGuard`, so nothing holding
//! a `&dyn ReadOnlyApi` can send, cancel, replace or instruct.
//!
//! [`ReadOnlyClient`] wraps any [`ClearStreetApi`] (the real `HttpClient` or the test
//! fake) and keeps it private: there is no accessor back to the full client.

use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::Method;
use serde_json::Value;

use crate::clearstreet::api::ClearStreetApi;
use crate::clearstreet::envelope::Envelope;
use crate::error::AppError;

/// The screener search path: the only non-GET request a [`ReadOnlyApi`] makes.
pub const SCREENER_SEARCH_PATH: &str = "/v1/screener";

/// Timeout for [`ReadOnlyApi::screener_search`] (same as `commands/screeners.rs`).
pub const SCREENER_SEARCH_TIMEOUT: Duration = Duration::from_secs(15);

/// Reads only. See the module docs.
#[async_trait]
pub trait ReadOnlyApi: Send + Sync {
    /// GET with retries, exactly like [`ClearStreetApi::get_json`].
    async fn get_json(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Envelope<Value>, AppError>;

    /// `POST /v1/screener` (a search; it changes nothing). The path is fixed: callers
    /// choose only the body.
    async fn screener_search(&self, body: Value) -> Result<Envelope<Value>, AppError>;
}

/// [`ReadOnlyApi`] over a full client. The wrapped client is private and never handed
/// back out.
pub struct ReadOnlyClient {
    inner: Arc<dyn ClearStreetApi>,
}

impl ReadOnlyClient {
    pub fn new(inner: Arc<dyn ClearStreetApi>) -> Self {
        Self { inner }
    }
}

#[async_trait]
impl ReadOnlyApi for ReadOnlyClient {
    async fn get_json(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Envelope<Value>, AppError> {
        self.inner.get_json(path, query).await
    }

    async fn screener_search(&self, body: Value) -> Result<Envelope<Value>, AppError> {
        // No guard: a screener search is not an order mutation (S-1), so the client sends
        // it unguarded; an order path could never get here because the path is fixed.
        self.inner
            .send_json(
                Method::POST,
                SCREENER_SEARCH_PATH,
                Some(body),
                None,
                SCREENER_SEARCH_TIMEOUT,
            )
            .await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use serde_json::json;

    use super::*;
    use crate::clearstreet::envelope::ResponseMetadata;
    use crate::safety::TradingGuard;

    /// `(method, path, body, guarded)`.
    type Call = (Method, String, Option<Value>, bool);

    /// Records every call; answers each with an empty envelope.
    #[derive(Default)]
    struct Recorder {
        calls: Mutex<Vec<Call>>,
    }

    fn ok() -> Envelope<Value> {
        Envelope {
            data: Some(json!([])),
            error: None,
            metadata: ResponseMetadata::default(),
            http_status: 200,
        }
    }

    #[async_trait]
    impl ClearStreetApi for Recorder {
        async fn get_json(
            &self,
            path: &str,
            _query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            self.calls
                .lock()
                .expect("lock")
                .push((Method::GET, path.into(), None, false));
            Ok(ok())
        }

        async fn send_json(
            &self,
            method: Method,
            path: &str,
            body: Option<Value>,
            guard: Option<&TradingGuard<'_>>,
            _timeout: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            self.calls
                .lock()
                .expect("lock")
                .push((method, path.into(), body, guard.is_some()));
            Ok(ok())
        }
    }

    #[tokio::test]
    async fn read_only_forwards_gets_and_the_screener_search_only() {
        let rec = Arc::new(Recorder::default());
        let ro = ReadOnlyClient::new(rec.clone());
        ro.get_json(
            "/v1/market-data/snapshot",
            &[("instrument_ids", "a".into())],
        )
        .await
        .expect("get");
        ro.screener_search(json!({ "filters": [] }))
            .await
            .expect("search");
        let calls = rec.calls.lock().expect("lock").clone();
        assert_eq!(
            calls,
            vec![
                (
                    Method::GET,
                    "/v1/market-data/snapshot".to_string(),
                    None,
                    false
                ),
                (
                    Method::POST,
                    SCREENER_SEARCH_PATH.to_string(),
                    Some(json!({ "filters": [] })),
                    false
                ),
            ]
        );
    }
}
