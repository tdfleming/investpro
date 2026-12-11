use async_trait::async_trait;
use rust_decimal::Decimal;
use rust_decimal_macros::dec;
use serde_json::json;
use tokio::sync::Semaphore;

use super::*;
use crate::coach::api::{CoachEffort, CoachModel, MSG_UNAVAILABLE, MessagesRequest};
use crate::coach::key::test_support::MemStore;
use crate::db;
use crate::keystore::KeyBackend;
use crate::testing::fake_anthropic::{BAD_KEY, FakeAnthropic, Reply};

const KEY: &str = "sk-ant-api03-TESTONLY_gate-123";
const SECOND: Duration = Duration::from_secs(1);

fn clock() -> LocalClock {
    let now = DateTime::parse_from_rfc3339("2026-12-10T12:00:00-05:00").expect("time");
    Arc::new(move || now)
}

/// A gate over `api`; `ready` means consented and with a key.
fn gate(api: Arc<dyn AnthropicApi>, ready: bool) -> (Arc<CoachGate>, Arc<Db>) {
    let db = Arc::new(Db::open_in_memory().expect("db"));
    let store = Arc::new(MemStore::default());
    if ready {
        ConsentRecord::accepted(Utc::now())
            .save(&db)
            .expect("consent");
        *store.saved.lock().expect("lock") = Some(KEY.to_owned().into());
    }
    let key = Arc::new(CoachKey::new(KeyBackend::Store(Box::new(store))));
    (CoachGate::load(db.clone(), api, key, clock()), db)
}

fn fake(replies: impl IntoIterator<Item = Reply>) -> Arc<FakeAnthropic> {
    Arc::new(FakeAnthropic::new().script(replies))
}

fn body_of(model: CoachModel, max_tokens: u32, text: &str) -> Value {
    MessagesRequest {
        model,
        max_tokens,
        effort: CoachEffort::Low,
        system: vec![],
        tools: vec![],
        messages: vec![json!({ "role": "user", "content": text })],
        format: None,
    }
    .body()
}

fn body() -> Value {
    body_of(CoachModel::Opus, 16_000, "What is an ETF?")
}

async fn ask(gate: &Arc<CoachGate>) -> Result<MessagesResponse, AppError> {
    gate.messages(CoachRoute::Ask, body(), SECOND).await
}

async fn set_cap(gate: &Arc<CoachGate>, cap: &str) {
    let patch = serde_json::from_value(json!({ "monthlyCap": cap })).expect("patch");
    gate.update_settings(patch).await.expect("cap");
}

fn cap_message(cap: &str) -> String {
    format!("You've reached this month's coach limit of ${cap}. Change it in Settings.")
}

/// `(stop_reason, cost, input, output, fallback)` of every row, oldest first.
fn rows(db: &Db) -> Vec<(String, Decimal, i64, i64, bool)> {
    db.with_transaction(|tx| {
        let mut stmt = tx.prepare(
            "SELECT stop_reason, cost_usd, input_tokens, output_tokens, fallback
               FROM coach_usage ORDER BY id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get(0)?,
                r.get::<_, String>(1)?.parse().expect("decimal"),
                r.get(2)?,
                r.get(3)?,
                r.get(4)?,
            ))
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    })
    .expect("rows")
}

/// Every request waits until the test lets one through, then costs what `usage` says.
struct SlowApi {
    started: Semaphore,
    finish: Semaphore,
    output_tokens: u64,
}

impl SlowApi {
    fn new(output_tokens: u64) -> Arc<Self> {
        Arc::new(Self {
            started: Semaphore::new(0),
            finish: Semaphore::new(0),
            output_tokens,
        })
    }

    async fn wait_started(&self, n: u32) {
        let all = self.started.acquire_many(n);
        tokio::time::timeout(Duration::from_secs(10), all)
            .await
            .expect("requests started")
            .expect("open")
            .forget();
    }

    async fn answer(&self) -> Result<MessagesResponse, CoachError> {
        self.started.add_permits(1);
        self.finish.acquire().await.expect("open").forget();
        Ok(serde_json::from_value(json!({
            "model": "claude-opus-5-5", "content": [], "stop_reason": "end_turn",
            "usage": { "input_tokens": 0, "output_tokens": self.output_tokens }
        }))
        .expect("response"))
    }
}

