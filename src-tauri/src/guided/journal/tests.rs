//! Journal tests (N3-04): entries, the immutable fields, listing, and outcomes following
//! the submit result, reconciliation, fills and practice orders. SQLite in memory only.

use std::collections::HashSet;

use chrono::TimeZone;
use rust_decimal_macros::dec;
use serde_json::json;

use super::*;
use crate::db::UnknownState;
use crate::error::ErrorKind;
use crate::orders::draft::tests::limit_buy;
use crate::paper::ledger::{NewPaperOrder, PaperOrderType, PaperSide, PaperTimeInForce};
use crate::testing::fake_api::AAPL_ID;

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 10, 15, 0, 0)
        .single()
        .expect("time")
}

fn db() -> Db {
    Db::open_in_memory().expect("db")
}

fn aapl_draft() -> OrderDraft {
    OrderDraft {
        instrument_id: Some(AAPL_ID.to_string()),
        ..limit_buy()
    }
}

fn real_seed() -> TradeSeed {
    test_seed("plan-1", Money::Real, &aapl_draft())
}

/// The entry of a batch with one trade.
fn write_trade(
    db: &Db,
    seed: &TradeSeed,
    account_id: Option<i64>,
    ids: Vec<String>,
    now: DateTime<Utc>,
) -> Result<String, AppError> {
    let ready: Vec<_> = ids
        .into_iter()
        .map(|id| (seed.draft.draft_id.clone(), id))
        .collect();
    let written = write_trades(db, std::slice::from_ref(seed), account_id, &ready, now)?;
    assert_eq!(written.len(), 1);
    Ok(written[0].id.clone())
}

fn entry(db: &Db, id: &str) -> JournalRow {
    db::get_journal_entry(db, id).expect("get").expect("exists")
}

#[test]
fn journal_trade_entry_carries_the_plan_and_serialises_per_ipc() {
    let db = db();
    let id =
        write_trade(&db, &real_seed(), Some(19816), vec!["ip-1".into()], now()).expect("written");
    let row = entry(&db, &id);
    assert_eq!(row.outcome, Some(JournalOutcome::Submitted));
    let v = serde_json::to_value(JournalEntry::of(row).expect("view")).expect("json");
    assert_eq!(v["money"], "real");
    assert_eq!(v["kind"], "trade");
    assert_eq!(v["instrumentId"], AAPL_ID);
    assert_eq!(v["side"], "BUY");
    assert_eq!(v["reason"], "core_plan");
    assert_eq!(v["reasonNote"], "monthly buy");
    assert_eq!(v["facts"][0]["kind"], "fits_plan");
    assert_eq!(v["priceAtTime"], "190.01");
    assert_eq!(v["estimatedAmount"], "954.85");
    assert_eq!(v["planVersion"], 2);
    assert_eq!(v["clientOrderIds"], json!(["ip-1"]));
    assert_eq!(v["outcome"], "submitted");
    assert!(v.get("brokerOrderIds").is_none(), "internal only");
    assert!(v.get("note").is_none());

    // Practice entries have no account.
    let practice = test_seed("plan-2", Money::Practice, &aapl_draft());
    let id = write_trade(&db, &practice, Some(19816), vec!["pp-1".into()], now()).expect("w");
    assert_eq!(entry(&db, &id).account_id, None);
    assert_eq!(entry(&db, &id).money, JournalMoney::Practice);
}

