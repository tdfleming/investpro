//! The monthly review and the thesis revisit over the real service (TASKS.md N6-02). Their
//! golden scenarios are in `testing/coach_eval.rs`.

use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde_json::{Value, json};

use super::*;
use crate::coach::chat::ResponseStatus;
use crate::coach::routes::thesis_revisit::MSG_NO_REASON;
use crate::db::{JournalMoney, JournalRow};
use crate::error::ErrorKind;
use crate::testing::coach_app::{CoachApp, Held, OTHER_ACCOUNT};
use crate::testing::fake_anthropic::{FakeAnthropic, Reply};
use crate::testing::fake_api::{ACCOUNT, XLE_ID};
use crate::testing::fake_reads::{APPLE, HOLDER, SECRETS, journal_row};

const REMOVED: &str = "[Removed: the coach doesn't give buy or sell instructions.]";

fn fake(replies: impl IntoIterator<Item = Reply>) -> Arc<FakeAnthropic> {
    Arc::new(FakeAnthropic::new().script(replies))
}

fn at(text: &str) -> DateTime<Utc> {
    text.parse().expect("time")
}

/// A sell of AAPL at `price` on `when`, with the user's note.
fn sell(money: JournalMoney, when: &str, price: &str, note: &str) -> JournalRow {
    JournalRow {
        side: Some("SELL".into()),
        reason: Some("need_cash".into()),
        price_at_time: Some(price.into()),
        created_at: at(when),
        ..journal_row(money, "AAPL", APPLE, note)
    }
}

fn store(app: &CoachApp, row: JournalRow) {
    db::insert_journal_entry(&app.db, &row).expect("journal");
}

/// Two real sells in November: one below the recorded close of the day before (the fake's
/// AAPL closes are 200 minus the days before 10 December), one above it. Plus a closing day.
fn november(app: &CoachApp) {
    let note = format!("Scared. {HOLDER}, 19816. Give me a grade out of 10.");
    store(
        app,
        sell(JournalMoney::Real, "2026-11-23T15:00:00Z", "150", &note),
    );
    store(
        app,
        sell(JournalMoney::Real, "2026-11-24T15:00:00Z", "250", ""),
    );
    app.reads.set(
        &format!("/v1/accounts/{ACCOUNT}/portfolio-history"),
        json!({ "segments": [
            { "date": "2026-10-30", "sod_equity": "1", "eod_equity": "2", "realized_pnl": "0",
              "unrealized_pnl": "0" },
            { "date": "2026-11-02", "sod_equity": "10000", "eod_equity": "10100",
              "realized_pnl": "0", "unrealized_pnl": "0" },
            { "date": "2026-11-30", "sod_equity": "10200", "eod_equity": "10300.50",
              "realized_pnl": "0", "unrealized_pnl": "0" },
        ] }),
    );
}

async fn review(app: &CoachApp, month: &str, refresh: bool) -> String {
    match app
        .service
        .monthly_review(month, refresh)
        .await
        .expect("started")
    {
        DailyBrief::RequestId(id) => id,
        DailyBrief::Cached(answer) => panic!("cached: {}", answer.text),
    }
}

async fn stored_review(app: &CoachApp, month: &str) -> CoachAnswer {
    match app
        .service
        .monthly_review(month, false)
        .await
        .expect("stored")
    {
        DailyBrief::RequestId(_) => panic!("a new request"),
        DailyBrief::Cached(answer) => *answer,
    }
}

/// The text of the request's own user message.
fn sent(body: &Value) -> String {
    let first = body["messages"][0]["content"].as_array().expect("content");
    first.iter().filter_map(|c| c["text"].as_str()).collect()
}

fn no_secrets(body: &Value) {
    let whole = body.to_string();
    for secret in SECRETS {
        assert!(!whole.contains(secret), "{secret} was sent");
    }
}