#[async_trait]
impl AnthropicApi for SlowApi {
    async fn messages(&self, _: Value, _: Duration) -> Result<MessagesResponse, CoachError> {
        self.answer().await
    }
    async fn messages_stream(
        &self,
        _: Value,
        _: mpsc::Sender<StreamEvent>,
    ) -> Result<MessagesResponse, CoachError> {
        self.answer().await
    }
    async fn count_tokens(&self, _: Value) -> Result<u64, CoachError> {
        self.answer().await.map(|_| 1)
    }
    async fn validate_key(&self, _: &SecretString) -> Result<(), CoachError> {
        self.answer().await.map(|_| ())
    }
}

#[tokio::test]
async fn c10_no_request_before_consent() {
    let api = fake([Reply::text("Hi")]);
    let (gate, db) = gate(api.clone(), false);
    let long = body_of(CoachModel::Opus, 1000, &"x".repeat(30_000));

    // No consent: not even the key check or the token count goes out.
    let err = ask(&gate).await.expect_err("no consent");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Blocked, MSG_COACH_OFF)
    );
    gate.messages(CoachRoute::Ask, long.clone(), SECOND)
        .await
        .expect_err("no consent");
    let (tx, _rx) = mpsc::channel(8);
    gate.messages_stream(CoachRoute::Ask, body(), tx)
        .await
        .expect_err("no consent");
    let err = gate
        .set_key(KEY.to_owned().into(), None)
        .await
        .expect_err("no consent");
    assert_eq!(err.message, MSG_CONSENT_FIRST);
    assert_eq!(api.requests(), 0);

    // Consent but no key.
    let status = gate.accept_consent(CONSENT_VERSION).await.expect("accept");
    assert!(!status.enabled && !status.key_set);
    ask(&gate).await.expect_err("no key");
    gate.messages(CoachRoute::Ask, long, SECOND)
        .await
        .expect_err("no key");
    assert_eq!(api.requests(), 0);
    assert!(rows(&db).is_empty());

    let status = gate
        .set_key(KEY.to_owned().into(), None)
        .await
        .expect("key");
    assert!(status.enabled);
    ask(&gate).await.expect("now it works");
    assert_eq!(api.requests(), 2);
}

#[tokio::test]
async fn c10_reconsent_after_version_change() {
    let api = fake([Reply::text("Hi")]);
    let (first, db) = gate(api.clone(), true);
    assert!(first.status().await.expect("status").enabled);

    // The user accepted the text before it named trades (N5).
    db::kv_set(
        &db,
        "coach_consent",
        r#"{"version":1,"acceptedAt":"2026-01-01T00:00:00.000Z"}"#,
    )
    .expect("kv");
    let gate = CoachGate::load(db.clone(), api.clone(), first.key.clone(), clock());
    let status = gate.status().await.expect("status");
    assert!(!status.enabled && status.key_set && !status.opted_out);
    assert_eq!(
        (status.consented_version, status.current_consent_version),
        (Some(1), CONSENT_VERSION)
    );
    assert_eq!(
        ask(&gate).await.expect_err("old consent").message,
        MSG_COACH_OFF
    );
    assert_eq!(api.requests(), 0);

    let err = gate.accept_consent(1).await.expect_err("old version");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Validation, MSG_CONSENT_CHANGED)
    );
    assert!(
        gate.accept_consent(CONSENT_VERSION)
            .await
            .expect("accepted")
            .enabled
    );
    ask(&gate).await.expect("works");
}

