//! The four proposal commands over `CoachApp` (SAFETY.md §9.3 N-10, §9.5 C-4). Turning a
//! rebalance into drafts is tested in `commands/rebalance_tests.rs`.

use std::sync::Arc;

use serde_json::json;

use super::*;
use crate::coach::api::MSG_UNAVAILABLE;
use crate::coach::gate::MSG_COACH_OFF;
use crate::coach::routes::nl_alert::MSG_NO_INSTRUMENT;
use crate::coach::routes::rebalance::MSG_NO_PLAN;
use crate::coach::routes::{MSG_TYPED_EMPTY, MSG_TYPED_TOO_LONG};
use crate::guided::plan::{self, PlanInputSource};
use crate::mode::Money;
use crate::testing::coach_app::{CoachApp, Held};
use crate::testing::fake_anthropic::{FakeAnthropic, Reply};
use crate::testing::fake_api::{ACCOUNT, XLE_ID, instrument};
use crate::testing::fake_reads::{APPLE, SECRETS};

fn fake(replies: impl IntoIterator<Item = Reply>) -> Arc<FakeAnthropic> {
    Arc::new(FakeAnthropic::new().script(replies))
}

async fn app(anthropic: Arc<FakeAnthropic>, money: Money) -> CoachApp {
    let app = CoachApp::new(anthropic, money).await;
    let path = format!("/v1/instruments/{XLE_ID}");
    let mut xle = instrument("XLE", XLE_ID);
    xle["name"] = json!("Energy Select Sector SPDR Fund");
    app.reads.set(&path, xle);
    app
}

fn order(id: &str, side: &str, quantity: &str) -> Value {
    json!({ "instrument_id": id, "side": side, "quantity": quantity })
}

fn rebalance_json(orders: Vec<Value>) -> Value {
    json!({ "orders": orders, "explanation": "This would sell some of {{fig:value:AAPL}}." })
}

fn now() -> DateTime<Utc> {
    crate::testing::fake_reads::now()
}

#[tokio::test]
async fn a_rebalance_is_shown_in_clearstreets_names_and_our_words() {
    let anthropic = fake([
        Reply::tool_use("get_holdings", json!({})),
        Reply::tool_use("get_broad_funds", json!({})),
        Reply::json(rebalance_json(vec![
            order(XLE_ID, "BUY", "3.50"),
            order(&APPLE.to_uppercase(), "SELL", "5"),
        ])),
    ]);
    let app = app(anthropic.clone(), Money::Real).await;
    let proposal = app.service.rebalance().await.expect("proposal");
    let wire = serde_json::to_value(&proposal).expect("json");
    assert_eq!(
        wire,
        json!({
            "kind": "rebalance", "proposalId": proposal.id(),
            // L2: ClearStreet's name with the ticker, so a wrong company shows.
            "lines": ["SELL 5 AAPL · Apple Inc.", "BUY 3.5 XLE · Energy Select Sector SPDR Fund"],
            "explanation": "This would sell some of $8,404.80."
        })
    );
    assert!(is_proposal_id(proposal.id()));
    let (basis, orders) = app
        .service
        .chats
        .proposed_orders(proposal.id(), now())
        .expect("stored");
    assert_eq!((basis.money, basis.account_id), (Money::Real, ACCOUNT));
    assert_eq!(orders[0].quantity, Decimal::from(5));
    let sent = json!(anthropic.calls()).to_string();
    for secret in SECRETS {
        assert!(!sent.contains(secret), "{secret}");
    }
}