/// `journal_update` changes only the user's own text: reason, facts, prices, links and
/// the outcome stay as written, and a patch naming any of them is refused when read.
#[test]
fn journal_update_cannot_change_reason_facts_or_prices() {
    let db = db();
    let id =
        write_trade(&db, &real_seed(), Some(19816), vec!["ip-1".into()], now()).expect("written");
    let before = entry(&db, &id);

    for field in [
        "reason",
        "reasonNote",
        "facts",
        "priceAtTime",
        "quantity",
        "estimatedAmount",
        "clientOrderIds",
        "outcome",
        "planVersion",
    ] {
        let mut patch = json!({ "note": "fine" });
        patch[field] = json!("changed");
        assert!(
            serde_json::from_value::<JournalPatch>(patch).is_err(),
            "{field} is refused"
        );
    }

    let patch: JournalPatch =
        serde_json::from_value(json!({ "note": " Bought on plan. ", "outcomeNote": "Held." }))
            .expect("patch");
    let later = now() + Duration::days(3);
    let got = update(&db, &id, &patch, later).expect("updated");
    assert_eq!(got.note.as_deref(), Some("Bought on plan."));
    assert_eq!(got.outcome_note.as_deref(), Some("Held."));
    let after = entry(&db, &id);
    assert_eq!(after.reason, before.reason);
    assert_eq!(after.reason_note, before.reason_note);
    assert_eq!(after.facts_json, before.facts_json);
    assert_eq!(after.price_at_time, before.price_at_time);
    assert_eq!(after.quantity, before.quantity);
    assert_eq!(after.estimated_amount, before.estimated_amount);
    assert_eq!(after.client_order_ids, before.client_order_ids);
    assert_eq!(after.outcome, before.outcome);
    assert_eq!(after.created_at, before.created_at);
    assert_eq!(after.updated_at, later);

    // An empty text clears it; too long is refused; an unknown id is refused.
    let clear: JournalPatch = serde_json::from_value(json!({ "outcomeNote": "" })).expect("p");
    let got = update(&db, &id, &clear, later).expect("cleared");
    assert_eq!(got.outcome_note, None);
    assert_eq!(got.note.as_deref(), Some("Bought on plan."), "left alone");
    let long = JournalPatch {
        note: Some("x".repeat(2001)),
        outcome_note: None,
    };
    let err = update(&db, &id, &long, later).expect_err("long");
    assert_eq!(err.kind, ErrorKind::Validation);
    assert_eq!(
        err.details
            .as_ref()
            .and_then(|d| d.get("note"))
            .map(String::as_str),
        Some(MSG_TEXT_TOO_LONG)
    );
    let err = update(&db, "nope", &patch, later).expect_err("missing");
    assert_eq!(err.message, MSG_NO_ENTRY);
}

#[test]
fn journal_add_notes_and_list_newest_first_in_pages() {
    let db = db();
    let bad = NewNote {
        money: Money::Practice,
        instrument_id: None,
        note: "   ".into(),
    };
    assert_eq!(
        add_note(&db, &bad, now()).expect_err("empty").kind,
        ErrorKind::Validation
    );
    let long = NewNote {
        note: "x".repeat(2001),
        ..bad.clone()
    };
    assert_eq!(
        add_note(&db, &long, now()).expect_err("long").kind,
        ErrorKind::Validation
    );
    let bad_id = NewNote {
        instrument_id: Some("../x".into()),
        note: "hi".into(),
        ..bad.clone()
    };
    assert_eq!(
        add_note(&db, &bad_id, now()).expect_err("id").kind,
        ErrorKind::Validation
    );

    let mut ids = Vec::new();
    for n in 0..55 {
        let e = add_note(
            &db,
            &NewNote {
                money: if n % 5 == 0 {
                    Money::Real
                } else {
                    Money::Practice
                },
                instrument_id: (n == 3).then(|| AAPL_ID.to_string()),
                note: format!("note {n}"),
            },
            now() + Duration::minutes(n),
        )
        .expect("added");
        assert_eq!(e.kind, EntryKind::Note);
        assert_eq!(e.outcome, None);
        ids.push(e.id);
    }
    let v = serde_json::to_value(entry_view(&db, &ids[0])).expect("json");
    assert!(v["outcome"].is_null(), "notes have outcome null");

    let first = list(&db, &JournalFilter::default()).expect("page 1");
    assert_eq!(first.items.len(), 50);
    assert_eq!(
        first.items[0].note.as_deref(),
        Some("note 54"),
        "newest first"
    );
    let token = first.next_page_token.clone().expect("more");
    let second = list(
        &db,
        &JournalFilter {
            page_token: Some(token),
            ..Default::default()
        },
    )
    .expect("page 2");
    assert_eq!(second.items.len(), 5);
    assert_eq!(second.items[4].note.as_deref(), Some("note 0"));
    assert!(second.next_page_token.is_none());

    let real = list(
        &db,
        &JournalFilter {
            money: Some(Money::Real),
            ..Default::default()
        },
    )
    .expect("real");
    assert_eq!(real.items.len(), 11);
    let aapl = list(
        &db,
        &JournalFilter {
            instrument_id: Some(AAPL_ID.into()),
            ..Default::default()
        },
    )
    .expect("aapl");
    assert_eq!(aapl.items.len(), 1);
    // `from` / `to` by RFC 3339 (to exclusive) and by New York date.
    let window = list(
        &db,
        &JournalFilter {
            from: Some(db::ts(now() + Duration::minutes(10))),
            to: Some(db::ts(now() + Duration::minutes(12))),
            ..Default::default()
        },
    )
    .expect("window");
    assert_eq!(window.items.len(), 2);
    let day = list(
        &db,
        &JournalFilter {
            from: Some("2026-12-10".into()),
            to: Some("2026-12-10".into()),
            ..Default::default()
        },
    )
    .expect("day");
    assert_eq!(day.items.len(), 50, "all 55 that day, first page");
    let none = list(
        &db,
        &JournalFilter {
            to: Some("2026-12-09".into()),
            ..Default::default()
        },
    )
    .expect("before");
    assert!(none.items.is_empty());
    for bad in [
        JournalFilter {
            page_token: Some("x".into()),
            ..Default::default()
        },
        JournalFilter {
            from: Some("yesterday".into()),
            ..Default::default()
        },
    ] {
        assert_eq!(
            list(&db, &bad).expect_err("bad").kind,
            ErrorKind::Validation
        );
    }
    // A note's own text can't be emptied.
    let clear = JournalPatch {
        note: Some(String::new()),
        outcome_note: None,
    };
    assert_eq!(
        update(&db, &ids[0], &clear, now()).expect_err("empty").kind,
        ErrorKind::Validation
    );
}