#[tokio::test]
async fn c10_cap_blocks_before_sending() {
    // 49,000 output tokens = $0.98.
    let api = fake([Reply::usage(0, 49_000, 0, 0), Reply::text("cheap")]);
    let (gate, db) = gate(api.clone(), true);
    set_cap(&gate, "1.00").await;
    ask(&gate).await.expect("first");
    let status = gate.status().await.expect("status");
    assert_eq!((status.spent.as_str(), status.cap_reached), ("0.98", false));

    // $0.02 left: the worst case of the next one doesn't fit, so nothing is sent.
    let err = ask(&gate).await.expect_err("over the cap");
    assert_eq!(err.kind, ErrorKind::Blocked);
    assert_eq!(err.message, cap_message("1.00"));
    assert_eq!(api.requests(), 1);
    assert_eq!(rows(&db).len(), 1, "a refused request leaves no row");

    // A small Haiku request still fits; a higher cap lets the big one through again.
    let small = body_of(CoachModel::Haiku, 2000, "What is an ETF?");
    gate.messages(CoachRoute::ExplainTerm, small, SECOND)
        .await
        .expect("fits");
    set_cap(&gate, "10").await;
    gate.preflight(CoachRoute::Ask, &body())
        .await
        .expect("fits now");
}

/// Twenty requests at once near the cap: only as many start as fit at their worst case.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn c10_parallel_requests_cannot_pass_the_cap() {
    // Each really uses all of its `max_tokens`.
    let api = SlowApi::new(16_000);
    let (gate, db) = gate(api.clone(), true);
    set_cap(&gate, "2.00").await;
    let tasks: Vec<_> = (0..20)
        .map(|_| {
            let gate = gate.clone();
            tokio::spawn(async move { ask(&gate).await })
        })
        .collect();
    // Worst case each: $0.40 output + input at cache-write prices, so 4 fit in $2.00.
    api.wait_started(4).await;
    api.finish.add_permits(20);
    let mut sent = 0;
    for task in tasks {
        match task.await.expect("task") {
            Ok(_) => sent += 1,
            Err(e) => assert_eq!(e.message, cap_message("2.00")),
        }
    }
    let spent: Decimal = rows(&db).iter().map(|r| r.1).sum();
    assert_eq!(rows(&db).len(), sent);
    assert!(sent >= 4, "{sent} requests");
    assert!(spent <= dec!(2.00), "spent {spent}");
    assert!(rows(&db).iter().all(|r| r.0 == "end_turn"));
}

#[tokio::test]
async fn c10_opt_out_stops_requests() {
    let api = SlowApi::new(1);
    let (gate, db) = gate(api.clone(), true);
    assert_eq!(gate.revocations(), 0);
    let running = [
        tokio::spawn({
            let gate = gate.clone();
            async move { ask(&gate).await }
        }),
        tokio::spawn({
            let gate = gate.clone();
            async move {
                let (tx, _rx) = mpsc::channel(8);
                gate.messages_stream(CoachRoute::Ask, body(), tx).await
            }
        }),
        // Still counting its tokens.
        tokio::spawn({
            let gate = gate.clone();
            let long = body_of(CoachModel::Opus, 1000, &"x".repeat(30_000));
            async move { gate.messages(CoachRoute::Ask, long, SECOND).await }
        }),
    ];
    api.wait_started(3).await;

    let status = gate.opt_out().await.expect("opt out");
    assert!(status.opted_out && !status.enabled && status.key_set);
    assert_eq!(status.consented_version, None);
    for task in running {
        let err = tokio::time::timeout(SECOND, task)
            .await
            .expect("stopped at once")
            .expect("task")
            .expect_err("stopped");
        assert_eq!(err.kind, ErrorKind::CancelledByUser);
    }
    assert_eq!(gate.revocations(), 1);

    // The two that were sent keep their reserved amount; the third never was.
    let stopped: Vec<_> = rows(&db).into_iter().map(|r| r.0).collect();
    assert_eq!(stopped, ["cancelled", "cancelled"]);
    assert_eq!(
        ask(&gate).await.expect_err("opted out").message,
        MSG_COACH_OFF
    );
    // Kept after a restart, until the user accepts again.
    let gate = CoachGate::load(db.clone(), api.clone(), gate.key.clone(), clock());
    assert!(gate.status().await.expect("status").opted_out);
    assert!(
        gate.accept_consent(crate::coach::consent::CONSENT_VERSION)
            .await
            .expect("accept")
            .enabled
    );
}

