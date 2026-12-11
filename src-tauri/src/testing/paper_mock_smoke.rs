//! TESTING.md §7.3 mock smoke, headless (N2-03): a full practice buy → sell cycle and a
//! resting limit sell that fills when the mock price rises, run by the real paper engine
//! over the real HTTP client against the local mock (`pnpm mock`). Every request the
//! engine makes is recorded at the API boundary, and the mock's own order books are read
//! before and after: no order endpoint may be called and no mock order may appear.
//!
//! Ignored by default (needs the mock running). Run with:
//! `pnpm mock` then `cargo test paper_mock_smoke -- --ignored`
//! (`INVESTPRO_MOCK_URL` overrides `http://localhost:4011`; tests only, never a real host).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use reqwest::Method;
use rust_decimal::Decimal;
use secrecy::SecretString;
use serde_json::{Value, json};

use crate::clearstreet::api::{ClearStreetApi, is_order_mutation};
use crate::clearstreet::client::HttpClient;
use crate::clearstreet::envelope::Envelope;
use crate::clearstreet::models::MarketDataSnapshot;
use crate::clearstreet::rate_limit::RateLimiter;
use crate::clearstreet::read_only::ReadOnlyClient;
use crate::db::Db;
use crate::error::AppError;
use crate::orders::OrderDraft;
use crate::paper::engine::{PaperEngine, no_guided_rules};
use crate::safety::TradingGuard;

const AAPL_ID: &str = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";
const MOCK_ACCOUNTS: [i64; 2] = [19816, 22070];

fn mock_url() -> String {
    std::env::var("INVESTPRO_MOCK_URL").unwrap_or_else(|_| "http://localhost:4011".into())
}

/// The smoke only runs against a local mock: the URL must parse, be `http`, and its host
/// must be exactly `localhost` or `127.0.0.1` (a prefix check would let
/// `http://localhost.example.com` or `http://127.0.0.1.evil` through).
pub(super) fn is_local_mock(base: &str) -> bool {
    url::Url::parse(base).is_ok_and(|u| {
        u.scheme() == "http" && matches!(u.host_str(), Some("localhost" | "127.0.0.1"))
    })
}

#[test]
fn mock_url_must_be_exactly_a_local_host() {
    for ok in [
        "http://localhost:4011",
        "http://127.0.0.1:4011",
        "http://localhost",
    ] {
        assert!(is_local_mock(ok), "{ok}");
    }
    for bad in [
        "http://localhost.example.com:4011",
        "http://127.0.0.1.nip.io",
        "http://localhost@api.clearstreet.com",
        "https://api.clearstreet.com",
        "http://api-dev.clearstreet.com",
        "localhost:4011",
        "",
    ] {
        assert!(!is_local_mock(bad), "{bad}");
    }
}

/// Records every call; refuses (and records) anything that isn't a GET.
struct Recording {
    inner: HttpClient,
    calls: Mutex<Vec<(Method, String)>>,
}

