use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use tokio::sync::mpsc;

use super::*;
use crate::coach::api::{
    AnthropicApi, MSG_REFUSED, MSG_UNAVAILABLE, MessagesResponse, StreamEvent,
};
use crate::coach::chat::{Basis, MAX_CONVERSATIONS, MSG_STILL_ANSWERING, ResponseStatus, Run};
use crate::coach::gate::MSG_COACH_OFF;
use crate::coach::routes::ask::{MAX_QUESTION_CHARS, MSG_EMPTY, MSG_TOO_LONG};
use crate::db::JournalMoney;
use crate::error::ErrorKind;
use crate::mode::Money;
use crate::session::SessionState;
use crate::testing::coach_app::{COACH_KEY, CoachApp, Held, JWT, OLD_ACCOUNT, OTHER_ACCOUNT};
use crate::testing::fake_anthropic::{FakeAnthropic, Reply};
use crate::testing::fake_api::ACCOUNT;
use crate::testing::fake_reads::{APPLE, HOLDER, SECRETS, journal_row};

fn fake(replies: impl IntoIterator<Item = Reply>) -> Arc<FakeAnthropic> {
    Arc::new(FakeAnthropic::new().script(replies))
}

fn held(replies: impl IntoIterator<Item = Reply>) -> Arc<Held> {
    Held::new(FakeAnthropic::new().script(replies))
}

fn text(t: &str) -> Reply {
    Reply::text(t)
}

/// A complete company summary.
fn form() -> Value {
    json!({
        "what_it_does": "It makes phones.",
        "how_it_makes_money": "It sells them.",
        "biggest_risks": { "first": "Fewer buyers.", "second": "New rules.", "third": "Suppliers." },
        "recent_results": "Sales grew.",
        "price_compared": "Priced higher than most similar companies.",
    })
}

fn validation(err: &AppError, field: &str) -> String {
    assert_eq!(err.kind, ErrorKind::Validation, "{err:?}");
    err.details.as_ref().expect("details")[field].clone()
}