#[tokio::test]
async fn c10_timeout_shows_unavailable_and_never_blocks_trading() {
    let (timed_out, db) = gate(fake([Reply::timeout()]), true);
    let err = ask(&timed_out).await.expect_err("timeout");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Network, MSG_UNAVAILABLE)
    );
    // It may have been billed: the reserved amount is counted.
    assert_eq!(rows(&db)[0].0, "timeout");
    assert!(rows(&db)[0].1 > dec!(0.4));

    // While a coach request hangs, the audit row an order needs is written at once.
    let api = SlowApi::new(1);
    let (gate, db) = gate(api.clone(), true);
    let hanging = tokio::spawn({
        let gate = gate.clone();
        async move { ask(&gate).await }
    });
    api.wait_started(1).await;
    let write = tokio::task::spawn_blocking(move || {
        db::audit(
            &db,
            &db::AuditEntry {
                at: Utc::now(),
                account_id: Some(1),
                action: db::AuditAction::SubmitStarted,
                token: None,
                client_ids: vec![],
                summary: None,
            },
        )
    });
    tokio::time::timeout(SECOND, write)
        .await
        .expect("not blocked")
        .expect("task")
        .expect("audit row");
    assert!(!hanging.is_finished());
    hanging.abort();
}

/// Refused, cut-off and fallback answers are counted from their usage; failures that
/// aren't billed leave no row.
#[tokio::test]
async fn c10_usage_is_recorded_for_every_kind_of_result() {
    let (gate, db) = gate(
        fake([
            Reply::refusal("cyber"),
            Reply::max_tokens("partial"),
            Reply::fallback("claude-opus-4-8", "Hi"),
            Reply::usage(1000, 100, 2000, 3000),
            Reply::status(529),
            Reply::status(401),
        ]),
        true,
    );
    for finishes in [false, false, true, true] {
        let response = ask(&gate).await.expect("response");
        assert_eq!(response.finish("ask").is_ok(), finishes);
    }
    let err = ask(&gate).await.expect_err("529");
    assert_eq!(err.message, MSG_UNAVAILABLE);
    ask(&gate).await.expect_err("401");
    let row = |stop: &str, cost, input, output, fallback| {
        (stop.to_owned(), cost, input, output, fallback)
    };
    assert_eq!(
        rows(&db),
        [
            row("refusal", dec!(0.0008), 100, 20, false),
            row("max_tokens", dec!(0.0008), 100, 20, false),
            row("end_turn", dec!(0.0014), 200, 20, true),
            row("end_turn", dec!(0.0166), 1000, 100, false),
        ]
    );
    let usage = gate.usage(None).await.expect("usage");
    assert_eq!(
        serde_json::to_value(&usage).expect("json"),
        json!({
            "month": "2026-12", "spent": "0.02", "cap": "10.00", "requests": 4,
            "byRoute": [{ "route": "ask", "requests": 4, "spent": "0.02" }]
        })
    );
    let empty = gate.usage(Some("2026-11".into())).await.expect("usage");
    assert_eq!((empty.requests, empty.spent.as_str()), (0, "0.00"));
    let err = gate.usage(Some("2026-13".into())).await.expect_err("month");
    assert_eq!(err.details.expect("details")["month"], MSG_BAD_MONTH);
}