#[async_trait]
impl ClearStreetApi for Recording {
    async fn get_json(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Envelope<Value>, AppError> {
        self.calls
            .lock()
            .expect("lock")
            .push((Method::GET, path.to_string()));
        self.inner.get_json(path, query).await
    }

    async fn send_json(
        &self,
        method: Method,
        path: &str,
        _body: Option<Value>,
        _guard: Option<&TradingGuard<'_>>,
        _timeout: Duration,
    ) -> Result<Envelope<Value>, AppError> {
        self.calls.lock().expect("lock").push((method, path.into()));
        Err(AppError::blocked("mock smoke: practice must never send"))
    }
}

fn draft(id: &str, side: &str, qty: &str, limit: Option<&str>) -> OrderDraft {
    serde_json::from_value(json!({
        "draftId": id,
        "symbol": "AAPL",
        "side": side,
        "quantity": qty,
        "orderType": if limit.is_some() { "LIMIT" } else { "MARKET" },
        "limitPrice": limit,
        "timeInForce": "GOOD_TILL_CANCEL",
        "strategy": "SOR",
        "extendedHours": false,
        "source": "ticket"
    }))
    .expect("draft")
}

async fn mock_order_count(http: &reqwest::Client, base: &str) -> usize {
    let mut n = 0;
    for id in MOCK_ACCOUNTS {
        let v: Value = http
            .get(format!("{base}/v1/accounts/{id}/orders"))
            .bearer_auth("mock")
            .send()
            .await
            .expect("mock reachable: run `pnpm mock` first")
            .json()
            .await
            .expect("json");
        n += v["data"].as_array().map_or(0, Vec::len);
    }
    n
}

async fn set_mock_price(http: &reqwest::Client, base: &str, price: &str) {
    let status = http
        .post(format!("{base}/__mock/price"))
        .json(&json!({ "symbol": "AAPL", "price": price }))
        .send()
        .await
        .expect("price")
        .status();
    assert!(status.is_success(), "mock price control: {status}");
}

#[tokio::test]
#[ignore = "needs the local mock (`pnpm mock`)"]
async fn paper_mock_smoke_full_cycle_calls_no_order_endpoint() {
    let base = mock_url();
    assert!(
        is_local_mock(&base),
        "the smoke only runs against a local mock"
    );
    let http = reqwest::Client::new();
    let _ = http.post(format!("{base}/__mock/reset")).send().await;
    set_mock_price(&http, &base, "210.12").await;
    let orders_before = mock_order_count(&http, &base).await;

    let api = Arc::new(Recording {
        inner: HttpClient::new(
            &base,
            Arc::new(|| Some(SecretString::from("mock-key".to_string()))),
            Arc::new(RateLimiter::default()),
        )
        .expect("client"),
        calls: Mutex::new(Vec::new()),
    });
    let db = Arc::new(Db::open_in_memory().expect("db"));
    let engine = Arc::new(PaperEngine::new(
        db,
        Arc::new(ReadOnlyClient::new(api.clone())),
        Arc::new(Utc::now),
        no_guided_rules(),
    ));
    engine
        .create_account(Decimal::from(10_000))
        .await
        .expect("account");

    async fn send(engine: &PaperEngine, d: OrderDraft) -> crate::paper::engine::PaperSubmitResult {
        let batch = engine.preview(&[d], None).await.expect("preview");
        engine.begin_submit(&batch.token).expect("begin");
        let batch = engine.consume(&batch.token).expect("consume");
        engine.execute(&batch).await.expect("execute")
    }

    // Buy 4 at market: fills at the mock ask (210.14 at 210.12).
    let out = send(&engine, draft("d1", "BUY", "4", None)).await;
    assert_eq!(out.filled.len(), 1, "{out:?}");
    assert_eq!(
        out.filled[0].filled_price,
        Some("210.14".parse().expect("px"))
    );

    // Sell 2 at market: fills at the bid.
    let out = send(&engine, draft("d2", "SELL", "2", None)).await;
    assert_eq!(
        out.filled[0].filled_price,
        Some("210.10".parse().expect("px"))
    );

    // A limit sell above the bid rests …
    let out = send(&engine, draft("d3", "SELL", "2", Some("215"))).await;
    assert_eq!(out.open.len(), 1, "not marketable: rests");
    // … until the mock price rises so the bid crosses 215 (215.48 bid at 215.50).
    set_mock_price(&http, &base, "215.50").await;
    let snaps: Envelope<Value> = api
        .get_json(
            "/v1/market-data/snapshot",
            &[("instrument_ids", AAPL_ID.to_string())],
        )
        .await
        .expect("snapshot");
    let snaps: Vec<MarketDataSnapshot> =
        serde_json::from_value(snaps.data.expect("data")).expect("snapshots");
    assert!(engine.process_quotes(&snaps).await.expect("poll"), "filled");
    assert!(engine.positions().await.expect("positions").is_empty());
    let account = engine.get_account().await.expect("read").expect("account");
    // 10,000 − 840.56 + 420.20 + 430.96 = 10,010.60
    assert_eq!(account.cash, "10010.60".parse::<Decimal>().expect("cash"));

    let calls = api.calls.lock().expect("lock").clone();
    assert!(!calls.is_empty());
    assert!(
        calls
            .iter()
            .all(|(m, p)| *m == Method::GET && !is_order_mutation(m, p) && !p.contains("/orders")),
        "only GETs, never an order endpoint: {calls:?}"
    );
    assert_eq!(
        mock_order_count(&http, &base).await,
        orders_before,
        "the mock saw no new orders"
    );
    set_mock_price(&http, &base, "210.12").await;
}
