//! TASKS.md N3-06 mock smoke, headless (TESTING.md §7): Guided mode end to end against
//! the local mock (`pnpm mock`), through the **real** gate and the real HTTP client, with
//! a fake native dialog.
//!
//! - A Guided **practice** buy: `paper_preview` → `paper_submit` (both dialogs raised from
//!   Rust) fills the previewed draft; the mock sees only GETs and no new order.
//! - A Guided **real** buy: `preview_batch` (N-rules from fresh mock reads) →
//!   `submit_batch` (acknowledgment + submit dialogs) sends exactly one `POST …/orders` to
//!   the **mock**, whose body is exactly the previewed JSON.
//! - Blocked in Guided mode with the exact messages, before ClearStreet's preview: a SELL
//!   beyond holdings, an option, an OTC stock and a BUY over the 35 % ceiling.
//!
//! Ignored by default (needs the mock running; the tests share its state, so run them
//! one at a time):
//! `pnpm mock` then `cargo test guided_mock_smoke -- --ignored --test-threads=1`
//! (`INVESTPRO_MOCK_URL` overrides `http://localhost:4011`). Every test refuses to run
//! unless the base URL's host is exactly `localhost` or `127.0.0.1`: never a real host.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::Utc;
use reqwest::Method;
use rust_decimal::Decimal;
use secrecy::SecretString;
use serde_json::{Value, json};

use super::paper_mock_smoke::is_local_mock;
use crate::clearstreet::api::ClearStreetApi;
use crate::clearstreet::client::HttpClient;
use crate::clearstreet::envelope::Envelope;
use crate::clearstreet::models::AccountSubtype;
use crate::clearstreet::rate_limit::RateLimiter;
use crate::clearstreet::read_only::ReadOnlyClient;
use crate::commands::paper::{self as paper_cmd, PaperDeps};
use crate::db::Db;
use crate::error::{AppError, ErrorKind};
use crate::history::TradingCalendar;
use crate::learn::BroadFunds;
use crate::mode::{Mode, Money};
use crate::orders::OrderDraft;
use crate::paper::engine::{PaperEngine, guided_rules};
use crate::safety::TradingGuard;
use crate::safety::dialog::fake::FakeDialog;
use crate::safety::guided::GuidedInputs;
use crate::safety::live::test_support::{MARGIN, live, turn_on};
use crate::safety::preview::{PreviewDeps, PreviewStore, preview_batch};
use crate::safety::submit::{SubmitDeps, submit_batch};

pub(super) const ACCOUNT: i64 = 19816;
const AAPL_ID: &str = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";
const TSLA_CALL_ID: &str = "e5e6e7e8-f5f6-a5a6-b5b6-b7b8b9babcbe";
const TSLA_CALL_OSI: &str = "TSLA  270115C00250000";
/// `mock/seed.mjs` `OTC_INSTRUMENT` (venue `OTCM`).
const OTC_ID: &str = "0c0c0000-0000-4000-8000-00000000000c";

fn mock_url() -> String {
    std::env::var("INVESTPRO_MOCK_URL").unwrap_or_else(|_| "http://localhost:4011".into())
}

/// The base URL, after the guard: refuses (panics) unless the host is exactly local.
pub(super) fn local_base() -> String {
    let base = mock_url();
    assert!(
        is_local_mock(&base),
        "the Guided smoke only runs against a local mock, not {base:?}"
    );
    base
}

/// One recorded request: method, path and body.
pub(super) type Call = (Method, String, Option<Value>);

/// Forwards everything to the real client (pointed at the local mock) and records it.
pub(super) struct Recording {
    inner: HttpClient,
    calls: Mutex<Vec<Call>>,
}

impl Recording {
    pub(super) fn new(base: &str) -> Arc<Self> {
        Arc::new(Self {
            inner: HttpClient::new(
                base,
                Arc::new(|| Some(SecretString::from("mock-key".to_string()))),
                Arc::new(RateLimiter::default()),
            )
            .expect("client"),
            calls: Mutex::new(Vec::new()),
        })
    }

    fn calls(&self) -> Vec<Call> {
        self.calls.lock().expect("lock").clone()
    }

    pub(super) fn non_gets(&self) -> Vec<Call> {
        self.calls()
            .into_iter()
            .filter(|(m, _, _)| *m != Method::GET)
            .collect()
    }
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
            .push((Method::GET, path.to_string(), None));
        self.inner.get_json(path, query).await
    }

    async fn send_json(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        guard: Option<&TradingGuard<'_>>,
        timeout: Duration,
    ) -> Result<Envelope<Value>, AppError> {
        self.calls
            .lock()
            .expect("lock")
            .push((method.clone(), path.to_string(), body.clone()));
        self.inner
            .send_json(method, path, body, guard, timeout)
            .await
    }
}