/// No trade is a good answer, and the explanation says why.
#[tokio::test]
async fn a_rebalance_without_orders_is_a_proposal_too() {
    let app = app(
        fake([Reply::json(
            json!({ "orders": [], "explanation": "You are close." }),
        )]),
        Money::Practice,
    )
    .await;
    match app.service.rebalance().await.expect("proposal") {
        CoachProposal::Rebalance {
            lines, explanation, ..
        } => {
            assert!(lines.is_empty());
            assert_eq!(explanation, "You are close.");
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_rebalance_needs_an_accepted_plan_before_anything_is_sent() {
    let anthropic = fake([]);
    let app = app(anthropic.clone(), Money::Real).await;
    app.db
        .execute_batch_for_test("UPDATE plan_versions SET status = 'superseded'")
        .expect("no plan");
    let err = app.service.rebalance().await.expect_err("blocked");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Blocked, MSG_NO_PLAN)
    );
    assert_eq!(anthropic.requests(), 0);
}

#[test]
fn c4_proposal_number_money_field_is_unsupported() {
    let mut number = order(APPLE, "SELL", "5");
    number["quantity"] = json!(5);
    for bad in [
        number,
        order(APPLE, "SELL", "0"),
        order(APPLE, "SELL", "-5"),
        order(APPLE, "SELL", "1,000"),
        order(APPLE, "SELL", "5e2"),
        order(APPLE, "SHORT", "5"),
        order("AAPL", "SELL", "5"),
        json!({ "instrument_id": APPLE, "side": "SELL" }),
    ] {
        let err = rebalance_orders(&rebalance_json(vec![bad.clone()])).expect_err("refused");
        assert_eq!(
            (err.kind, err.message.as_str()),
            (ErrorKind::Validation, MSG_UNSUPPORTED),
            "{bad}"
        );
    }
    for bad in [json!([]), json!("SELL 5 AAPL"), json!({ "orders": null })] {
        assert!(rebalance_orders(&bad).is_err());
    }
    let twice = vec![order(APPLE, "SELL", "5"), order(APPLE, "BUY", "5")];
    assert!(rebalance_orders(&rebalance_json(twice)).is_err());
}

#[tokio::test]
async fn c4_proposal_unknown_fields_dropped() {
    let mut extra = order(APPLE, "SELL", "5");
    extra["symbol"] = json!("MSFT");
    extra["limit_price"] = json!(1);
    extra["account_id"] = json!(22070);
    let mut json = rebalance_json(vec![extra]);
    json["token"] = json!("pv-1");
    let app = app(fake([Reply::json(json)]), Money::Real).await;
    let proposal = app.service.rebalance().await.expect("proposal");
    let wire = serde_json::to_value(&proposal).expect("json").to_string();
    assert!(wire.contains("SELL 5 AAPL"), "{wire}");
    for gone in ["MSFT", "22070", "pv-1", "limit"] {
        assert!(!wire.contains(gone), "{wire}");
    }
}

#[test]
fn c4_rebalance_over_50_orders_refused() {
    let orders = |n: usize| {
        let ids = (0..n).map(|i| format!("{i:08x}-b1b2-c1c2-d1d2-d3d4d5d6d7d8"));
        rebalance_json(ids.map(|id| order(&id, "BUY", "1")).collect())
    };
    assert_eq!(rebalance_orders(&orders(50)).expect("50").len(), 50);
    let err = rebalance_orders(&orders(51)).expect_err("51");
    assert_eq!(err.message, MSG_UNSUPPORTED);
}

/// An instrument ClearStreet doesn't know, or answers differently for, ends the suggestion.
#[tokio::test]
async fn an_unknown_instrument_is_unsupported() {
    let unknown = "ffffffff-b1b2-c1c2-d1d2-d3d4d5d6d7d8";
    let one = |id| Reply::json(rebalance_json(vec![order(id, "BUY", "1")]));
    let app = app(fake([one(unknown), one(unknown)]), Money::Real).await;
    let err = app.service.rebalance().await.expect_err("unknown");
    assert_eq!(err.message, MSG_UNSUPPORTED);
    let path = format!("/v1/instruments/{unknown}");
    app.reads.set(&path, instrument("AAPL", APPLE));
    let err = app.service.rebalance().await.expect_err("another one");
    assert_eq!(err.message, MSG_UNSUPPORTED);
}

/// Every proposal route asks for its JSON by schema, and prose is never read as one, in the
/// chat or anywhere else.
#[tokio::test]
async fn c4_proposals_only_from_structured_output() {
    let prose = format!("Here: {}", rebalance_json(vec![order(APPLE, "SELL", "5")]));
    let anthropic = fake([
        Reply::text(&prose),
        Reply::text(&prose),
        Reply::text(&prose),
        Reply::text(&prose),
        Reply::text(&prose),
    ]);
    let app = app(anthropic.clone(), Money::Real).await;
    let failed = [
        app.service.rebalance().await,
        app.service.nl_alert("Apple below 180".into()).await,
        app.service.nl_screener("big companies".into()).await,
    ];
    for err in failed {
        assert_eq!(err.expect_err("prose").message, MSG_UNAVAILABLE);
    }
    match app.service.plan_draft().await.expect("the template") {
        CoachProposal::PlanChange { plan, .. } => {
            assert_eq!(plan.source, PlanInputSource::Template);
        }
        other => panic!("{other:?}"),
    }
    for call in anthropic.calls() {
        let format = &call["output_config"]["format"];
        assert_eq!(format["type"], "json_schema");
        assert_eq!(format["schema"]["additionalProperties"], false);
    }

    // The chat: the same text is only text, and the event has no proposals.
    let (started, _) = app.answer("Rebalance me", None).await;
    let last = app.events_of(&started.request_id).pop().expect("event");
    let wire = serde_json::to_value(&last).expect("json");
    assert!(wire.get("proposals").is_none(), "{wire}");
    let call = anthropic.calls().pop().expect("call");
    assert!(call["output_config"].get("format").is_none(), "{call}");
}

/// 30 minutes, to the second. What else drops a proposal is tested with the conversations'
/// triggers (`n10_proposal_dropped_on_mode_change`).
#[tokio::test]
async fn a_proposal_lasts_30_minutes() {
    let json = rebalance_json(vec![order(APPLE, "SELL", "5")]);
    let app = app(fake([Reply::json(json)]), Money::Real).await;
    let proposal = app.service.rebalance().await.expect("proposal");
    let chats = &app.service.chats;
    let later = now() + Duration::minutes(TTL_MINUTES);
    let soon = later - Duration::seconds(1);
    assert!(chats.proposed_orders(proposal.id(), soon).is_ok());
    let err = chats.proposed_orders(proposal.id(), later);
    assert_eq!(err.expect_err("late").message, MSG_EXPIRED);
}

/// An answer that arrives after a switch is never stored or returned.
#[tokio::test]
async fn a_suggestion_that_comes_after_a_switch_is_dropped() {
    let json = rebalance_json(vec![order(APPLE, "SELL", "5")]);
    let held = Held::new(FakeAnthropic::new().script([Reply::json(json)]));
    let app = CoachApp::new(held.clone(), Money::Real).await;
    let service = app.service.clone();
    let running = tokio::spawn(async move { service.rebalance().await });
    held.started.notified().await;
    app.set_money(Money::Practice).await;
    held.release.notify_one();
    let err = running.await.expect("task").expect_err("dropped");
    assert_eq!(err.kind, ErrorKind::CancelledByUser);
}

#[tokio::test]
async fn only_the_newest_proposals_are_kept() {
    let app = app(fake([]), Money::Real).await;
    let chats = &app.service.chats;
    let ticket = chats.ticket().expect("ticket");
    let ids: Vec<String> = (0..=MAX_PROPOSALS)
        .map(|_| {
            let proposal = CoachProposal::Rebalance {
                proposal_id: new_id(),
                lines: vec![],
                explanation: String::new(),
            };
            chats
                .store_proposal(ticket, &proposal, Some(vec![]), now())
                .expect("stored");
            proposal.id().to_owned()
        })
        .collect();
    assert!(chats.proposed_orders(&ids[0], now()).is_err());
    assert!(chats.proposed_orders(&ids[1], now()).is_ok());
}

// ---------------------------------------------------------------------------------------
// Alerts and searches
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn an_alert_is_proposed_and_not_saved() {
    let alert = |id: &str| {
        Reply::json(json!({
            "instrument_id": id, "kind": "price_below", "value": "180", "repeat": "once",
            "explanation": "This tells you when Apple is below the price you typed.",
            "id": "rule-1", "enabled": true,
        }))
    };
    let anthropic = fake([
        Reply::tool_use("search_instruments", json!({ "query": "Apple" })),
        alert(APPLE),
        alert(""),
    ]);
    let app = app(anthropic.clone(), Money::Real).await;
    let typed = "Tell me if Apple drops below $180";
    let proposal = app.service.nl_alert(typed.into()).await.expect("alert");
    assert_eq!(
        serde_json::to_value(&proposal).expect("json"),
        json!({
            // L2: ClearStreet's name, so a wrong company shows.
            "kind": "alert", "proposalId": proposal.id(), "name": "Apple Inc.",
            "rule": { "instrumentId": APPLE, "symbol": "AAPL", "kind": "price_below",
                "value": "180", "repeat": "once" },
            "explanation": "This tells you when Apple is below the price you typed."
        })
    );
    assert!(
        json!(anthropic.calls()[0]["messages"])
            .to_string()
            .contains(typed)
    );
    let saved = crate::db::list_alerts(&app.db).expect("rules");
    assert!(saved.is_empty());

    let err = app.service.nl_alert(typed.into()).await.expect_err("none");
    assert_eq!(err.details.expect("details")["text"], MSG_NO_INSTRUMENT);
}

#[tokio::test]
async fn a_search_is_proposed_and_not_run() {
    let anthropic = fake([Reply::json(json!({
        "filters": [
            { "field": "symbol", "period": "", "lookback": "", "operator": "EQUAL",
                "values": ["AAPL"] },
            { "field": "made_up", "period": "", "lookback": "", "operator": "EQUAL",
                "values": ["1"] },
        ],
        "left_out": ["safe"],
    }))]);
    let app = app(anthropic, Money::Real).await;
    let proposal = app
        .service
        .nl_screener("a safe AAPL".into())
        .await
        .expect("search");
    assert_eq!(
        serde_json::to_value(&proposal).expect("json"),
        json!({
            "kind": "screener", "proposalId": proposal.id(),
            "request": { "filters": [{ "left": { "name": "symbol" },
                "op": { "name": "EQUAL" }, "right": [{ "value": "AAPL" }] }] },
            "plainFilters": ["Symbol: equals AAPL"],
            "dropped": ["made_up isn't a screener field.", "safe"],
        })
    );
    assert!(app.reads.searches().is_empty());
}

#[tokio::test]
async fn typed_text_is_1_to_500_characters() {
    let anthropic = fake([]);
    let app = app(anthropic.clone(), Money::Real).await;
    for (text, message) in [
        (" \n".to_owned(), MSG_TYPED_EMPTY),
        ("é".repeat(501), MSG_TYPED_TOO_LONG),
    ] {
        for err in [
            app.service.nl_screener(text.clone()).await,
            app.service.nl_alert(text.clone()).await,
        ] {
            let details = err.expect_err("refused").details.expect("details");
            assert_eq!(details["text"], message);
        }
    }
    assert_eq!(anthropic.requests(), 0);
}

#[tokio::test]
async fn proposals_need_the_coach_on() {
    let anthropic = fake([]);
    let app = app(anthropic.clone(), Money::Real).await;
    app.service.opt_out().await.expect("off");
    for err in [
        app.service.rebalance().await,
        app.service.nl_screener("big".into()).await,
        app.service.nl_alert("Apple below 180".into()).await,
    ] {
        assert_eq!(err.expect_err("off").message, MSG_COACH_OFF);
    }
    assert_eq!(anthropic.requests(), 0);
}

// ---------------------------------------------------------------------------------------
// The plan draft
// ---------------------------------------------------------------------------------------

fn plan_json() -> Value {
    json!({
        "title": "A calm plan", "summary": "Your plan is to spread your money out.",
        "core_pct": "85", "companies_pct": "10", "cash_pct": "5",
        "position_limit_pct": "5", "hard_ceiling_pct": "20", "cool_off_over_pct": "10",
        "drift_band_pct": "5", "review_every": "quarter", "wont_do": ["margin"],
    })
}

fn drafted(p: CoachProposal) -> (PlanInput, Vec<String>) {
    match p {
        CoachProposal::PlanChange { plan, changes, .. } => (plan, changes),
        other => panic!("{other:?}"),
    }
}

/// M3: the template, and why the coach gave none (`None`: the coach is off).
fn fallback(p: CoachProposal) -> (PlanInput, Option<AppError>) {
    match p {
        CoachProposal::PlanChange {
            plan, coach_error, ..
        } => (plan, coach_error),
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn a_plan_draft_comes_from_the_coach_and_saves_nothing() {
    let anthropic = fake([
        Reply::tool_use("get_profile_summary", json!({})),
        Reply::json(plan_json()),
    ]);
    let app = app(anthropic, Money::Practice).await;
    let before = plan::get_plans(&app.db).expect("plans");
    let proposal = app.service.plan_draft().await.expect("draft");
    let wire = serde_json::to_value(&proposal).expect("json");
    assert!(wire.get("coachError").is_none(), "{wire}");
    let (plan, changes) = drafted(proposal);
    assert_eq!(plan.source, PlanInputSource::Coach);
    assert_eq!(plan.title, "A calm plan");
    assert_eq!(plan.target_mix.core_pct, "85");
    assert!(!changes.is_empty(), "compared with the accepted plan");
    assert_eq!(plan::get_plans(&app.db).expect("plans"), before);
}

/// Off, refused, cut off, over the cap, not connected or out of bounds: the user still gets
/// the plan the app makes from their answers.
#[tokio::test]
async fn a_plan_draft_falls_back_to_the_template() {
    let mut out_of_bounds = plan_json();
    out_of_bounds["hard_ceiling_pct"] = json!("90");
    let mut number = plan_json();
    number["core_pct"] = json!(85);
    let app = app(
        fake([
            Reply::json(out_of_bounds),
            Reply::json(number),
            Reply::refusal("x"),
            Reply::max_tokens("{"),
            Reply::timeout(),
        ]),
        Money::Practice,
    )
    .await;
    let template = plan::template(&app.db).expect("template");
    // M3: when the coach is on, the user is told it couldn't draft one.
    for _ in 0..5 {
        let (plan, error) = fallback(app.service.plan_draft().await.expect("a plan"));
        assert_eq!(plan, template);
        assert!(error.is_some(), "the coach failed");
    }
    app.spend_all();
    let (plan, error) = fallback(app.service.plan_draft().await.expect("cap"));
    assert_eq!(plan, template);
    assert!(error.is_some(), "over the cap");
    app.session.forget().expect("forget");
    let (plan, error) = fallback(app.service.plan_draft().await.expect("no session"));
    assert_eq!(plan, template);
    assert!(error.is_some(), "not connected");
    app.service.opt_out().await.expect("off");
    let proposal = app.service.plan_draft().await.expect("off");
    let wire = serde_json::to_value(&proposal).expect("json");
    assert!(wire.get("coachError").is_none(), "{wire}");
    assert_eq!(fallback(proposal), (template, None), "off is no failure");

    app.db
        .execute_batch_for_test("DELETE FROM investor_profile")
        .expect("no profile");
    let err = app.service.plan_draft().await.expect_err("no profile");
    assert_eq!(err.message, plan::NO_PROFILE_MESSAGE);
}