/// A request whose task is dropped, and one cut short by the app stopping, stay counted.
#[tokio::test]
async fn c10_dropped_and_interrupted_requests_keep_their_reservation() {
    let api = SlowApi::new(1);
    let (gate, db) = gate(api.clone(), true);
    let task = tokio::spawn({
        let gate = gate.clone();
        async move { ask(&gate).await }
    });
    api.wait_started(1).await;
    // Running: counts towards the cap, not shown as spent yet.
    let reserved = rows(&db)[0].1;
    assert_eq!(rows(&db)[0].0, "reserved");
    assert_eq!(gate.status().await.expect("status").spent, "0.00");
    task.abort();
    let _ = task.await;
    for _ in 0..200 {
        if rows(&db)[0].0 != "reserved" {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(
        (rows(&db)[0].0.as_str(), rows(&db)[0].1),
        ("unsettled", reserved)
    );

    let permit = gate
        .preflight(CoachRoute::Ask, &body())
        .await
        .expect("permit");
    // "Restart" while it runs: the row shows in the meter, and a late result still fits.
    let restarted = CoachGate::load(db.clone(), api, gate.key.clone(), clock());
    let spent = restarted.status().await.expect("status").spent;
    assert_eq!(spent, spend::cents_up(reserved + reserved));
    permit
        .settle(&Ok(serde_json::from_value(json!({
            "model": "claude-opus-5-5", "content": [], "stop_reason": "end_turn",
            "usage": { "input_tokens": 1000 }
        }))
        .expect("response")))
        .await;
    assert_eq!(
        (rows(&db)[1].0.as_str(), rows(&db)[1].1),
        ("end_turn", dec!(0.004))
    );
}

/// Over 20,000 characters the API counts the tokens; the answer sets the reservation.
#[tokio::test]
async fn c10_large_bodies_are_counted_by_the_api_first() {
    let api = fake([]);
    let (gate, db) = gate(api.clone(), true);
    let long = body_of(CoachModel::Haiku, 1000, &"x".repeat(40_000));
    let counted = api.count_tokens(long.clone()).await.expect("count");
    let _permit = gate
        .preflight(CoachRoute::Ask, &long)
        .await
        .expect("permit");
    assert_eq!(api.requests(), 2);
    assert_eq!(
        rows(&db)[0].1,
        spend::worst_case(&long, spend::pad_counted_tokens(counted)).expect("cost")
    );
    assert!(api.calls().is_empty());
}

/// Only the current month counts towards the cap.
#[tokio::test]
async fn c10_the_cap_is_per_local_month() {
    let (gate, db) = gate(fake([]), true);
    set_cap(&gate, "1").await;
    db.execute_batch_for_test(
        "INSERT INTO coach_usage (at, month, route, model, input_tokens, output_tokens,
           cost_usd, stop_reason)
         VALUES ('x', '2026-11', 'ask', 'm', 1, 1, '5', 'end_turn')",
    )
    .expect("row");
    gate.preflight(CoachRoute::Ask, &body())
        .await
        .expect("last month doesn't count");

    // A row that can't be read refuses requests instead of counting as nothing.
    db.execute_batch_for_test("UPDATE coach_usage SET cost_usd = 'lots', month = '2026-12'")
        .expect("row");
    gate.preflight(CoachRoute::Ask, &body())
        .await
        .err()
        .expect("unreadable");
}

#[tokio::test]
async fn c1_set_key_validates_with_models_list_and_never_echoes() {
    let api = fake([]);
    let (gate, _db) = gate(api.clone(), false);
    gate.accept_consent(crate::coach::consent::CONSENT_VERSION)
        .await
        .expect("consent");

    let err = gate
        .set_key("  ".to_owned().into(), None)
        .await
        .expect_err("empty");
    assert_eq!(err.details.expect("details")["key"], MSG_KEY_EMPTY);
    assert_eq!(api.requests(), 0);

    let status = gate
        .set_key(format!(" {KEY}\n").into(), None)
        .await
        .expect("accepted");
    assert!(status.key_set && status.enabled);
    assert!(api.calls().is_empty(), "only the free key check is sent");
    assert_eq!(api.requests(), 1);

    // A rejected key isn't saved or used; the old one stays.
    let err = gate
        .set_key(BAD_KEY.to_owned().into(), None)
        .await
        .expect_err("rejected");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Validation, "That Anthropic key was rejected.")
    );
    let supplier = gate.key.supplier();
    assert_eq!(supplier().expect("key").expose_secret(), KEY);
}

/// An opt-out or key removal during the check wins: the new key isn't saved.
#[tokio::test]
async fn c1_a_key_removed_while_being_checked_is_not_saved() {
    let api = SlowApi::new(1);
    let (gate, _db) = gate(api.clone(), true);
    let task = tokio::spawn({
        let gate = gate.clone();
        async move { gate.set_key("sk-ant-new".to_owned().into(), None).await }
    });
    api.wait_started(1).await;
    assert!(!gate.forget_key().await.expect("removed").key_set);
    let err = task.await.expect("task").expect_err("not saved");
    assert_eq!(err.kind, ErrorKind::CancelledByUser);
    assert!(!gate.key.is_set());
}