fn draft(id: &str, inst: (&str, &str), side: &str, qty: &str, limit: &str) -> OrderDraft {
    serde_json::from_value(json!({
        "draftId": id,
        "symbol": inst.0,
        "instrumentId": inst.1,
        "side": side,
        "quantity": qty,
        "orderType": "LIMIT",
        "limitPrice": limit,
        "timeInForce": "DAY",
        "strategy": "SOR",
        "extendedHours": false,
        "source": "guided"
    }))
    .expect("draft")
}

const AAPL: (&str, &str) = ("AAPL", AAPL_ID);

pub(super) async fn mock_reset(http: &reqwest::Client, base: &str) {
    let status = http
        .post(format!("{base}/__mock/reset"))
        .send()
        .await
        .expect("mock reachable: run `pnpm mock` first")
        .status();
    assert!(status.is_success(), "mock reset: {status}");
}

pub(super) async fn mock_orders(http: &reqwest::Client, base: &str) -> Vec<Value> {
    let v: Value = http
        .get(format!("{base}/v1/accounts/{ACCOUNT}/orders"))
        .bearer_auth("mock")
        .send()
        .await
        .expect("mock reachable")
        .json()
        .await
        .expect("json");
    v["data"].as_array().cloned().unwrap_or_default()
}

/// A real-money preview store in Guided mode with its inputs (no accepted plan: the D-N5
/// limits 10 / 35 / 20).
fn guided_store() -> Arc<PreviewStore> {
    let (store, _) = crate::safety::preview::test_support::store();
    store.money_gate().set_mode(Mode::Guided);
    store.set_guided_inputs(GuidedInputs {
        db: Arc::new(Db::open_in_memory().expect("db")),
        broad_funds: Arc::new(BroadFunds::new()),
        calendar: Arc::new(TradingCalendar::default()),
        subtype: Arc::new(|_| Some(AccountSubtype::Margin)),
    });
    store
}

/// (a) A Guided practice buy reaches the "Send 1 practice order?" dialog and places
/// exactly the previewed draft; the mock sees only GETs and gets no order.
#[tokio::test]
#[ignore = "needs the local mock (`pnpm mock`)"]
async fn guided_mock_smoke_practice_buy() {
    let base = local_base();
    let http = reqwest::Client::new();
    mock_reset(&http, &base).await;
    let orders_before = mock_orders(&http, &base).await.len();

    let api = Recording::new(&base);
    let db = Arc::new(Db::open_in_memory().expect("db"));
    let engine = PaperEngine::new(
        db.clone(),
        Arc::new(ReadOnlyClient::new(api.clone())),
        Arc::new(Utc::now),
        guided_rules(),
    );
    engine
        .create_account(Decimal::from(10_000))
        .await
        .expect("practice account");

    // 1 AAPL at 215: marketable at the mock ask (210.14), 2.15 % of 10,000 (no ack).
    let d = draft("p1", AAPL, "BUY", "1", "215");
    let mode = || (Money::Practice, 0u64);
    let res = paper_cmd::preview(&engine, &mode, std::slice::from_ref(&d), None)
        .await
        .expect("practice preview");
    assert_eq!(res.ready_count, 1);
    let guided = res.guided.as_ref().expect("Guided decision");
    assert!(guided.acknowledge.is_none() && guided.cool_off_until.is_none());

    let dialog = Arc::new(FakeDialog::answers([true]));
    let money = || Money::Practice;
    let out = paper_cmd::submit(
        &PaperDeps {
            engine: &engine,
            money: &money,
            dialog: dialog.clone(),
            db,
        },
        &res.token,
    )
    .await
    .expect("practice submit");
    let shown = dialog.shown.lock().expect("lock").clone();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].0, "Send 1 practice order?");
    assert_eq!(out.filled.len(), 1, "{out:?}");
    assert_eq!(out.filled[0].draft, d, "exactly what was previewed");
    assert_eq!(
        out.filled[0].filled_price,
        Some("210.14".parse().expect("px"))
    );

    assert!(
        api.non_gets().is_empty(),
        "practice only reads: {:?}",
        api.non_gets()
    );
    assert_eq!(mock_orders(&http, &base).await.len(), orders_before);
}

