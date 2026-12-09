//! The seam between business logic and HTTP (docs/TESTING.md §2). Production code uses
//! `HttpClient`; tests use a fake implementing this trait.

use std::time::Duration;

use async_trait::async_trait;
use reqwest::Method;
use serde_json::Value;

use crate::clearstreet::envelope::Envelope;
use crate::error::AppError;
use crate::safety::TradingGuard;

#[async_trait]
pub trait ClearStreetApi: Send + Sync {
    /// GET with retries (network errors, 5xx). Any non-2xx ends as `Err`.
    async fn get_json(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Envelope<Value>, AppError>;

    /// POST/PATCH/DELETE. **Never retried.** `timeout` is chosen by the caller.
    ///
    /// - `Ok(envelope)` means ClearStreet answered: 2xx, or a 4xx other than 401/403/429
    ///   (400, 404, 409, 422…) with `envelope.error` set and `envelope.http_status` telling
    ///   which. Callers (e.g. the safety module) inspect `error.details` themselves.
    /// - `Err` for 401, 403, 429, 5xx, transport failures and timeouts, and `Blocked` when
    ///   an order-changing request comes without a [`TradingGuard`] (SAFETY.md S-1).
    async fn send_json(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        guard: Option<&TradingGuard<'_>>,
        timeout: Duration,
    ) -> Result<Envelope<Value>, AppError>;
}

/// True for the five order-changing endpoints of SAFETY.md S-1. `POST …/orders/preview`
/// sends nothing and is not included. `path` may carry a query string.
///
/// Errs on the side of "mutation": empty segments (`//`) are ignored, and each segment is
/// percent-decoded and lower-cased before matching. `HttpClient` also runs this on the
/// joined, dot-segment-normalised URL path.
pub fn is_order_mutation(method: &Method, path: &str) -> bool {
    let path = path.split(['?', '#']).next().unwrap_or(path);
    let decoded: Vec<String> = path
        .split('/')
        .filter(|s| !s.is_empty())
        .map(|s| percent_decode(s).to_ascii_lowercase())
        .collect();
    let segs: Vec<&str> = decoded.iter().map(String::as_str).collect();
    match segs.as_slice() {
        ["v1", "accounts", _, "orders"] => *method == Method::POST || *method == Method::DELETE,
        ["v1", "accounts", _, "orders", id] => {
            *id != "preview" && (*method == Method::PATCH || *method == Method::DELETE)
        }
        ["v1", "accounts", _, "positions", "instructions"] => *method == Method::POST,
        _ => false,
    }
}

/// `%XX` → byte; anything malformed is kept as is. Lossy UTF-8 (only used for matching).
fn percent_decode(segment: &str) -> String {
    let bytes = segment.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(h), Some(l)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            // Two hex digits: always < 256.
            out.push((h * 16 + l) as u8);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn s1_detects_every_order_mutation_pattern() {
        assert!(is_order_mutation(
            &Method::POST,
            "/v1/accounts/19816/orders"
        ));
        assert!(is_order_mutation(
            &Method::DELETE,
            "/v1/accounts/19816/orders"
        ));
        assert!(is_order_mutation(
            &Method::DELETE,
            "/v1/accounts/19816/orders?side=BUY"
        ));
        assert!(is_order_mutation(
            &Method::PATCH,
            "/v1/accounts/19816/orders/0195f6c7"
        ));
        assert!(is_order_mutation(
            &Method::DELETE,
            "/v1/accounts/19816/orders/ip-0193"
        ));
        assert!(is_order_mutation(
            &Method::POST,
            "/v1/accounts/19816/positions/instructions"
        ));
    }

    #[test]
    fn s1_disguised_order_paths_still_count() {
        for path in [
            "/v1//accounts/19816/orders",
            "/v1/accounts/19816/%6Frders",
            "/V1/Accounts/19816/ORDERS",
            "v1/accounts/19816/orders/",
            "/v1/accounts/19816/orders#x",
        ] {
            assert!(is_order_mutation(&Method::POST, path), "{path}");
        }
        assert_eq!(percent_decode("%2e%2E%zz%4"), "..%zz%4");
    }

    #[test]
    fn s1_leaves_reads_and_preview_alone() {
        assert!(!is_order_mutation(
            &Method::GET,
            "/v1/accounts/19816/orders"
        ));
        assert!(!is_order_mutation(
            &Method::POST,
            "/v1/accounts/19816/orders/preview"
        ));
        assert!(!is_order_mutation(
            &Method::GET,
            "/v1/accounts/19816/orders/0195f6c7"
        ));
        assert!(!is_order_mutation(&Method::POST, "/v1/watchlists"));
        assert!(!is_order_mutation(&Method::POST, "/v1/omni-ai/threads"));
    }
}