fn entry_view(db: &Db, id: &str) -> JournalEntry {
    JournalEntry::of(entry(db, id)).expect("view")
}

#[test]
fn journal_real_outcome_follows_the_submit_result() {
    assert_eq!(real_outcome(1, 0), JournalOutcome::Submitted);
    assert_eq!(real_outcome(0, 0), JournalOutcome::NotSent);
    assert_eq!(real_outcome(1, 1), JournalOutcome::Unknown);
    assert_eq!(real_outcome(0, 1), JournalOutcome::Unknown);

    let db = db();
    let id = write_trade(&db, &real_seed(), Some(19816), vec!["ip-1".into()], now()).expect("w");
    assert!(record_real_result(&db, &id, JournalOutcome::Unknown, &[], now()).expect("set"));
    // A later result never overrides it: only reconciliation or a fill moves it on.
    assert!(!record_real_result(&db, &id, JournalOutcome::NotSent, &[], now()).expect("set"));
    assert!(!mark_not_sent(&db, &id, now()).expect("set"));
    assert_eq!(entry(&db, &id).outcome, Some(JournalOutcome::Unknown));
}

fn unknown_row(id: &str, state: UnknownState) -> db::UnknownOrder {
    db::UnknownOrder {
        client_order_id: id.into(),
        account_id: 19816,
        draft_json: "{}".into(),
        request_json: "{}".into(),
        summary: "BUY 1 AAPL".into(),
        state,
        attempts: 0,
        broker_order_id: None,
        last_error: None,
        created_at: now(),
        updated_at: now(),
    }
}