// ---------------------------------------------------------------------------------------
// coach_ask
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn ask_streams_tool_and_text_then_exactly_one_done() {
    let anthropic = fake([
        Reply::tool_use("get_quote", json!({ "instrument_id": APPLE })),
        text("Apple is at {{fig:price:AAPL}} [[c:c1]]. That is all."),
    ]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    let (started, answer) = app.answer("How is Apple?", None).await;
    assert!(answer.text.starts_with("Apple is at"));
    assert!(!answer.cached);

    let events = app.events_of(&started.request_id);
    let statuses: Vec<_> = events.iter().map(|e| e.status).collect();
    assert_eq!(statuses[0], ResponseStatus::Tool);
    assert_eq!(events[0].tool_label.as_deref(), Some("the price"));
    assert!(
        statuses[1..statuses.len() - 1]
            .iter()
            .all(|s| *s == ResponseStatus::Streaming)
    );
    let shown: String = events
        .iter()
        .filter_map(|e| e.text_delta.as_deref())
        .collect();
    assert_eq!(shown, "Apple is at $210.12. That is all.");
    for e in &events {
        assert_eq!(
            e.conversation_id.as_deref(),
            Some(started.conversation_id.as_str())
        );
        assert_eq!(e.route, CoachRoute::Ask);
        assert!(e.error.is_none());
    }
    // The wire shape of `coach-response`: absent fields are left out.
    let wire = serde_json::to_value(&events[0]).expect("json");
    assert_eq!(
        wire,
        json!({
            "requestId": started.request_id, "conversationId": started.conversation_id,
            "route": "ask", "status": "tool", "toolLabel": "the price"
        })
    );
    let wire = serde_json::to_value(events.last()).expect("json");
    assert_eq!(wire["status"], "done");
    assert_eq!(wire["answer"]["answerId"], answer.answer_id);
    assert_eq!(app.service.chats.counts(), (1, 0));
}

/// The command returns the ids before anything is sent or emitted.
#[tokio::test]
async fn ask_returns_before_any_event_and_stop_before_the_start_sends_nothing() {
    let anthropic = fake([]);
    let delay = Duration::from_millis(60);
    let app = CoachApp::with_start_delay(anthropic.clone(), Money::Practice, delay).await;
    let started = app.ask("Hello?", None).await;
    tokio::time::sleep(Duration::from_millis(10)).await;
    assert!(app.events_of(&started.request_id).is_empty());
    app.service.cancel(&started.request_id);
    let event = app.outcome(&started.request_id).await;
    assert_eq!(event.status, ResponseStatus::Cancelled);
    assert!(event.error.is_none() && event.answer.is_none());
    assert_eq!(anthropic.requests(), 0);
    assert_eq!(app.events_of(&started.request_id).len(), 1);
}

#[tokio::test]
async fn ask_checks_the_length_in_characters_and_sends_the_text_as_typed() {
    let longest = "é".repeat(MAX_QUESTION_CHARS);
    let typed = "  Is **this** {{fig:x}}\n\nok? ";
    let anthropic = fake([text("OK."), text("OK.")]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    for (bad, message) in [
        ("", MSG_EMPTY),
        (" \n\t", MSG_EMPTY),
        (&format!("{longest}x"), MSG_TOO_LONG),
    ] {
        let err = app.try_ask(bad, None).await.expect_err("refused");
        assert_eq!(validation(&err, "text"), message);
    }
    assert!(anthropic.calls().is_empty() && app.events.lock().expect("lock").is_empty());
    for question in [longest.as_str(), typed] {
        app.answer(question, None).await;
        let call = anthropic.calls().pop().expect("call");
        let content = call["messages"][0]["content"]
            .as_array()
            .expect("content")
            .clone();
        assert_eq!(content.last().expect("last")["text"], question);
    }
}

#[tokio::test]
async fn a_conversation_sends_its_last_10_turns_and_an_unknown_id_starts_a_new_one() {
    let replies = (0..14).map(|n| text(&format!("Answer {n}.")));
    let anthropic = fake(replies);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    let (first, _) = app.answer("Question 0", None).await;
    for n in 1..12 {
        let question = format!("Question {n}");
        let (next, _) = app.answer(&question, Some(&first.conversation_id)).await;
        assert_eq!(next.conversation_id, first.conversation_id);
    }
    let last = anthropic.calls().pop().expect("call")["messages"].to_string();
    // Question 11 goes with turns 1 to 10.
    assert!(!last.contains("Question 0") && !last.contains("Answer 0."));
    for n in 1..=10 {
        assert!(last.contains(&format!("Question {n}\"")), "{n}");
        assert!(last.contains(&format!("Answer {n}.")), "{n}");
    }

    let (other, _) = app.answer("Fresh", Some("no-such-conversation")).await;
    assert_ne!(other.conversation_id, "no-such-conversation");
    assert_ne!(other.conversation_id, first.conversation_id);
    let (again, _) = app.answer("Also fresh", None).await;
    assert_ne!(again.conversation_id, other.conversation_id);
    for call in &anthropic.calls()[12..] {
        assert_eq!(call["messages"].as_array().map(Vec::len), Some(1));
    }
    assert_eq!(app.service.chats.counts(), (3, 0));
}

#[tokio::test]
async fn conversations_are_bounded_and_the_oldest_goes_first() {
    let count = MAX_CONVERSATIONS + 3;
    let anthropic = fake((0..count).map(|_| text("Yes.")));
    let app = CoachApp::new(anthropic, Money::Real).await;
    let (kept, _) = app.answer("Keep", None).await;
    let (oldest, _) = app.answer("Oldest", None).await;
    for _ in 0..MAX_CONVERSATIONS - 2 {
        app.answer("More", None).await;
    }
    // Using one makes it the newest.
    app.answer("Again", Some(&kept.conversation_id)).await;
    app.answer("One more", None).await;
    assert_eq!(app.service.chats.counts(), (MAX_CONVERSATIONS, 0));
    let (reused, _) = app
        .answer("Still there?", Some(&kept.conversation_id))
        .await;
    assert_eq!(reused.conversation_id, kept.conversation_id);
    let replaced = app.service.chats.ticket().and_then(|t| {
        let (run, history) =
            app.service
                .chats
                .start_ask(t, Some(&oldest.conversation_id), "?".into())?;
        Ok((run.conversation_id().map(str::to_owned), history.len()))
    });
    let (id, history) = replaced.expect("started");
    assert_ne!(id, Some(oldest.conversation_id));
    assert_eq!(history, 0);
}

#[tokio::test]
async fn one_question_at_a_time_in_a_conversation() {
    let anthropic = held([text("First."), text("Other."), text("After.")]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    let first = app.ask("First?", None).await;
    anthropic.started.notified().await;
    let err = app
        .try_ask("Second?", Some(&first.conversation_id))
        .await
        .expect_err("busy");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Blocked, MSG_STILL_ANSWERING)
    );
    // After Stop the next question may follow at once.
    app.service.cancel(&first.request_id);
    let next = app.ask("After?", Some(&first.conversation_id)).await;
    anthropic.started.notified().await;
    anthropic.release.notify_one();
    assert_eq!(next.conversation_id, first.conversation_id);
    let outcome = app.outcome(&next.request_id).await;
    assert_eq!(outcome.status, ResponseStatus::Done);
    assert_eq!(
        app.outcome(&first.request_id).await.status,
        ResponseStatus::Cancelled
    );
    // The stopped question left no turn behind.
    let calls = anthropic.inner.calls();
    assert_eq!(calls[0]["messages"].as_array().map(Vec::len), Some(1));
}

#[tokio::test]
async fn cancel_during_after_and_with_an_unknown_id() {
    let anthropic = held([text("Done.")]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    app.service.cancel("no-such-request");

    let started = app.ask("Stop me", None).await;
    anthropic.started.notified().await;
    while app.events_of(&started.request_id).is_empty() {
        tokio::task::yield_now().await;
    }
    app.service.cancel(&started.request_id);
    app.service.cancel(&started.request_id);
    let event = app.outcome(&started.request_id).await;
    assert_eq!(event.status, ResponseStatus::Cancelled);
    assert!(event.error.is_none());
    let shown = app.events_of(&started.request_id);
    assert_eq!(shown[0].text_delta.as_deref(), Some("Let me see. "));
    assert_eq!(shown.len(), 2);
    assert!(anthropic.inner.calls().is_empty(), "the answer never came");

    let finished = app.ask("Go on", None).await;
    anthropic.started.notified().await;
    anthropic.release.notify_one();
    let event = app.outcome(&finished.request_id).await;
    assert_eq!(event.status, ResponseStatus::Done);
    app.service.cancel(&finished.request_id);
    app.outcome(&finished.request_id).await;
}

#[tokio::test]
async fn refusals_and_errors_are_the_final_event() {
    let anthropic = fake([
        Reply::refusal("cyber"),
        Reply::status(529),
        Reply::max_tokens("Half"),
        Reply::status(401),
    ]);
    let app = CoachApp::new(anthropic, Money::Real).await;
    for (status, kind, message) in [
        (ResponseStatus::Refused, ErrorKind::Api, MSG_REFUSED),
        (ResponseStatus::Error, ErrorKind::Server, MSG_UNAVAILABLE),
        (
            ResponseStatus::Error,
            ErrorKind::Api,
            "The coach's answer was cut off. Try a shorter question.",
        ),
    ] {
        let started = app.ask("Hello?", None).await;
        let event = app.outcome(&started.request_id).await;
        let error = event.error.expect("error");
        assert_eq!((event.status, error.kind), (status, kind));
        assert_eq!(error.message, message);
        assert!(event.answer.is_none());
    }
    let started = app.ask("Hello?", None).await;
    let event = app.outcome(&started.request_id).await;
    assert_eq!(event.status, ResponseStatus::Error);
    assert_eq!(event.error.expect("error").kind, ErrorKind::Validation);
}

// ---------------------------------------------------------------------------------------
// Clearing
// ---------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
enum Trigger {
    AccountSwitch,
    KeyExpired,
    Disconnect,
    MoneyChange,
    ModeChange,
    OptOut,
    CoachKeyRemoved,
}

impl Trigger {
    const ALL: [Self; 7] = [
        Self::AccountSwitch,
        Self::KeyExpired,
        Self::Disconnect,
        Self::MoneyChange,
        Self::ModeChange,
        Self::OptOut,
        Self::CoachKeyRemoved,
    ];

    async fn fire(self, app: &CoachApp) {
        match self {
            Self::AccountSwitch => {
                app.session.select_account(OTHER_ACCOUNT).expect("switch");
            }
            Self::KeyExpired => app.session.on_unauthorized(),
            Self::Disconnect => {
                app.session.forget().expect("forget");
            }
            Self::MoneyChange => app.set_money(Money::Practice).await,
            Self::ModeChange => {
                let dialog = Arc::new(crate::testing::coach_app::yes());
                let account = crate::testing::coach_app::selected();
                app.mode
                    .set_pro(dialog, Some(account), &|| Some(ACCOUNT))
                    .await
                    .expect("pro");
            }
            Self::OptOut => {
                app.service.opt_out().await.expect("opt out");
            }
            Self::CoachKeyRemoved => {
                let dialog = Arc::new(crate::testing::coach_app::yes());
                crate::commands::coach::forget_with_confirm(&app.service, dialog, &app.db)
                    .await
                    .expect("removed");
            }
        }
    }

    /// Puts things back so that the coach can answer again.
    async fn undo(self, app: &CoachApp) {
        match self {
            Self::AccountSwitch => {
                app.session.select_account(ACCOUNT).expect("back");
            }
            Self::KeyExpired | Self::Disconnect => app.connect().await,
            Self::MoneyChange => app.set_money(Money::Real).await,
            Self::ModeChange => {
                app.mode.set_guided(Some(ACCOUNT)).await.expect("guided");
            }
            Self::OptOut => {
                app.service
                    .gate
                    .accept_consent(crate::coach::consent::CONSENT_VERSION)
                    .await
                    .expect("consent");
            }
            Self::CoachKeyRemoved => {
                let key = COACH_KEY.to_owned().into();
                app.service.gate.set_key(key, None).await.expect("key");
            }
        }
    }
}

/// Every trigger, arriving while a request runs: it ends as cancelled, the conversation is
/// gone, and its id never brings it back, also after switching back.
#[tokio::test]
async fn every_trigger_stops_the_running_request_and_forgets_the_conversation() {
    for trigger in Trigger::ALL {
        let anthropic = held([text("Secret answer."), text("Fresh."), text("Once.")]);
        let app = CoachApp::new(anthropic.clone(), Money::Real).await;
        let first = app.ask("Secret question", None).await;
        anthropic.started.notified().await;
        anthropic.release.notify_one();
        let done = app.outcome(&first.request_id).await;
        assert_eq!(done.status, ResponseStatus::Done, "{trigger:?}");

        let second = app.ask("And then?", Some(&first.conversation_id)).await;
        anthropic.started.notified().await;
        let once = {
            let service = app.service.clone();
            tokio::spawn(async move { service.company_summary(APPLE, false).await })
        };
        anthropic.started.notified().await;
        trigger.fire(&app).await;
        assert_eq!(app.service.chats.counts().0, 0, "{trigger:?}");
        let event = app.outcome(&second.request_id).await;
        assert_eq!(event.status, ResponseStatus::Cancelled, "{trigger:?}");
        let err = once.await.expect("task").expect_err("stopped");
        assert_eq!(err.kind, ErrorKind::CancelledByUser, "{trigger:?}");
        assert_eq!(app.service.chats.counts(), (0, 0), "{trigger:?}");
        assert!(app.cache_rows().is_empty(), "{trigger:?}");

        trigger.undo(&app).await;
        let third = app.ask("Hello again", Some(&first.conversation_id)).await;
        assert_ne!(third.conversation_id, first.conversation_id, "{trigger:?}");
        anthropic.started.notified().await;
        anthropic.release.notify_one();
        let event = app.outcome(&third.request_id).await;
        assert_eq!(event.status, ResponseStatus::Done, "{trigger:?}");
        let last = anthropic.inner.calls().pop().expect("call");
        assert_eq!(last["messages"].as_array().map(Vec::len), Some(1));
        assert!(!last.to_string().contains("Secret"), "{trigger:?}");
    }
}

/// The same triggers drop every proposal, for good.
#[tokio::test]
async fn n10_proposal_dropped_on_mode_change() {
    for trigger in Trigger::ALL {
        let json = serde_json::json!({
            "orders": [{ "instrument_id": APPLE, "side": "SELL", "quantity": "5" }],
            "explanation": "Why."
        });
        let app = CoachApp::new(fake([Reply::json(json)]), Money::Real).await;
        let id = app
            .service
            .rebalance()
            .await
            .expect("proposal")
            .id()
            .to_owned();
        let now = crate::testing::fake_reads::now();
        assert!(app.service.chats.proposed_orders(&id, now).is_ok());
        trigger.fire(&app).await;
        let dropped = || {
            let err = app.service.chats.proposed_orders(&id, now);
            let err = err.expect_err("dropped");
            assert_eq!(
                err.message,
                crate::coach::proposals::MSG_EXPIRED,
                "{trigger:?}"
            );
        };
        dropped();
        trigger.undo(&app).await;
        dropped();
    }
}

/// An answer that was already finished when the clear came.
#[tokio::test]
async fn a_late_answer_is_never_shown_or_written_back() {
    let app = CoachApp::new(fake([text("Right."), text("Once more.")]), Money::Real).await;
    let (started, answer) = app.answer("First?", None).await;
    let chats = app.service.chats.clone();
    let start = || -> Run {
        let ticket = chats.ticket().expect("ticket");
        let id = Some(started.conversation_id.as_str());
        chats.start_ask(ticket, id, "Late?".into()).expect("run").0
    };

    // Stopped by the user: the conversation stays as it was.
    let run = start();
    let id = run.request_id().to_owned();
    chats.cancel(&id);
    let err = run.finish(Ok(answer.clone())).expect_err("stopped");
    assert_eq!(err.kind, ErrorKind::CancelledByUser);
    assert_eq!(app.outcome(&id).await.status, ResponseStatus::Cancelled);
    let ticket = chats.ticket().expect("ticket");
    let (run, history) = chats
        .start_ask(ticket, Some(&started.conversation_id), "?".into())
        .expect("run");
    assert_eq!(history.len(), 1);
    chats.cancel(run.request_id());
    drop(run);

    // Cleared: nothing comes back.
    let run = start();
    let id = run.request_id().to_owned();
    chats.clear();
    run.progress(RunEvent::TextDelta("Late text.".into()));
    run.finish(Ok(answer.clone())).expect_err("cleared");
    assert_eq!(app.outcome(&id).await.status, ResponseStatus::Cancelled);
    assert_eq!(app.events_of(&id).len(), 1, "no late text either");
    assert_eq!(chats.counts(), (0, 0));
    // Nor can the earlier answer be rated any more.
    assert!(chats.rateable(&answer.answer_id).is_none());
}

/// A clear between taking the ticket and starting the run, with everything else the same as
/// before (there and back again): the question belongs to what was cleared, so it isn't sent.
#[tokio::test]
async fn a_ticket_from_before_a_clear_starts_nothing() {
    let anthropic = fake([text("Hi.")]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    let (started, _) = app.answer("First?", None).await;
    let chats = &app.service.chats;
    let ticket = chats.ticket().expect("ticket");
    chats.clear();
    let id = Some(started.conversation_id.as_str());
    for refused in [
        chats.start_ask(ticket, id, "Second?".into()).err(),
        chats.start_ask(ticket, None, "Second?".into()).err(),
        chats.start_once(ticket).err(),
    ] {
        assert_eq!(refused.expect("stale").kind, ErrorKind::CancelledByUser);
    }
    assert_eq!(chats.counts(), (0, 0), "nothing was started");
    assert_eq!(anthropic.calls().len(), 1);
    chats
        .start_once(chats.ticket().expect("ticket"))
        .expect("a new one is fine");
}

/// Between a switch and its clear, the comparison with the present already refuses.
#[test]
fn an_answer_for_another_basis_is_dropped_even_before_the_clear() {
    let basis = Arc::new(std::sync::Mutex::new(Some(Basis {
        money: Money::Real,
        mode_epoch: 1,
        account_id: 1,
        revoked: 0,
    })));
    let events = Arc::new(std::sync::Mutex::new(vec![]));
    let seen = events.clone();
    let chats = Chats::new(Arc::new(move |e| {
        seen.lock().expect("lock").push(e.status);
    }));
    // Not set up yet: nothing can be asked.
    assert_eq!(
        chats.ticket().expect_err("no basis").kind,
        ErrorKind::NotConnected
    );
    let current = basis.clone();
    chats.set_basis(Arc::new(move || *current.lock().expect("lock")));
    let before = basis.lock().expect("lock").expect("basis");
    for after in [
        Some(Basis {
            money: Money::Practice,
            ..before
        }),
        Some(Basis {
            mode_epoch: 3,
            ..before
        }),
        Some(Basis {
            account_id: 2,
            ..before
        }),
        Some(Basis {
            revoked: 1,
            ..before
        }),
        None,
    ] {
        *basis.lock().expect("lock") = Some(before);
        let ticket = chats.ticket().expect("ticket");
        let (run, _) = chats
            .start_ask(ticket, None, "?".into())
            .expect("a current ticket");
        *basis.lock().expect("lock") = after;
        run.progress(RunEvent::TextDelta("Late.".into()));
        drop(run);
        assert_eq!(
            events.lock().expect("lock").drain(..).collect::<Vec<_>>(),
            [ResponseStatus::Cancelled]
        );
        // And nothing new starts with the old ticket.
        for refused in [
            chats.start_once(ticket).err(),
            chats.start_ask(ticket, None, "?".into()).err(),
        ] {
            assert_eq!(refused.expect("stale").kind, ErrorKind::CancelledByUser);
        }
    }
}

#[tokio::test]
async fn a_lost_task_still_ends_in_one_error_event() {
    let app = CoachApp::new(fake([]), Money::Real).await;
    let chats = &app.service.chats;
    let ticket = chats.ticket().expect("ticket");
    let (run, _) = chats.start_ask(ticket, None, "?".into()).expect("run");
    let id = run.request_id().to_owned();
    drop(run);
    let event = app.outcome(&id).await;
    assert_eq!(event.status, ResponseStatus::Error);
    assert_eq!(event.error.expect("error").message, MSG_UNAVAILABLE);
    assert_eq!(chats.counts().1, 0);
}

/// The same account again keeps the conversation; only a real change clears it.
#[tokio::test]
async fn selecting_the_same_account_clears_nothing() {
    let app = CoachApp::new(fake([text("Yes."), text("Still.")]), Money::Real).await;
    let (first, _) = app.answer("There?", None).await;
    let state = app.session.select_account(ACCOUNT).expect("same");
    assert!(matches!(state, SessionState::Connected { .. }));
    let (again, _) = app.answer("Still?", Some(&first.conversation_id)).await;
    assert_eq!(again.conversation_id, first.conversation_id);
}

// ---------------------------------------------------------------------------------------
// Consent, cap, identifiers
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn a_coach_that_is_off_gives_no_answer_not_even_a_stored_one() {
    let term = crate::learn::glossary().expect("glossary")[0].id.clone();
    let anthropic = fake([text("A word."), Reply::json(form())]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    app.service.explain_term(&term).await.expect("term");
    app.service
        .company_summary(APPLE, false)
        .await
        .expect("summary");
    // At the cap the stored answers are still shown: nothing is sent.
    app.spend_all();
    let cached = app.service.explain_term(&term).await.expect("stored");
    assert!(cached.cached);
    let cached = app
        .service
        .company_summary(APPLE, false)
        .await
        .expect("stored");
    assert!(cached.cached);
    assert_eq!(cached.cost_usd, "0.0000");
    let err = app
        .service
        .company_summary(APPLE, true)
        .await
        .expect_err("over the cap");
    assert_eq!(err.kind, ErrorKind::Blocked);
    assert!(err.message.contains("coach limit"), "{}", err.message);
    // A question's cap error is its final event, not an error of the command.
    let started = app.ask("Hello?", None).await;
    let event = app.outcome(&started.request_id).await;
    assert_eq!(event.status, ResponseStatus::Error);
    let error = event.error.expect("error");
    assert_eq!(error.kind, ErrorKind::Blocked);
    assert!(error.message.contains("coach limit"), "{}", error.message);

    app.service.opt_out().await.expect("opt out");
    let before = app.events.lock().expect("lock").len();
    for err in [
        app.service.explain_term(&term).await.map(drop),
        app.service.company_summary(APPLE, false).await.map(drop),
        app.try_ask("Hello?", None).await.map(drop),
        // Off comes first, so nothing else is said about the request.
        app.service.explain_term("no-such-word").await.map(drop),
        app.try_ask("", None).await.map(drop),
    ] {
        let err = err.expect_err("off");
        assert_eq!(
            (err.kind, err.message.as_str()),
            (ErrorKind::Blocked, MSG_COACH_OFF)
        );
    }
    assert_eq!(app.events.lock().expect("lock").len(), before);
    assert_eq!(anthropic.calls().len(), 2);
}

/// UI_SPEC §10.10, C-6: names and numbers are taken out of the local data, for every account
/// the app knows. (The question itself goes as typed.)
#[tokio::test]
async fn no_account_name_or_number_the_app_knows_is_ever_sent() {
    for (money, row_money) in [
        (Money::Real, JournalMoney::Real),
        (Money::Practice, JournalMoney::Practice),
    ] {
        let calls: Vec<Value> = ["get_holdings", "get_plan", "get_journal"]
            .iter()
            .map(|n| json!({ "type": "tool_use", "id": format!("t_{n}"), "name": n, "input": {} }))
            .collect();
        let anthropic = fake([
            Reply::content("tool_use", json!(calls)),
            text("OK."),
            text("Bye."),
        ]);
        let app = CoachApp::new(anthropic.clone(), money).await;
        let note = format!(
            "Note by {HOLDER} (Casey Holder Trust, CHolder, 777001): {ACCOUNT}, {OTHER_ACCOUNT}, \
             {OLD_ACCOUNT}."
        );
        let row = journal_row(row_money, "AAPL", APPLE, &note);
        db::insert_journal_entry(&app.db, &row).expect("journal");
        let (first, _) = app.answer("How am I doing?", None).await;
        app.answer("And now?", Some(&first.conversation_id)).await;
        let bodies: Vec<String> = anthropic.calls().iter().map(Value::to_string).collect();
        assert_eq!(bodies.len(), 3);
        assert!(
            bodies[1].contains(
                "Note by (removed) ((removed), (removed), (removed)): (removed), (removed), \
                 (removed)."
            ),
            "{}",
            bodies[1]
        );
        for body in &bodies {
            let numbers = [OTHER_ACCOUNT, OLD_ACCOUNT, 777_001].map(|n| n.to_string());
            let mut secrets: Vec<&str> = numbers.iter().map(String::as_str).collect();
            secrets.extend(SECRETS);
            secrets.extend(["Casey", "CHolder", COACH_KEY, JWT]);
            for secret in secrets {
                assert!(!body.contains(secret), "{money:?}: {secret}");
            }
        }
    }
}

/// Not knowing the names is a reason to send nothing.
#[tokio::test]
async fn unreadable_account_names_send_nothing() {
    let anthropic = fake([]);
    let app = CoachApp::new(anthropic.clone(), Money::Practice).await;
    let all = |service: Arc<CoachService>| async move {
        let ask = crate::testing::coach_app::request("Hello?", None);
        [
            service.ask(ask).await.map(drop),
            service.company_summary(APPLE, false).await.map(drop),
        ]
    };
    let with = |accounts: AccountsFn, db: Arc<Db>| {
        let s = &app.service;
        Arc::new(CoachService {
            gate: s.gate.clone(),
            chats: s.chats.clone(),
            api: s.api.clone(),
            db,
            accounts,
            core_funds: s.core_funds.clone(),
            clock: s.clock.clone(),
            start_delay: Duration::ZERO,
        })
    };
    let unreadable: AccountsFn = Arc::new(|| Err(AppError::internal("poisoned")));
    for result in all(with(unreadable, app.db.clone())).await {
        assert_eq!(result.expect_err("refused").kind, ErrorKind::Internal);
    }
    // Another key's accounts arrived in between: the selected one isn't among them.
    let other: AccountsFn = Arc::new(|| {
        Ok(KnownAccounts {
            accounts: vec![],
            saved: None,
        })
    });
    for result in all(with(other, app.db.clone())).await {
        assert_eq!(result.expect_err("refused").kind, ErrorKind::NotConnected);
    }
    // The local rows can't be read.
    app.db
        .execute_batch_for_test("ALTER TABLE unknown_orders RENAME TO gone")
        .expect("rename");
    let accounts = app.service.accounts.clone();
    for result in all(with(accounts, app.db.clone())).await {
        result.expect_err("refused");
    }
    // Not connected at all.
    app.session.on_unauthorized();
    for result in all(app.service.clone()).await {
        assert_eq!(result.expect_err("refused").kind, ErrorKind::NotConnected);
    }
    assert_eq!(anthropic.requests(), 0);
    assert!(app.events.lock().expect("lock").is_empty());
}

/// SAFETY.md C-1 with the events: neither key is in a result, an event or the database.
#[tokio::test]
async fn c1_no_key_in_any_answer_event_or_row() {
    let replies = [text("Hi."), Reply::status(401), Reply::json(form())];
    let app = CoachApp::new(fake(replies), Money::Real).await;
    let mut seen = vec![];
    let (_, answer) = app.answer("Hello?", None).await;
    seen.push(serde_json::to_string(&answer).expect("json"));
    let rejected = app.ask("Hello?", None).await;
    let event = app.outcome(&rejected.request_id).await;
    assert_eq!(event.status, ResponseStatus::Error);
    let summary = app.service.company_summary(APPLE, false).await;
    seen.push(serde_json::to_string(&summary.expect("summary")).expect("json"));
    for e in app.events.lock().expect("lock").iter() {
        seen.push(serde_json::to_string(e).expect("json"));
    }
    seen.push(format!("{:?}", app.cache_rows()));
    assert!(seen.len() > 5);
    for text in seen {
        for key in [COACH_KEY, "sk-ant", JWT] {
            assert!(!text.contains(key), "{text}");
        }
    }
}

// ---------------------------------------------------------------------------------------
// coach_explain_term, coach_company_summary
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn explain_term_needs_a_glossary_word_and_is_kept_30_days() {
    let terms = crate::learn::glossary().expect("glossary");
    let (term, other) = (terms[0].id.clone(), terms[1].id.clone());
    let anthropic = fake([text("One."), text("Other."), text("Later.")]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    let err = app.service.explain_term("no-such-word").await;
    validation(&err.expect_err("unknown"), "termId");
    assert!(anthropic.calls().is_empty());

    let first = app.service.explain_term(&term).await.expect("answer");
    assert_eq!((first.text.as_str(), first.cached), ("One.", false));
    assert_eq!(
        app.service.explain_term(&other).await.expect("a").text,
        "Other."
    );
    // Not about the user: the same answer for other money and another account.
    app.set_money(Money::Practice).await;
    app.session.select_account(OTHER_ACCOUNT).expect("switch");
    app.days_later.store(29, Ordering::SeqCst);
    let again = app.service.explain_term(&term).await.expect("stored");
    assert_eq!((again.text.as_str(), again.cached), ("One.", true));
    assert_eq!(again.answer_id, first.answer_id);
    app.days_later.store(31, Ordering::SeqCst);
    assert_eq!(
        app.service.explain_term(&term).await.expect("a").text,
        "Later."
    );
    assert!(app.events.lock().expect("lock").is_empty(), "no events");
}

#[tokio::test]
async fn company_summary_has_the_five_sections_and_is_kept_for_the_day() {
    let newer = |what: &str| {
        let mut form = form();
        form["what_it_does"] = json!(what);
        Reply::json(form)
    };
    let anthropic = fake([newer("First."), newer("Again."), newer("Next day.")]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    let err = app.service.company_summary("AAPL", false).await;
    validation(&err.expect_err("not an id"), "instrumentId");

    let first = app.service.company_summary(APPLE, false).await.expect("a");
    let titles: Vec<&str> = first
        .text
        .lines()
        .filter_map(|l| l.strip_prefix("### "))
        .collect();
    assert_eq!(
        titles,
        [
            "What it does",
            "How it makes money",
            "Biggest risks",
            "Recent results",
            "Price compared with similar companies"
        ]
    );
    assert_eq!(first.text.matches("\n- ").count(), 3);
    let body = &anthropic.calls()[0];
    assert_eq!(body["output_config"]["format"]["type"], "json_schema");
    assert!(body["messages"].to_string().contains(APPLE));

    let upper = APPLE.to_ascii_uppercase();
    let hit = app.service.company_summary(&upper, false).await.expect("a");
    assert!(hit.cached && hit.answer_id == first.answer_id);
    let fresh = app.service.company_summary(APPLE, true).await.expect("a");
    assert!(fresh.text.contains("Again.") && !fresh.cached);

    // It is about the company only: other money, another account or a new plan doesn't pay
    // for it again.
    app.set_money(Money::Practice).await;
    let practice = app.service.company_summary(APPLE, false).await.expect("a");
    assert!(practice.cached && practice.text.contains("Again."));
    app.set_money(Money::Real).await;
    app.session.select_account(OTHER_ACCOUNT).expect("switch");
    let other = app.service.company_summary(APPLE, false).await.expect("a");
    assert!(other.cached && other.text.contains("Again."));
    let plans = crate::guided::plan::get_plans(&app.db).expect("plans");
    let now = crate::testing::fake_reads::now();
    let draft = crate::guided::plan::save_draft(&app.db, &plans.accepted.expect("plan").plan, now)
        .expect("draft");
    crate::guided::plan::accept(&app.db, draft.version, &draft.created_at, now).expect("accept");
    let planned = app.service.company_summary(APPLE, false).await.expect("a");
    assert!(planned.cached && planned.text.contains("Again."));
    app.days_later.store(1, Ordering::SeqCst);
    let next = app.service.company_summary(APPLE, false).await.expect("a");
    assert!(next.text.contains("Next day.") && !next.cached);
}

/// Nothing about the user goes along with a question that isn't about them, not even whether
/// they use practice or real money.
#[tokio::test]
async fn the_kind_of_money_is_only_sent_where_the_answer_depends_on_it() {
    let anthropic = fake([text("A fund."), Reply::json(form()), text("Yes.")]);
    let app = CoachApp::new(anthropic.clone(), Money::Practice).await;
    let term = crate::learn::glossary().expect("glossary")[0].id.clone();
    app.service.explain_term(&term).await.expect("answer");
    app.service.company_summary(APPLE, false).await.expect("ok");
    app.answer("Am I on plan?", None).await;
    let calls = anthropic.calls();
    for body in &calls[..2] {
        let messages = body["messages"].to_string();
        assert!(
            !messages.contains("money") && !messages.contains("practice"),
            "{messages}"
        );
    }
    assert!(calls[0]["messages"].to_string().contains(&term));
    let ask = calls[2]["messages"].to_string();
    assert!(ask.contains(r#"\"money\":\"practice\""#), "{ask}");
}

/// The answer arrives as a stream, so it may take longer than a whole reply is given, but
/// the screen gets it only when it is complete.
#[tokio::test]
async fn a_company_summary_is_streamed_inside_rust_only() {
    let api = Arc::new(StreamOnly(FakeAnthropic::new().script([
        Reply::tool_use("get_quote", json!({ "instrument_id": APPLE })),
        Reply::json(form()),
    ])));
    let app = CoachApp::new(api.clone(), Money::Real).await;
    let done = app.service.company_summary(APPLE, false).await.expect("ok");
    assert!(done.text.contains("It makes phones."));
    assert_eq!(api.0.calls().len(), 2);
    assert!(app.events.lock().expect("lock").is_empty());
}

/// Fails every request that waits for the whole reply.
struct StreamOnly(FakeAnthropic);

#[async_trait::async_trait]
impl AnthropicApi for StreamOnly {
    async fn messages(&self, _: Value, _: Duration) -> Result<MessagesResponse, CoachError> {
        Err(CoachError::Timeout)
    }
    async fn messages_stream(
        &self,
        body: Value,
        tx: mpsc::Sender<StreamEvent>,
    ) -> Result<MessagesResponse, CoachError> {
        self.0.messages_stream(body, tx).await
    }
    async fn count_tokens(&self, body: Value) -> Result<u64, CoachError> {
        self.0.count_tokens(body).await
    }
    async fn validate_key(&self, key: &secrecy::SecretString) -> Result<(), CoachError> {
        self.0.validate_key(key).await
    }
}

#[tokio::test]
async fn an_unusable_company_summary_is_an_error_and_isnt_kept() {
    let mut missing = form();
    missing
        .as_object_mut()
        .expect("object")
        .remove("recent_results");
    let mut two_risks = form();
    two_risks["biggest_risks"]["third"] = json!("");
    let replies = [
        Reply::json(missing),
        Reply::json(two_risks),
        Reply::json(json!({ "sections": [] })),
        text("Here it is: {"),
        Reply::json(form()),
    ];
    let count = replies.len();
    let anthropic = fake(replies);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    for _ in 1..count {
        let err = app.service.company_summary(APPLE, false).await;
        let err = err.expect_err("unusable");
        assert_eq!(
            (err.kind, err.message.as_str()),
            (ErrorKind::Internal, MSG_UNAVAILABLE)
        );
        assert!(app.cache_rows().is_empty());
    }
    app.service.company_summary(APPLE, false).await.expect("ok");
    assert_eq!(app.cache_rows().len(), 1);
}

// ---------------------------------------------------------------------------------------
// coach_feedback
// ---------------------------------------------------------------------------------------

#[tokio::test]
async fn feedback_stays_local_and_never_keeps_what_was_said() {
    let anthropic = fake([
        Reply::json(form()),
        text("Private answer."),
        text("Another one."),
    ]);
    let app = CoachApp::new(anthropic.clone(), Money::Real).await;
    let stored = app.service.company_summary(APPLE, false).await.expect("a");
    let (_, asked) = app.answer("Private question", None).await;
    let (_, unrated) = app.answer("Another question", None).await;
    let rate = |id: &str, rating, comment: Option<&str>| {
        app.service
            .feedback(id.to_owned(), rating, comment.map(str::to_owned))
    };

    rate(&stored.answer_id, Rating::Up, Some("  Clear. "))
        .await
        .expect("rated");
    rate(&asked.answer_id, Rating::Up, None).await.expect("ok");
    rate(&asked.answer_id, Rating::Down, Some("Too long"))
        .await
        .expect("changed");
    let rows = app.cache_rows();
    assert_eq!(rows.len(), 2, "one row for each rated answer");
    let of = |id: &str| rows.iter().find(|r| r.1.contains(id)).expect("row").clone();
    let row = of(&stored.answer_id);
    assert_eq!(row.2.as_deref(), Some("up"));
    assert_eq!(row.3.as_deref(), Some("Clear."));
    let row = of(&asked.answer_id);
    assert_eq!(row.0, format!("feedback:{}", asked.answer_id));
    assert_eq!(row.1, json!({ "answerId": asked.answer_id }).to_string());
    assert_eq!(row.2.as_deref(), Some("down"));
    assert_eq!(row.3.as_deref(), Some("Too long"));
    assert!(!format!("{rows:?}").contains("Private"));

    // The stored answer is still served, and the rating isn't taken for an answer.
    let hit = app.service.company_summary(APPLE, false).await.expect("a");
    assert!(hit.cached);

    // Also while the coach is off; what opting out forgot can't be rated any more.
    app.service.opt_out().await.expect("opt out");
    rate(&stored.answer_id, Rating::Down, None)
        .await
        .expect("ok");
    for id in [unrated.answer_id.as_str(), "no-such-answer", ""] {
        let err = rate(id, Rating::Up, None).await.expect_err("unknown");
        validation(&err, "answerId");
    }
    let long = "x".repeat(MAX_COMMENT_CHARS + 1);
    let err = rate(&stored.answer_id, Rating::Up, Some(&long)).await;
    validation(&err.expect_err("too long"), "comment");
    assert_eq!(app.cache_rows().len(), 2);
    assert_eq!(anthropic.calls().len(), 3, "nothing was sent for feedback");
}

/// `coach_ask` end to end over HTTP against `mock/coach.mjs`, then the cached routes.
#[cfg(not(feature = "prod"))]
#[tokio::test]
#[ignore = "needs the local mock (pnpm mock:state)"]
async fn coach_ask_mock_smoke() {
    let key = Arc::new(|| Some("test".to_owned().into()));
    let client = Arc::new(crate::coach::AnthropicClient::new(key).expect("client"));
    let app = CoachApp::with_start_delay(client, Money::Real, START_DELAY).await;
    let (started, answer) = app.answer("What is this?", None).await;
    assert!(!answer.text.trim().is_empty());
    let events = app.events_of(&started.request_id);
    let shown: String = events
        .iter()
        .filter_map(|e| e.text_delta.as_deref())
        .collect();
    assert!(!shown.is_empty() && !shown.contains("{{") && !shown.contains("[["));
    let (next, _) = app
        .answer("And what else?", Some(&started.conversation_id))
        .await;
    assert_eq!(next.conversation_id, started.conversation_id);

    let summary = app
        .service
        .company_summary(APPLE, false)
        .await
        .expect("summary");
    assert_eq!(summary.text.matches("### ").count(), 5, "{}", summary.text);
    let term = crate::learn::glossary().expect("glossary")[0].id.clone();
    app.service.explain_term(&term).await.expect("term");
}
