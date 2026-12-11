//! `FakeReads`: ClearStreet for coach tests (docs/TESTING.md §7.1). It serves the spec's
//! example responses by path and panics on anything that isn't a read, so a test that gets
//! an answer has also proved that nothing was sent. [`local_db`] is the matching database.
//!
//! The real account holds AAPL, the practice account holds XLE, and every identifier that
//! must never reach the model appears in [`SECRETS`].

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use reqwest::Method;
use rust_decimal::Decimal;
use serde_json::{Value, json};

use super::fake_api::{ACCOUNT, XLE_ID, fixture, instrument, position};
use crate::clearstreet::api::ClearStreetApi;
use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
use crate::clearstreet::read_only::{ReadOnlyClient, SCREENER_SEARCH_PATH};
use crate::db::{
    self, CloseSource, DailyClose, Db, JournalKind, JournalMoney, JournalOutcome, JournalRow,
};
use crate::error::AppError;
use crate::guided::plan::{self, PlanInput};
use crate::learn::{BroadFundEntry, BroadFundList};
use crate::paper::ledger;
use crate::safety::TradingGuard;

/// AAPL in the spec's research, search and snapshot examples.
pub const APPLE: &str = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";

pub const HOLDER: &str = "Casey Holder";
/// None of these may ever be in a request body.
pub const SECRETS: [&str; 6] = [
    "19816",
    HOLDER,
    "client-order-1",
    "broker-order-1",
    "guided-plan-1",
    "rid-reads",
];

/// `(path, query)` of one GET.
type Read = (String, Vec<(String, String)>);

pub struct FakeReads {
    routes: Mutex<BTreeMap<String, Value>>,
    reads: Mutex<Vec<Read>>,
    searches: Mutex<Vec<Value>>,
}

impl FakeReads {
    pub fn new() -> Arc<Self> {
        let mut apple = position("AAPL", APPLE, "40", true);
        apple["market_value"] = json!("8404.80");
        apple["avg_price"] = json!("150.00");
        apple["instrument_price"] = json!("210.12");
        apple["closing_price"] = json!("205.44");
        apple["unrealized_pnl"] = json!("2404.80");
        let mut quote = fixture("snapshot", "Snapshots")[0].clone();
        let mut xle = quote.clone();
        xle["instrument_id"] = json!(XLE_ID);
        xle["symbol"] = json!("XLE");
        xle["name"] = json!("Energy Select Fund");
        quote["last_trade"]["timestamp"] = json!("2026-12-10T14:59:00Z");
        let mut news = fixture("news", "NewsList");
        news[0]["instruments"][0]["instrument_id"] = json!(APPLE);
        let mut catalog = fixture("screener_catalog", "ScreenerCatalog");
        // The example lists no operators for text, so nothing in it could be filtered.
        catalog["operators_by_value_type"]["STRING"] = json!(["EQUAL", "CONTAINS", "ONE_OF"]);
        let account = format!("/v1/accounts/{ACCOUNT}");
        let company = format!("/v1/instruments/{APPLE}");
        let routes = [
            (format!("{account}/positions"), json!([apple])),
            (
                format!("{account}/balances"),
                fixture("balances", "CashAccountBalances"),
            ),
            (
                format!("{account}/portfolio-history"),
                fixture("portfolio_history", "PortfolioHistoryWithItems"),
            ),
            ("/v1/market-data/snapshot".into(), json!([quote, xle])),
            (company.clone(), instrument("AAPL", APPLE)),
            (
                "/v1/instruments/search".into(),
                fixture("search", "CompanyNameMatch"),
            ),
            (
                format!("{company}/fundamentals"),
                fixture("research_fundamentals", "InstrumentFundamentals"),
            ),
            (
                format!("{company}/analyst-reporting"),
                fixture("research_analysts", "AnalystRatings"),
            ),
            (
                format!("{company}/earnings-transcripts"),
                fixture("research_transcripts", "EarningsTranscripts"),
            ),
            (
                format!("{company}/events"),
                fixture("research_events", "GroupedCorporateEvents"),
            ),
            ("/v1/news".into(), news),
            ("/v1/screener/catalog".into(), catalog),
        ];
        Arc::new(Self {
            routes: Mutex::new(routes.into_iter().collect()),
            reads: Mutex::default(),
            searches: Mutex::default(),
        })
    }

    /// Replaces the `data` served at `path`.
    pub fn set(&self, path: &str, data: Value) {
        self.routes.lock().expect("lock").insert(path.into(), data);
    }

    pub fn reads(&self) -> Vec<Read> {
        self.reads.lock().expect("lock").clone()
    }

    pub fn searches(&self) -> Vec<Value> {
        self.searches.lock().expect("lock").clone()
    }

    pub fn read_only(self: &Arc<Self>) -> ReadOnlyClient {
        ReadOnlyClient::new(self.clone())
    }
}

fn env(data: Value) -> Envelope<Value> {
    Envelope {
        data: Some(data),
        error: None,
        metadata: ResponseMetadata {
            request_id: "rid-reads".into(),
            ..Default::default()
        },
        http_status: 200,
    }
}