/// Unknown → stays `unknown` while reconciliation hasn't decided (not found leaves it
/// `unknown`); found → `submitted` with the broker id. An interrupted send (`pending_send`
/// at restart) turns `submitted` into `unknown` first.
#[test]
fn journal_unknown_outcome_follows_reconciliation() {
    let db = db();
    let a = write_trade(&db, &real_seed(), Some(19816), vec!["ip-a".into()], now()).expect("w");
    record_real_result(&db, &a, JournalOutcome::Unknown, &[], now()).expect("unknown");
    db::insert_unknown_order(&db, &unknown_row("ip-a", UnknownState::Checking)).expect("row");
    db::transition_unknown_order(
        &db,
        "ip-a",
        &[UnknownState::Checking],
        UnknownState::NotFound,
        None,
        6,
        None,
    )
    .expect("not found");
    assert_eq!(entry(&db, &a).outcome, Some(JournalOutcome::Unknown));
    db::transition_unknown_order(
        &db,
        "ip-a",
        &[UnknownState::NotFound],
        UnknownState::Found,
        Some("cs-1"),
        7,
        None,
    )
    .expect("found");
    let row = entry(&db, &a);
    assert_eq!(row.outcome, Some(JournalOutcome::Submitted));
    assert_eq!(row.broker_order_ids, vec!["cs-1".to_string()]);

    // The app stopped during the send.
    let b = write_trade(&db, &real_seed(), Some(19816), vec!["ip-b".into()], now()).expect("w");
    db::insert_unknown_orders(&db, &[unknown_row("ip-b", UnknownState::PendingSend)])
        .expect("pending");
    db::recover_pending_sends(&db, now()).expect("recover");
    assert_eq!(entry(&db, &b).outcome, Some(JournalOutcome::Unknown));
    assert_eq!(
        entry(&db, &a).outcome,
        Some(JournalOutcome::Submitted),
        "others untouched"
    );
}

/// Fills: an execution of one of the entry's orders (matched by ClearStreet order id,
/// learned from the submit answer or the open-orders list) → `filled`.
#[test]
fn journal_fill_seen_in_order_update_marks_filled() {
    let db = db();
    let a = write_trade(&db, &real_seed(), Some(19816), vec!["ip-a".into()], now()).expect("w");
    record_real_result(&db, &a, JournalOutcome::Submitted, &["cs-a".into()], now()).expect("ok");
    let b = write_trade(&db, &real_seed(), Some(19816), vec!["ip-b".into()], now()).expect("w");
    record_real_result(&db, &b, JournalOutcome::Unknown, &[], now()).expect("unknown");
    let other = write_trade(&db, &real_seed(), Some(1), vec!["ip-c".into()], now()).expect("w");

    // `ip-b` shows up as an open order: its broker id is learned, outcome `submitted`.
    let n = note_real_order_update(
        &db,
        19816,
        &[("ip-b".into(), "cs-b".into())],
        &HashSet::new(),
        now(),
    )
    .expect("noted");
    assert_eq!(n, 1);
    assert_eq!(entry(&db, &b).outcome, Some(JournalOutcome::Submitted));
    assert_eq!(entry(&db, &b).broker_order_ids, vec!["cs-b".to_string()]);

    let executed: HashSet<String> = ["cs-a".to_string(), "cs-b".to_string()].into();
    assert_eq!(
        note_real_order_update(&db, 19816, &[], &executed, now()).expect("noted"),
        2
    );
    assert_eq!(entry(&db, &a).outcome, Some(JournalOutcome::Filled));
    assert_eq!(entry(&db, &b).outcome, Some(JournalOutcome::Filled));
    assert_eq!(
        entry(&db, &other).outcome,
        Some(JournalOutcome::Submitted),
        "another account"
    );
    // Filled is final.
    assert_eq!(
        note_real_order_update(&db, 19816, &[], &executed, now()).expect("noted"),
        0
    );
}

fn paper_order(db: &Db, id: &str, limit: &str) {
    ledger::place_order_with_id(
        db,
        id,
        &NewPaperOrder {
            draft_json: "{}".into(),
            instrument_id: AAPL_ID.into(),
            symbol: "AAPL".into(),
            side: PaperSide::Buy,
            quantity: dec!(1),
            order_type: PaperOrderType::Limit,
            limit_price: Some(limit.parse().expect("limit")),
            time_in_force: PaperTimeInForce::Day,
            guided_plan_id: Some("plan-p".into()),
        },
        now(),
    )
    .expect("placed");
}