/// (b) A Guided real buy against the mock: the acknowledgment and submit dialogs, then
/// exactly one `POST …/orders` to the mock whose body is the previewed JSON.
#[tokio::test]
#[ignore = "needs the local mock (`pnpm mock`)"]
async fn guided_mock_smoke_real_buy_sends_exactly_the_preview() {
    let base = local_base();
    let http = reqwest::Client::new();
    mock_reset(&http, &base).await;
    let orders_before = mock_orders(&http, &base).await;

    let api = Recording::new(&base);
    let store = guided_store();
    let (live, _) = live();
    turn_on(&live).await;

    // 1 AAPL at 200: AAPL is already 25,214.40 of 125,000 (20.2 %), over the 10 % limit
    // → the "Go above your plan's limit?" acknowledgment; far below the 35 % ceiling.
    let d = draft("r1", AAPL, "BUY", "1", "200");
    let res = preview_batch(
        &PreviewDeps {
            api: api.as_ref(),
            store: &store,
            db: None,
        },
        ACCOUNT,
        std::slice::from_ref(&d),
        Utc::now(),
    )
    .await
    .expect("Guided real preview");
    assert_eq!(res.ready_count, 1);
    let guided = res.guided.as_ref().expect("Guided decision");
    assert_eq!(
        guided
            .acknowledge
            .as_ref()
            .map(|a| a.weight_after_pct.as_str()),
        Some("20.3")
    );
    assert!(guided.cool_off_until.is_none());

    // What was previewed (peek at the stored batch without consuming it).
    let stored = store.begin_submit(&res.token, ACCOUNT).expect("stored");
    store.cancel_submit(&res.token);
    let previewed: Vec<Value> = stored
        .ready_orders()
        .iter()
        .map(|o| o.request_json.clone())
        .collect();
    assert_eq!(previewed.len(), 1);
    let client_id = stored.ready_orders()[0].client_order_id.clone();
    let posts_before = api.non_gets().len();

    let dialog = Arc::new(FakeDialog::answers([true, true]));
    let db = Arc::new(Db::open_in_memory().expect("db"));
    let current = || Some(ACCOUNT);
    let track = |_: i64, _: Vec<String>| {};
    let out = submit_batch(
        &SubmitDeps {
            api: api.as_ref(),
            previews: &store,
            live: &live,
            dialog: dialog.clone(),
            db: db.clone(),
            account: MARGIN,
            current_account: &current,
            track_unknown: &track,
        },
        &res.token,
    )
    .await
    .expect("submitted to the mock");
    let titles: Vec<String> = dialog
        .shown
        .lock()
        .expect("lock")
        .iter()
        .map(|s| s.0.clone())
        .collect();
    assert_eq!(
        titles,
        vec!["Go above your plan's limit?", "Send 1 live order?"]
    );
    assert_eq!(out.accepted.len(), 1, "{out:?}");
    assert!(out.rejected.is_empty() && out.unknown.is_empty());

    let sent: Vec<Call> = api.non_gets()[posts_before..].to_vec();
    assert_eq!(
        sent.len(),
        1,
        "exactly one request after the preview: {sent:?}"
    );
    let (method, path, body) = &sent[0];
    assert_eq!(*method, Method::POST);
    assert_eq!(path, &format!("/v1/accounts/{ACCOUNT}/orders"));
    assert_eq!(
        body.as_ref(),
        Some(&Value::Array(previewed)),
        "the previewed JSON"
    );

    let after = mock_orders(&http, &base).await;
    assert_eq!(
        after.len(),
        orders_before.len() + 1,
        "one order at the mock"
    );
    assert!(
        after
            .iter()
            .any(|o| o["client_order_id"].as_str() == Some(client_id.as_str())),
        "the mock stored our client order id"
    );
    let acks: Vec<_> = crate::db::audit_rows(&db)
        .into_iter()
        .filter(|(a, _)| a == "guided_ack")
        .collect();
    assert_eq!(
        acks,
        vec![("guided_ack".to_string(), Some("ok".to_string()))]
    );
}

/// Blocked in Guided mode with the exact messages, before ClearStreet's preview; nothing
/// stored and nothing sent.
#[tokio::test]
#[ignore = "needs the local mock (`pnpm mock`)"]
async fn guided_mock_smoke_blocks_with_the_exact_messages() {
    let base = local_base();
    let http = reqwest::Client::new();
    mock_reset(&http, &base).await;
    let orders_before = mock_orders(&http, &base).await.len();

    let cases = [
        (
            "sell beyond holdings",
            draft("b1", AAPL, "SELL", "121", "200"),
            "Guided mode can't sell more than you own. You own 120 of AAPL.",
        ),
        (
            "option",
            draft("b2", (TSLA_CALL_OSI, TSLA_CALL_ID), "BUY", "1", "5"),
            "Options are view-only in Guided mode.",
        ),
        (
            "OTC",
            draft("b3", ("OTCX", OTC_ID), "BUY", "1", "2.5"),
            "Guided mode doesn't trade over-the-counter stocks.",
        ),
        (
            // (25,214.40 + 100 × 200) ÷ 125,000 = 36.2 %.
            "over the ceiling",
            draft("b4", AAPL, "BUY", "100", "200"),
            "This would make AAPL 36.2% of your portfolio. Guided mode stops at 35%.",
        ),
    ];
    for (name, d, message) in cases {
        let api = Recording::new(&base);
        let store = guided_store();
        let err = preview_batch(
            &PreviewDeps {
                api: api.as_ref(),
                store: &store,
                db: None,
            },
            ACCOUNT,
            std::slice::from_ref(&d),
            Utc::now(),
        )
        .await
        .expect_err(name);
        assert_eq!(
            (err.kind, err.message.as_str()),
            (ErrorKind::Blocked, message),
            "{name}"
        );
        assert!(store.is_empty(), "{name}: no token");
        assert!(
            api.non_gets().is_empty(),
            "{name}: not even ClearStreet's preview: {:?}",
            api.non_gets()
        );
    }
    assert_eq!(mock_orders(&http, &base).await.len(), orders_before);
}