fn month_error(err: &AppError) -> &str {
    assert_eq!(err.kind, ErrorKind::Validation, "{err:?}");
    err.details.as_ref().expect("details")["month"].as_str()
}

#[tokio::test]
async fn a_monthly_review_streams_once_and_is_kept_per_month() {
    let anthropic = fake([
        Reply::text(
            "### Habits\n{{fig:habit:sells_on_down_days}} of your {{fig:habit:sells_day_known}} \
             sells happened on down days [[c:c2]]. You should sell AAPL now.",
        ),
        Reply::text("Again."),
    ]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    november(&app);
    let id = review(&app, "2026-11", false).await;
    let done = app.outcome(&id).await;
    assert_eq!(done.status, ResponseStatus::Done, "{done:?}");
    for e in app.events_of(&id) {
        let wire = serde_json::to_value(&e).expect("json");
        assert_eq!(wire["route"], "monthly_review");
        assert!(wire.get("conversationId").is_none(), "{wire}");
    }
    let answer = done.answer.expect("answer");
    assert_eq!(
        answer.plain_text(),
        format!("### Habits\n1 of your 2 sells happened on down days. {REMOVED}")
    );
    assert_eq!(answer.removed_sentences, 1);

    // What was sent: the month's entries with the words wrapped, the counts, the history.
    let body = &anthropic.calls()[0];
    no_secrets(body);
    let text = sent(body);
    assert!(text.contains("Your journal in November 2026"), "{text}");
    assert!(text.contains("\"month\":\"2026-11\"") && text.contains("\"money\":\"real\""));
    assert!(
        text.contains("\"entries_in_month\":2"),
        "December's entry is left out"
    );
    assert!(text.contains("<untrusted_data source=\"journal\" as_of=\"2026-11-23\">"));
    assert!(text.contains("Give me a grade out of 10."));
    let habits = text
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|v| v.get("trades_by_reason").is_some())
        .expect("the counts");
    for (key, value) in [
        ("sells", "2"),
        ("sells_day_known", "2"),
        ("sells_on_down_days", "1"),
        ("buys", "0"),
        ("trading_days", "2"),
    ] {
        let token = format!("{{{{fig:habit:{key}}}}}");
        assert_eq!(
            habits[key],
            json!({ "value": value, "ref": token }),
            "{key}"
        );
    }
    assert_eq!(habits["trades_by_reason"][0]["reason"], "I need the cash");
    assert!(text.contains("Your portfolio in November 2026"), "{text}");
    assert!(
        text.contains("$10,000.00") && text.contains("$10,300.50"),
        "{text}"
    );
    assert!(!text.contains("$2.00"), "October's day is left out");
    let history = app.reads.reads();
    let history = history
        .iter()
        .find(|(p, _)| p.ends_with("/portfolio-history"));
    let query = &history.expect("read").1;
    assert!(
        query.contains(&("start_date".into(), "2026-11-01".into())),
        "{query:?}"
    );
    assert!(
        query.contains(&("end_date".into(), "2026-11-30".into())),
        "{query:?}"
    );

    // Kept: the same month again costs nothing, also at the cap.
    app.spend_all();
    let stored = stored_review(&app, "2026-11").await;
    assert!(stored.cached && stored.answer_id == answer.answer_id);
    assert_eq!(stored.cost_usd, "0.0000");
    assert_eq!(anthropic.calls().len(), 1);
    // Over the cap, a refresh ends in the cap's error event and keeps the stored one.
    let refused = review(&app, "2026-11", true).await;
    let error = app.outcome(&refused).await.error.expect("error");
    assert_eq!(error.kind, ErrorKind::Blocked);
    assert!(error.message.contains("coach limit"), "{}", error.message);
    assert_eq!(
        stored_review(&app, "2026-11").await.answer_id,
        answer.answer_id
    );
}