/// Practice entries follow their paper orders: open → stays `submitted`; filled →
/// `filled`; cancelled/expired → `cancelled`; rejected → `not_sent`; orders not placed
/// yet → left alone.
#[test]
fn journal_practice_outcome_follows_paper_orders() {
    let db = db();
    ledger::create_account(&db, dec!(10000), now()).expect("account");
    let seed = test_seed("plan-p", Money::Practice, &aapl_draft());
    let filled = write_trade(&db, &seed, None, vec!["pp-1".into()], now()).expect("w");
    let cancelled = write_trade(&db, &seed, None, vec!["pp-2".into()], now()).expect("w");
    let resting = write_trade(&db, &seed, None, vec!["pp-3".into()], now()).expect("w");
    let not_placed = write_trade(&db, &seed, None, vec!["pp-4".into()], now()).expect("w");
    for (id, limit) in [("pp-1", "150"), ("pp-2", "150"), ("pp-3", "150")] {
        paper_order(&db, id, limit);
    }
    assert_eq!(sync_practice(&db, now()).expect("sync"), 0, "all open");
    ledger::fill_order(&db, "pp-1", dec!(149), now()).expect("fill");
    ledger::close_order(&db, "pp-2", PaperOrderStatus::Cancelled, None, now()).expect("cancel");
    assert_eq!(sync_practice(&db, now()).expect("sync"), 2);
    assert_eq!(entry(&db, &filled).outcome, Some(JournalOutcome::Filled));
    assert_eq!(
        entry(&db, &cancelled).outcome,
        Some(JournalOutcome::Cancelled)
    );
    assert_eq!(
        entry(&db, &resting).outcome,
        Some(JournalOutcome::Submitted)
    );
    assert_eq!(
        entry(&db, &not_placed).outcome,
        Some(JournalOutcome::Submitted)
    );

    let rejected = write_trade(&db, &seed, None, vec!["pp-5".into()], now()).expect("w");
    ledger::insert_rejected_order(
        &db,
        "pp-5",
        &NewPaperOrder {
            draft_json: "{}".into(),
            instrument_id: AAPL_ID.into(),
            symbol: "AAPL".into(),
            side: PaperSide::Buy,
            quantity: dec!(1),
            order_type: PaperOrderType::Market,
            limit_price: None,
            time_in_force: PaperTimeInForce::Day,
            guided_plan_id: None,
        },
        "No live price right now.",
        now(),
    )
    .expect("rejected");
    sync_practice(&db, now()).expect("sync");
    assert_eq!(entry(&db, &rejected).outcome, Some(JournalOutcome::NotSent));
}

#[test]
fn journal_trade_reason_labels_match_ui_spec() {
    assert_eq!(TradeReason::CorePlan.label(), "It's part of my core plan");
    assert_eq!(
        TradeReason::LongTermBelief.label(),
        "I believe in the company long-term"
    );
    assert_eq!(TradeReason::Rebalancing.label(), "Rebalancing to my plan");
    assert_eq!(TradeReason::Recommended.label(), "Someone recommended it");
    assert_eq!(TradeReason::GoingUpFast.label(), "It's going up fast");
    assert_eq!(TradeReason::NeedCash.label(), "I need the cash");
    assert_eq!(
        TradeReason::ThesisChanged.label(),
        "My reason for owning it changed"
    );
    assert_eq!(TradeReason::Other.label(), "Other");
    for r in [
        TradeReason::CorePlan,
        TradeReason::LongTermBelief,
        TradeReason::Rebalancing,
        TradeReason::Recommended,
        TradeReason::GoingUpFast,
        TradeReason::NeedCash,
        TradeReason::ThesisChanged,
        TradeReason::Other,
    ] {
        assert_eq!(
            serde_json::to_value(r).expect("json"),
            json!(r.as_str()),
            "stored text is the wire value"
        );
        assert_eq!(TradeReason::parse(r.as_str()), Some(r));
    }
}