#[async_trait]
impl ClearStreetApi for FakeReads {
    async fn get_json(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Envelope<Value>, AppError> {
        let query = query.iter().map(|(k, v)| ((*k).into(), v.clone()));
        self.reads
            .lock()
            .expect("lock")
            .push((path.into(), query.collect()));
        match self.routes.lock().expect("lock").get(path) {
            Some(data) => Ok(env(data.clone())),
            // A message like the real API's, which may name the account.
            None => Err(AppError::api(format!("Nothing at {path} for {HOLDER}."))
                .with_http_status(404)
                .with_request_id("rid-reads")),
        }
    }

    async fn send_json(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        guard: Option<&TradingGuard<'_>>,
        _timeout: Duration,
    ) -> Result<Envelope<Value>, AppError> {
        assert!(
            method == Method::POST && path == SCREENER_SEARCH_PATH && guard.is_none(),
            "the coach tried to send {method} {path}"
        );
        self.searches
            .lock()
            .expect("lock")
            .push(body.expect("a search body"));
        Ok(env(fixture("screener", "TwoResults")))
    }
}

pub fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, 15, 0, 0)
        .single()
        .expect("time")
}

/// XLE counts as a broad fund here, so plan health has a core part.
pub fn funds() -> BroadFundList {
    BroadFundList {
        entries: vec![BroadFundEntry {
            symbol: "XLE".into(),
            instrument_id: Some(XLE_ID.into()),
            name: "Energy Select Fund".into(),
            what_it_is: "many energy companies".into(),
        }],
        complete: true,
    }
}

pub fn journal_row(money: JournalMoney, symbol: &str, id: &str, note: &str) -> JournalRow {
    JournalRow {
        id: uuid::Uuid::now_v7().to_string(),
        money,
        kind: JournalKind::Trade,
        account_id: (money == JournalMoney::Real).then_some(ACCOUNT),
        instrument_id: Some(id.into()),
        symbol: Some(symbol.into()),
        side: Some("BUY".into()),
        reason: Some("long_term_belief".into()),
        reason_note: Some(note.into()),
        note: None,
        facts_json: "[]".into(),
        coach_summary: None,
        price_at_time: Some("190.01".into()),
        quantity: Some("5".into()),
        estimated_amount: Some("954.85".into()),
        plan_version: Some(1),
        client_order_ids: vec!["client-order-1".into()],
        broker_order_ids: vec!["broker-order-1".into()],
        outcome: Some(JournalOutcome::Filled),
        outcome_note: None,
        created_at: now() - chrono::Duration::days(2),
        updated_at: now(),
        reason_tag: None,
    }
}

/// An accepted plan, a profile, a practice account holding 100 XLE, one journal entry for
/// each kind of money, and a few recorded closes of AAPL.
pub fn local_db() -> Arc<Db> {
    let db = Db::open_in_memory().expect("db");
    let before = now() - chrono::Duration::days(30);
    let profile = json!({
        "goals": ["retirement"], "horizonYears": 15, "experience": "some",
        "drop20Reaction": "hold", "riskAnswers": { "priority": "balance" }, "hasEmergencyFund": true,
        "hasHighInterestDebt": false,
    });
    let profile = serde_json::from_value(profile).expect("profile");
    let input: PlanInput = PlanInput {
        summary: format!("{HOLDER} invests slowly from account 19816."),
        ..plan::template_for(&profile, 5)
    };
    let draft = plan::save_draft(&db, &input, before).expect("draft");
    plan::accept(&db, draft.version, &draft.created_at, before).expect("accept");
    plan::save_profile(&db, &profile, before).expect("profile");
    let closes: Vec<DailyClose> = (1..=20)
        .map(|n| DailyClose {
            instrument_id: APPLE.into(),
            date: (now() - chrono::Duration::days(n)).date_naive(),
            close: Decimal::from(200 - n),
            source: CloseSource::PreviousClose,
            recorded_at: now(),
        })
        .collect();
    db::upsert_daily_closes(&db, &closes).expect("closes");

    ledger::create_account(&db, Decimal::from(50_000), before).expect("account");
    let order = ledger::NewPaperOrder {
        draft_json: "{}".into(),
        instrument_id: XLE_ID.into(),
        symbol: "XLE".into(),
        side: ledger::PaperSide::Buy,
        quantity: Decimal::from(100),
        order_type: ledger::PaperOrderType::Market,
        limit_price: None,
        time_in_force: ledger::PaperTimeInForce::Day,
        guided_plan_id: None,
    };
    let order = ledger::place_order(&db, &order, before).expect("order");
    ledger::fill_order(&db, &order.id, Decimal::from(90), before).expect("fill");

    let real = format!("Real note by {HOLDER}, account 19816.");
    for row in [
        journal_row(JournalMoney::Real, "AAPL", APPLE, &real),
        journal_row(JournalMoney::Practice, "XLE", XLE_ID, "Practice note."),
    ] {
        db::insert_journal_entry(&db, &row).expect("journal");
    }
    Arc::new(db)
}