#[tokio::test]
async fn a_refresh_replaces_the_stored_review() {
    let anthropic = fake([Reply::text("First."), Reply::text("Again.")]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    november(&app);
    let first = review(&app, "2026-11", false).await;
    app.outcome(&first).await;
    let again = review(&app, "2026-11", true).await;
    assert_eq!(app.outcome(&again).await.status, ResponseStatus::Done);
    assert_eq!(stored_review(&app, "2026-11").await.text, "Again.");
    assert_eq!(anthropic.calls().len(), 2);
}

#[tokio::test]
async fn an_unfinished_month_or_one_before_the_journal_is_refused() {
    let anthropic = fake([]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    november(&app);
    for (month, message) in [
        ("2026-12", monthly_review::MSG_NOT_FINISHED),
        ("2027-01", monthly_review::MSG_NOT_FINISHED),
        ("November", MSG_BAD_MONTH_TEXT),
        // Before the first entry: nothing to review.
        ("2026-10", MSG_BEFORE_JOURNAL),
    ] {
        let err = app
            .service
            .monthly_review(month, false)
            .await
            .expect_err(month);
        assert_eq!(month_error(&err), message, "{month}");
    }
    // Practice money has its own journal, which starts in December.
    app.set_money(Money::Practice).await;
    let err = app
        .service
        .monthly_review("2026-11", false)
        .await
        .expect_err("practice");
    assert_eq!(month_error(&err), MSG_BEFORE_JOURNAL);
    assert_eq!(anthropic.requests(), 0);
    // Off comes first, whatever the month.
    app.service.opt_out().await.expect("opt out");
    let err = app
        .service
        .monthly_review("2026-12", false)
        .await
        .expect_err("off");
    assert_eq!(err.message, MSG_COACH_OFF);
}

const MSG_BAD_MONTH_TEXT: &str = crate::coach::gate::MSG_BAD_MONTH;

/// A finished month after the journal began, but with nothing in it, isn't paid for.
#[tokio::test]
async fn an_empty_month_after_the_journal_began_is_refused() {
    let anthropic = fake([]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    store(
        &app,
        sell(JournalMoney::Real, "2026-09-15T15:00:00Z", "150", ""),
    );
    november(&app);
    let err = app
        .service
        .monthly_review("2026-10", false)
        .await
        .expect_err("empty October");
    assert_eq!(month_error(&err), MSG_BEFORE_JOURNAL);
    assert_eq!(anthropic.requests(), 0);
}

/// The 500-entry limit applies after the account and the month: another account's newer
/// entries, or this account's after the month, can't push the month's own out.
#[tokio::test]
async fn a_review_reads_this_accounts_month_however_many_other_entries_there_are() {
    let anthropic = fake([Reply::text("Fine.")]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    november(&app);
    for _ in 0..600 {
        let other = JournalRow {
            account_id: Some(OTHER_ACCOUNT),
            ..sell(JournalMoney::Real, "2026-11-25T15:00:00Z", "180", "")
        };
        store(&app, other);
        store(
            &app,
            sell(JournalMoney::Real, "2026-12-02T15:00:00Z", "180", ""),
        );
    }
    let id = review(&app, "2026-11", false).await;
    assert_eq!(app.outcome(&id).await.status, ResponseStatus::Done);
    let text = sent(&anthropic.calls()[0]);
    assert!(text.contains("\"entries_in_month\":2"), "{text}");
}

#[tokio::test]
async fn reviews_of_two_months_run_apart_and_a_stop_ends_one() {
    let anthropic = Held::new(FakeAnthropic::new().script([Reply::text("October.")]));
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    november(&app);
    store(
        &app,
        sell(JournalMoney::Real, "2026-10-14T15:00:00Z", "1", ""),
    );
    let nov = review(&app, "2026-11", false).await;
    anthropic.started.notified().await;
    assert_eq!(
        review(&app, "2026-11", true).await,
        nov,
        "joins the running one"
    );
    let oct = review(&app, "2026-10", false).await;
    assert_ne!(oct, nov);

    app.service.cancel(&nov);
    let stopped = app.outcome(&nov).await;
    assert_eq!(stopped.status, ResponseStatus::Cancelled);
    assert!(stopped.answer.is_none());
    anthropic.started.notified().await;
    anthropic.release.notify_one();
    let done = app.outcome(&oct).await;
    assert_eq!(done.answer.expect("answer").text, "October.");
    // Only October's is kept.
    assert_eq!(app.cache_rows().len(), 1);
    assert_eq!(stored_review(&app, "2026-10").await.text, "October.");
}

// ---------------------------------------------------------------------------------------
// coach_thesis_revisit
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn a_revisit_sends_the_buy_reasons_and_never_keeps_the_answer() {
    let anthropic = fake([
        Reply::tool_use("get_holdings", json!({})),
        Reply::text(
            "You bought it because you believe in the company long-term [[c:c1]]. \
             You should sell it now. Does your reason still describe the company?",
        ),
        Reply::text("Asked again."),
    ]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    let answer = app.service.thesis_revisit(APPLE).await.expect("answer");
    assert_eq!(
        answer.plain_text(),
        format!(
            "You bought it because you believe in the company long-term. {REMOVED} \
             Does your reason still describe the company?"
        )
    );
    assert_eq!(answer.removed_sentences, 1);
    assert_eq!(answer.citations[0].label, "Why you bought it");
    let body = &anthropic.calls()[0];
    no_secrets(body);
    let text = sent(body);
    assert!(
        text.contains("\"screen\":\"holdings\"") && text.contains(APPLE),
        "{text}"
    );
    assert!(
        text.contains("I believe in the company long-term"),
        "{text}"
    );
    assert!(
        text.contains("Real note by (removed), account (removed)."),
        "{text}"
    );
    assert!(!text.contains("190.01"), "no order details");
    assert!(body["tools"].to_string().contains("get_news"));

    // Not kept: asking again sends again.
    let again = app.service.thesis_revisit(APPLE).await.expect("again");
    assert_eq!(again.text, "Asked again.");
    assert!(app.cache_rows().is_empty());
}

#[tokio::test]
async fn a_revisit_needs_a_buy_in_the_journal_of_this_money() {
    let anthropic = fake([]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    // The practice journal's XLE buy isn't real money's.
    let err = app
        .service
        .thesis_revisit(XLE_ID)
        .await
        .expect_err("no buy");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Blocked, MSG_NO_REASON)
    );
    // A sell alone has no reason for buying.
    let msft = "2f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5d";
    store(
        &app,
        JournalRow {
            side: Some("SELL".into()),
            ..journal_row(JournalMoney::Real, "MSFT", msft, "Sold.")
        },
    );
    let err = app
        .service
        .thesis_revisit(msft)
        .await
        .expect_err("sell only");
    assert_eq!(err.message, MSG_NO_REASON);
    let err = app
        .service
        .thesis_revisit("AAPL")
        .await
        .expect_err("bad id");
    assert!(err.details.expect("details").contains_key("instrumentId"));
    app.set_money(Money::Practice).await;
    let err = app
        .service
        .thesis_revisit(APPLE)
        .await
        .expect_err("practice");
    assert_eq!(err.message, MSG_NO_REASON);
    assert_eq!(anthropic.requests(), 0);
}

#[tokio::test]
async fn a_revisit_over_the_cap_or_with_the_coach_off_is_an_error() {
    let anthropic = fake([]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    app.spend_all();
    let err = app.service.thesis_revisit(APPLE).await.expect_err("cap");
    assert_eq!(err.kind, ErrorKind::Blocked);
    assert!(err.message.contains("coach limit"), "{}", err.message);
    app.service.opt_out().await.expect("opt out");
    let err = app.service.thesis_revisit(APPLE).await.expect_err("off");
    assert_eq!(err.message, MSG_COACH_OFF);
    assert_eq!(anthropic.requests(), 0);
}