/// Review fix 4: an entry written right before the app stopped (killed between the entry
/// write and the `submit_started` audit row or the `pending_send` rows) is `not_sent` at
/// the next start. Any trace of a send (pending/unknown row, broker id, finished submit
/// audit row) leaves it alone.
#[test]
fn journal_entry_stranded_before_sending_is_not_sent_at_startup() {
    let db = db();
    let later = now() + Duration::seconds(1);
    let audit_row = |ids: &[&str], finished: Option<&str>| {
        let id = db::audit(
            &db,
            &db::AuditEntry {
                at: later,
                account_id: Some(19816),
                action: db::AuditAction::SubmitStarted,
                token: Some("t".into()),
                client_ids: ids.iter().map(|s| s.to_string()).collect(),
                summary: None,
            },
        )
        .expect("audit");
        if let Some(outcome) = finished {
            db::audit_outcome(&db, id, outcome, None, None).expect("finish");
        }
    };
    let w = |client: &str| {
        write_trade(&db, &real_seed(), Some(19816), vec![client.into()], now()).expect("w")
    };
    // Killed before the audit row.
    let no_audit = w("ip-a");
    // Killed after the audit row started, before `pending_send`.
    let started = w("ip-b");
    audit_row(&["ip-b"], None);
    // Sent, but recording the outcome on the entry failed: the audit row was finished.
    let sent = w("ip-c");
    audit_row(&["ip-c"], Some("ok"));
    // Killed during the send: its `pending_send` row makes it `unknown` instead.
    let pending = w("ip-d");
    db::insert_unknown_orders(&db, &[unknown_row("ip-d", UnknownState::PendingSend)])
        .expect("pending");
    // Accepted (broker id known).
    let accepted = w("ip-e");
    record_real_result(
        &db,
        &accepted,
        JournalOutcome::Submitted,
        &["cs-e".into()],
        now(),
    )
    .expect("ok");

    db::recover_pending_sends(&db, later).expect("recover");
    assert_eq!(entry(&db, &no_audit).outcome, Some(JournalOutcome::NotSent));
    assert_eq!(entry(&db, &started).outcome, Some(JournalOutcome::NotSent));
    assert_eq!(entry(&db, &sent).outcome, Some(JournalOutcome::Submitted));
    assert_eq!(entry(&db, &pending).outcome, Some(JournalOutcome::Unknown));
    assert_eq!(
        entry(&db, &accepted).outcome,
        Some(JournalOutcome::Submitted)
    );
    // A second start changes nothing more.
    db::recover_pending_sends(&db, later).expect("again");
    assert_eq!(entry(&db, &sent).outcome, Some(JournalOutcome::Submitted));
    assert_eq!(entry(&db, &pending).outcome, Some(JournalOutcome::Unknown));
}

/// Review nit: the `order-update` rescan is bounded: entries older than
/// `WAITING_RESCAN_DAYS` are no longer looked at, and at most `WAITING_RESCAN_MAX` are.
#[test]
fn journal_rescan_is_bounded_to_recent_entries() {
    let db = db();
    let old_at = now() - Duration::days(WAITING_RESCAN_DAYS) - Duration::seconds(1);
    let old = write_trade(
        &db,
        &real_seed(),
        Some(19816),
        vec!["ip-old".into()],
        old_at,
    )
    .expect("w");
    record_real_result(
        &db,
        &old,
        JournalOutcome::Submitted,
        &["cs-old".into()],
        old_at,
    )
    .expect("ok");
    let new = write_trade(&db, &real_seed(), Some(19816), vec!["ip-new".into()], now()).expect("w");
    record_real_result(
        &db,
        &new,
        JournalOutcome::Submitted,
        &["cs-new".into()],
        now(),
    )
    .expect("ok");
    let executed: HashSet<String> = ["cs-old".to_string(), "cs-new".to_string()].into();
    assert_eq!(
        note_real_order_update(&db, 19816, &[], &executed, now()).expect("noted"),
        1
    );
    assert_eq!(entry(&db, &new).outcome, Some(JournalOutcome::Filled));
    assert_eq!(entry(&db, &old).outcome, Some(JournalOutcome::Submitted));

    let waiting = db::journal_trades_waiting(
        &db,
        JournalMoney::Real,
        &[JournalOutcome::Submitted],
        None,
        old_at - Duration::days(1),
        1,
    )
    .expect("waiting");
    assert_eq!(waiting.len(), 1, "capped");
    assert_eq!(waiting[0].id, old, "only submitted ones; newest first");
}