/// Nothing could be sent afterwards, so the prompt isn't sent to be counted either.
#[tokio::test]
async fn c10_no_token_count_once_the_cap_is_reached() {
    let long = body_of(CoachModel::Haiku, 1000, &"x".repeat(30_000));
    let api = fake([Reply::usage(0, 50_000, 0, 0), Reply::text("ok")]);
    let (gate, db) = gate(api.clone(), true);
    ask(&gate).await.expect("spends $1.00");
    set_cap(&gate, "1.00").await;
    let sent = api.requests();
    let err = gate
        .messages(CoachRoute::Ask, long.clone(), SECOND)
        .await
        .expect_err("at the cap");
    assert_eq!(
        (err.kind, err.message),
        (ErrorKind::Blocked, cap_message("1.00"))
    );
    assert_eq!(api.requests(), sent, "not even count_tokens");
    assert_eq!(rows(&db).len(), 1);

    // Reservations of running requests count too.
    set_cap(&gate, "1.60").await;
    let slow_api = SlowApi::new(1);
    let slow = CoachGate::load(db.clone(), slow_api, gate.key.clone(), clock());
    let permit = slow
        .preflight(CoachRoute::Ask, &body_of(CoachModel::Opus, 20_000, "x"))
        .await
        .expect("fits: $1.00 + $0.50");
    set_cap(&slow, "1.50").await;
    let err = tokio::time::timeout(SECOND, slow.preflight(CoachRoute::Ask, &long))
        .await
        .expect("refused without waiting for a count");
    assert_eq!(err.err().expect("full").message, cap_message("1.50"));
    drop(permit);
}

/// The choice couldn't be saved: the coach is off for this run all the same, and the user
/// reads that a restart may undo it.
#[tokio::test]
async fn c10_an_opt_out_that_cant_be_saved_still_holds_for_this_run() {
    let api = fake([Reply::text("Hi")]);
    let (gate, db) = gate(api.clone(), true);
    db.execute_batch_for_test(
        "CREATE TRIGGER no_save BEFORE INSERT ON kv BEGIN SELECT RAISE(ABORT, 'disk full'); END;
         CREATE TRIGGER no_save2 BEFORE UPDATE ON kv BEGIN SELECT RAISE(ABORT, 'disk full'); END;",
    )
    .expect("trigger");
    let err = gate.opt_out().await.expect_err("not saved");
    assert_eq!(err.message, MSG_OFF_NOT_SAVED);
    assert!(err.message.contains("It may be on again after a restart."));
    let status = gate.status().await.expect("status");
    assert!(!status.enabled && status.opted_out);
    assert_eq!(ask(&gate).await.expect_err("off").message, MSG_COACH_OFF);
    assert_eq!(api.requests(), 0);
}

#[tokio::test]
async fn c1_a_key_that_cant_be_deleted_is_not_used_again_in_this_run() {
    let api = fake([Reply::text("Hi")]);
    let db = Arc::new(Db::open_in_memory().expect("db"));
    ConsentRecord::accepted(Utc::now())
        .save(&db)
        .expect("consent");
    let store = Arc::new(MemStore::default());
    *store.saved.lock().expect("lock") = Some(KEY.to_owned().into());
    let key = Arc::new(CoachKey::new(KeyBackend::Store(Box::new(store.clone()))));
    let gate = CoachGate::load(db, api.clone(), key, clock());
    store.fail.store(true, std::sync::atomic::Ordering::SeqCst);

    let err = gate.forget_key().await.expect_err("not deleted");
    assert_eq!(err.message, MSG_KEY_NOT_DELETED);
    assert!(err.message.contains("It may be on again after a restart."));
    let status = gate.status().await.expect("status");
    assert!(!status.enabled && !status.key_set);
    assert_eq!(ask(&gate).await.expect_err("off").message, MSG_COACH_OFF);
    assert_eq!(api.requests(), 0);
}
