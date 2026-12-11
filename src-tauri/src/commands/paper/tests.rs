//! `commands/paper.rs` tests: dialogs, the practice-money rule, the reset audit, and that
//! paper and real tokens never mix (SAFETY.md N-9; TESTING.md §7.3).

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{TimeZone, Utc};
use reqwest::Method;
use rust_decimal_macros::dec;
use serde_json::{Value, json};

use super::*;
use crate::clearstreet::read_only::ReadOnlyClient;
use crate::db::{self, Db};
use crate::error::ErrorKind;
use crate::guided::rules::{
    AcknowledgeKind, Acknowledgment, CoolOffNeed, GuidedCheck, RuleContext, RuleDraft,
};
use crate::paper::engine::{GuidedRules, no_guided_rules};
use crate::paper::ledger;
use crate::safety::dialog::fake::FakeDialog;
use crate::safety::money::MoneyGate;
use crate::safety::preview::test_support::store;
use crate::testing::fake_api::{AAPL_ID, ACCOUNT, FakeApi};

fn snap(bid: &str, ask: &str) -> Value {
    json!({
        "instrument_id": AAPL_ID,
        "symbol": "AAPL",
        "session": { "ohlv_applicable": true },
        "last_quote": { "bid": bid, "ask": ask },
        "short_sale_restricted": false
    })
}

fn draft(id: &str, side: &str, qty: &str, limit: Option<&str>) -> OrderDraft {
    serde_json::from_value(json!({
        "draftId": id,
        "symbol": "AAPL",
        "side": side,
        "quantity": qty,
        "orderType": if limit.is_some() { "LIMIT" } else { "MARKET" },
        "limitPrice": limit,
        "timeInForce": "DAY",
        "strategy": "SOR",
        "extendedHours": false,
        "source": "ticket"
    }))
    .expect("draft")
}

struct Harness {
    fake: Arc<FakeApi>,
    db: Arc<Db>,
    engine: PaperEngine,
    money: Arc<Mutex<Money>>,
    epoch: Arc<AtomicU64>,
}

impl Harness {
    fn new(rules: GuidedRules) -> Self {
        let fake = Arc::new(FakeApi::new().with_snapshots(vec![snap("214.90", "215.10")]));
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let now = Utc
            .with_ymd_and_hms(2026, 12, 10, 15, 0, 0)
            .single()
            .expect("t");
        let engine = PaperEngine::new(
            db.clone(),
            Arc::new(ReadOnlyClient::new(fake.clone())),
            Arc::new(move || now),
            rules,
        );
        ledger::create_account(&db, dec!(10000), now).expect("account");
        Self {
            fake,
            db,
            engine,
            money: Arc::new(Mutex::new(Money::Practice)),
            epoch: Arc::new(AtomicU64::new(0)),
        }
    }

    fn money_fn(&self) -> impl Fn() -> Money + Send + Sync + use<> {
        let m = self.money.clone();
        move || *m.lock().expect("lock")
    }

    async fn submit(
        &self,
        dialog: Arc<FakeDialog>,
        token: &str,
    ) -> Result<PaperSubmitResult, AppError> {
        let money = self.money_fn();
        submit(
            &PaperDeps {
                engine: &self.engine,
                money: &money,
                dialog,
                db: self.db.clone(),
            },
            token,
        )
        .await
    }

    async fn reset(
        &self,
        dialog: Arc<FakeDialog>,
        amount: &str,
    ) -> Result<PaperAccountView, AppError> {
        let money = self.money_fn();
        reset(
            &PaperDeps {
                engine: &self.engine,
                money: &money,
                dialog,
                db: self.db.clone(),
            },
            amount,
        )
        .await
    }

    fn mode_fn(&self) -> impl Fn() -> (Money, u64) + Send + Sync + use<> {
        let (m, e) = (self.money.clone(), self.epoch.clone());
        move || (*m.lock().expect("lock"), e.load(Ordering::SeqCst))
    }

    async fn preview(&self, drafts: &[OrderDraft]) -> Result<PreviewResult, AppError> {
        let mode = self.mode_fn();
        preview(&self.engine, &mode, drafts, None).await
    }

    fn shown(dialog: &FakeDialog) -> Vec<(String, String)> {
        dialog.shown.lock().expect("lock").clone()
    }
}

/// SAFETY.md N-9: a practice submit raises the native "Practice order" dialog (exact
/// UI_SPEC §10.11 copy) and fills, with live trading off and the real-money gate closed;
/// nothing but read-only GETs reaches ClearStreet.
#[tokio::test]
async fn n9_paper_submit_raises_practice_dialog_without_live_trading() {
    let h = Harness::new(no_guided_rules());
    // The real-money gate is closed in practice: live trading can't even be turned on.
    let gate = MoneyGate::closed();
    assert_eq!(
        gate.require_real().expect_err("closed").kind,
        ErrorKind::Blocked
    );

    let res = h
        .preview(&[draft("d1", "BUY", "10", None)])
        .await
        .expect("preview");
    let dialog = Arc::new(FakeDialog::answers([true]));
    let out = h
        .submit(dialog.clone(), &res.token)
        .await
        .expect("submitted");
    assert_eq!(out.filled.len(), 1);
    assert_eq!(out.filled[0].filled_price, Some(dec!(215.10)));
    assert_eq!(
        Harness::shown(&dialog),
        vec![(
            "Send 1 practice order?".to_string(),
            "PRACTICE MONEY: nothing is sent to ClearStreet.\n\n\
             BUY 10 AAPL MKT DAY OPEN\n\n\
             Est. cost  $2,151.00"
                .to_string()
        )]
    );
    let calls = h.fake.calls();
    assert!(
        calls.iter().all(|c| c.method == Method::GET && !c.guarded),
        "only unguarded GETs: {calls:?}"
    );
    assert!(h.fake.submits().is_empty());
    assert!(h.fake.mutations().is_empty());
}

#[tokio::test]
async fn paper_submit_safe_button_sends_nothing_and_keeps_the_token() {
    let h = Harness::new(no_guided_rules());
    let res = h
        .preview(&[draft("d1", "BUY", "1", None)])
        .await
        .expect("preview");
    let err = h
        .submit(Arc::new(FakeDialog::answers([false])), &res.token)
        .await
        .expect_err("safe button");
    assert_eq!(err.kind, ErrorKind::CancelledByUser);
    assert!(
        ledger::list_orders(&h.db, false, 10)
            .expect("read")
            .is_empty()
    );
    // Still usable, once.
    h.submit(Arc::new(FakeDialog::answers([true])), &res.token)
        .await
        .expect("second try");
    let err = h
        .submit(Arc::new(FakeDialog::answers([true])), &res.token)
        .await
        .expect_err("single use");
    assert_eq!(err.message, engine::MSG_TOKEN_EXPIRED);
}

#[tokio::test]
async fn paper_commands_are_refused_with_real_money() {
    let h = Harness::new(no_guided_rules());
    let res = h
        .preview(&[draft("d1", "BUY", "1", None)])
        .await
        .expect("preview");
    *h.money.lock().expect("lock") = Money::Real;
    let dialog = Arc::new(FakeDialog::answers([true, true]));
    let errors = [
        h.preview(&[draft("d1", "BUY", "1", None)])
            .await
            .expect_err("preview"),
        h.submit(dialog.clone(), &res.token)
            .await
            .expect_err("submit"),
        h.reset(dialog.clone(), "10000").await.expect_err("reset"),
        require_practice(&h.money_fn()).expect_err("reads"),
    ];
    for e in errors {
        assert_eq!(
            (e.kind, e.message.as_str()),
            (ErrorKind::Blocked, REAL_MONEY_MESSAGE)
        );
    }
    assert!(Harness::shown(&dialog).is_empty(), "no dialog");
    assert!(
        ledger::list_orders(&h.db, false, 10)
            .expect("read")
            .is_empty()
    );
}

#[tokio::test]
async fn paper_submit_refuses_if_money_turned_real_during_the_dialog() {
    let h = Harness::new(no_guided_rules());
    let res = h
        .preview(&[draft("d1", "BUY", "1", None)])
        .await
        .expect("preview");
    // The dialog "takes a while": the user switches money meanwhile.
    struct SwitchingDialog(Arc<Mutex<Money>>);
    impl ConfirmDialog for SwitchingDialog {
        fn confirm(&self, _: &str, _: &str, _: &str, _: &str) -> bool {
            *self.0.lock().expect("lock") = Money::Real;
            true
        }
    }
    let money = h.money_fn();
    let err = submit(
        &PaperDeps {
            engine: &h.engine,
            money: &money,
            dialog: Arc::new(SwitchingDialog(h.money.clone())),
            db: h.db.clone(),
        },
        &res.token,
    )
    .await
    .expect_err("refused");
    assert_eq!(err.message, REAL_MONEY_MESSAGE);
    assert!(
        ledger::list_orders(&h.db, false, 10)
            .expect("read")
            .is_empty()
    );
}

#[tokio::test]
async fn paper_reset_raises_its_dialog_and_audits_paper_reset() {
    let h = Harness::new(no_guided_rules());
    let dialog = Arc::new(FakeDialog::answers([false]));
    let err = h.reset(dialog.clone(), "5000").await.expect_err("kept");
    assert_eq!(err.kind, ErrorKind::CancelledByUser);
    assert_eq!(
        Harness::shown(&dialog),
        vec![(
            "Reset practice account?".to_string(),
            "All practice orders and holdings will be deleted and your practice cash set \
             back. Your journal is kept."
                .to_string()
        )]
    );
    let account = ledger::get_account(&h.db).expect("read").expect("account");
    assert_eq!((account.cash, account.reset_count), (dec!(10000), 0));

    let account = h
        .reset(Arc::new(FakeDialog::answers([true])), "5000")
        .await
        .expect("reset");
    assert_eq!((account.cash, account.reset_count), (dec!(5000), 1));
    assert_eq!(
        db::audit_rows(&h.db),
        vec![
            ("dialog_declined".to_string(), Some("declined".to_string())),
            ("paper_reset".to_string(), Some("ok".to_string())),
        ]
    );
    // Bad amounts never reach the dialog.
    let dialog = Arc::new(FakeDialog::answers([true]));
    let err = h.reset(dialog.clone(), "999").await.expect_err("bounds");
    assert_eq!(err.kind, ErrorKind::Validation);
    assert!(Harness::shown(&dialog).is_empty());
    assert!(
        h.fake.calls().is_empty(),
        "a reset reads nothing from ClearStreet"
    );
}

/// Paper tokens live in the engine's own map; real tokens in `PreviewStore`. Neither is
/// usable by the other's submit.
#[tokio::test]
async fn paper_and_real_tokens_never_mix() {
    let h = Harness::new(no_guided_rules());
    let paper = h
        .preview(&[draft("d1", "BUY", "1", None)])
        .await
        .expect("preview");
    let (real_store, _) = store();
    let real = real_store.insert(ACCOUNT, vec![]);
    assert!(paper.token.starts_with("pt-") && real.token.starts_with("pv-"));

    let err = real_store
        .begin_submit(&paper.token, ACCOUNT)
        .expect_err("paper token in submit_batch");
    assert_eq!(err.message, crate::safety::preview::PREVIEW_EXPIRED_MESSAGE);
    let err = h
        .submit(Arc::new(FakeDialog::answers([true])), &real.token)
        .await
        .expect_err("real token in paper_submit");
    assert_eq!(err.message, engine::MSG_TOKEN_EXPIRED);
    // The paper token is untouched by either attempt.
    h.submit(Arc::new(FakeDialog::answers([true])), &paper.token)
        .await
        .expect("paper token still works");
}

#[tokio::test]
async fn acknowledgment_dialog_comes_first_and_declining_sends_nothing() {
    let rules: GuidedRules = Arc::new(|_: &RuleContext<'_>, _: &[RuleDraft<'_>]| {
        Ok(GuidedCheck {
            acknowledge: Some(Acknowledgment {
                symbol: "AAPL".into(),
                weight_after_pct: "22".into(),
                limit_pct: "10".into(),
                kind: AcknowledgeKind::Company,
                message: "This makes AAPL 22% of your portfolio. Your plan's limit is 10%.".into(),
                weight_after: dec!(22),
            }),
            ..GuidedCheck::default()
        })
    });
    let h = Harness::new(rules);
    let res = h
        .preview(&[draft("d1", "BUY", "1", None)])
        .await
        .expect("preview");
    let dialog = Arc::new(FakeDialog::answers([false]));
    let err = h
        .submit(dialog.clone(), &res.token)
        .await
        .expect_err("declined");
    assert_eq!(err.kind, ErrorKind::CancelledByUser);
    let shown = Harness::shown(&dialog);
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].0, "Go above your plan's limit?");
    assert_eq!(
        shown[0].1,
        "This makes AAPL 22% of your portfolio. Your plan's limit is 10%.\n\nYou can change \
         your limits in your plan."
    );
    // Review fix 5: the answer is a `guided_ack` row (DB_SCHEMA.md), practice too.
    let acks = |db: &Db| -> Vec<(String, Option<String>)> {
        crate::db::audit_rows(db)
            .into_iter()
            .filter(|(a, _)| a == "guided_ack")
            .collect()
    };
    assert_eq!(
        acks(&h.db),
        vec![("guided_ack".to_string(), Some("declined".to_string()))]
    );
    let dialog = Arc::new(FakeDialog::answers([true, true]));
    h.submit(dialog.clone(), &res.token)
        .await
        .expect("both confirmed");
    let titles: Vec<String> = Harness::shown(&dialog).into_iter().map(|s| s.0).collect();
    assert_eq!(
        titles,
        vec!["Go above your plan's limit?", "Send 1 practice order?"]
    );
    assert_eq!(
        acks(&h.db),
        vec![
            ("guided_ack".to_string(), Some("declined".to_string())),
            ("guided_ack".to_string(), Some("ok".to_string()))
        ]
    );
}

#[tokio::test]
async fn cool_off_is_refused_before_any_dialog() {
    let rules: GuidedRules = Arc::new(|ctx: &RuleContext<'_>, _: &[RuleDraft<'_>]| {
        Ok(GuidedCheck {
            cool_off: Some(CoolOffNeed {
                until: ctx.now + chrono::Duration::seconds(30),
                pct: dec!(40),
                pct_text: "40".into(),
            }),
            ..GuidedCheck::default()
        })
    });
    let h = Harness::new(rules);
    let res = h
        .preview(&[draft("d1", "BUY", "1", None)])
        .await
        .expect("preview");
    let dialog = Arc::new(FakeDialog::answers([true]));
    let err = h
        .submit(dialog.clone(), &res.token)
        .await
        .expect_err("cool-off");
    assert_eq!(
        err.message,
        "Take a moment: this order is 40% of your portfolio. You can submit in 30 s."
    );
    assert!(Harness::shown(&dialog).is_empty());
}

#[tokio::test]
async fn preview_result_carries_paper_ids_and_local_figures() {
    let h = Harness::new(no_guided_rules());
    let res = h
        .preview(&[draft("d1", "BUY", "2", Some("150"))])
        .await
        .expect("preview");
    assert_eq!((res.ready_count, res.rejected_count), (1, 0));
    let PreviewEntry::Ready(e) = &res.entries[0] else {
        panic!("ready");
    };
    assert!(e.client_order_id.starts_with("pp-"));
    assert_eq!(e.net_amount, dec!(300.00));
    assert_eq!(e.buying_power_change, dec!(-300.00));
    let json = serde_json::to_value(&res).expect("json");
    assert_eq!(json["entries"][0]["netAmount"], json!("300"));
}

#[test]
fn order_filter_is_open_or_all() {
    let f = |s: Option<&str>| PaperOrderFilter {
        status: s.map(str::to_string),
    };
    assert!(!parse_order_filter(&f(None)).expect("ok"));
    assert!(!parse_order_filter(&f(Some("all"))).expect("ok"));
    assert!(parse_order_filter(&f(Some("open"))).expect("ok"));
    assert_eq!(
        parse_order_filter(&f(Some("filled")))
            .expect_err("bad")
            .kind,
        ErrorKind::Validation
    );
}

#[test]
fn views_serialise_to_the_ipc_shape() {
    let order = PaperOrderView {
        id: "pp-1".into(),
        draft: draft("d1", "BUY", "1", Some("150")),
        status: "open",
        limit_price: Some(dec!(150)),
        filled_price: None,
        filled_at: None,
        reject_reason: None,
        created_at: "2026-12-10T15:00:00+00:00".into(),
        updated_at: "2026-12-10T15:00:00+00:00".into(),
    };
    let v = serde_json::to_value(&order).expect("json");
    assert_eq!(v["limitPrice"], json!("150"));
    assert!(v.get("filledPrice").is_none() && v.get("rejectReason").is_none());
    assert_eq!(v["draft"]["draftId"], json!("d1"));
    let pos = PaperPositionView {
        instrument_id: AAPL_ID.into(),
        symbol: "AAPL".into(),
        name: "Apple".into(),
        quantity: dec!(1),
        avg_price: dec!(150),
        cost_basis: dec!(150.00),
        last_price: None,
        market_value: None,
        unrealized_pnl: None,
        unrealized_pnl_pct: None,
    };
    let v = serde_json::to_value(&pos).expect("json");
    assert_eq!(
        v["lastPrice"],
        Value::Null,
        "null, not missing (IPC: string | null)"
    );
    assert_eq!(v["costBasis"], json!("150.00"));
}

/// L1: the mode epoch changes while the preview reads (the N-rules hook runs after the
/// awaits, just before the store): nothing is stored and the preview is `blocked`.
#[tokio::test]
async fn l1_preview_refuses_to_store_when_the_mode_epoch_changed() {
    let epoch = Arc::new(AtomicU64::new(0));
    let bump = epoch.clone();
    let rules: GuidedRules = Arc::new(move |_: &RuleContext<'_>, _: &[RuleDraft<'_>]| {
        bump.fetch_add(1, Ordering::SeqCst);
        Ok(GuidedCheck::default())
    });
    let mut h = Harness::new(rules);
    h.epoch = epoch;
    let err = h
        .preview(&[draft("d1", "BUY", "1", None)])
        .await
        .expect_err("changed");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Blocked, engine::MSG_STATE_CHANGED)
    );
    assert_eq!(h.engine.token_count(), 0, "nothing stored");
}

/// L1: the money turns real while the preview reads: nothing is stored.
#[tokio::test]
async fn l1_preview_refuses_to_store_when_money_changed() {
    let money = Arc::new(Mutex::new(Money::Practice));
    let flip = money.clone();
    let rules: GuidedRules = Arc::new(move |_: &RuleContext<'_>, _: &[RuleDraft<'_>]| {
        *flip.lock().expect("lock") = Money::Real;
        Ok(GuidedCheck::default())
    });
    let mut h = Harness::new(rules);
    h.money = money;
    let err = h
        .preview(&[draft("d1", "BUY", "1", None)])
        .await
        .expect_err("changed");
    assert_eq!(err.message, engine::MSG_STATE_CHANGED);
    assert_eq!(h.engine.token_count(), 0);
}

/// N3-02: `paper_preview` returns the N-rules' decision as `PreviewResult.guided` (IPC.md
/// `GuidedPreviewInfo`; practice is always Guided), from the shared rules.
#[tokio::test]
async fn paper_preview_result_carries_the_guided_decision() {
    let h = Harness::new(crate::paper::engine::guided_rules());
    // 10 × 215.10 × 1.01 (a MARKET buy's estimate) ≈ 21.7 % of 10,000.
    let res = h
        .preview(&[draft("d1", "BUY", "10", None)])
        .await
        .expect("preview");
    let json = serde_json::to_value(&res).expect("json");
    let g = &json["guided"];
    assert_eq!(g["acknowledge"]["kind"], json!("company"));
    assert_eq!(g["acknowledge"]["limitPct"], json!("10"));
    assert!(g["coolOffUntil"].is_string());
    assert_eq!(g["warnings"], json!([]));
    // A small LIMIT order: `guided` is still there, with nothing in it.
    let res = h
        .preview(&[draft("d1", "BUY", "1", Some("150"))])
        .await
        .expect("preview");
    assert_eq!(
        serde_json::to_value(&res).expect("json")["guided"],
        json!({ "warnings": [] })
    );
}

// ---- N3-04: the practice journal -----------------------------------------------------

fn journal_rows(db: &Db) -> Vec<db::JournalRow> {
    db::list_journal_entries(
        db,
        &db::JournalQuery {
            limit: 100,
            ..Default::default()
        },
    )
    .expect("journal")
}

/// N3-04: a Guided practice submit writes exactly one trade entry linked to the paper
/// order id after the dialog (declined → none), and its outcome follows the order: a
/// marketable order fills at once (`filled`); a resting one stays `submitted`, and is
/// `cancelled` when the user cancels it.
#[tokio::test]
async fn journal_practice_submit_writes_one_entry_linked_to_the_paper_order() {
    let h = Harness::new(no_guided_rules());
    let d = draft("d1", "BUY", "1", None);
    let seed = crate::guided::journal::test_seed("plan-p", Money::Practice, &d);
    let mode = h.mode_fn();
    let res = preview(&h.engine, &mode, std::slice::from_ref(&d), Some(seed))
        .await
        .expect("preview");
    let err = h
        .submit(Arc::new(FakeDialog::answers([false])), &res.token)
        .await
        .expect_err("declined");
    assert_eq!(err.kind, ErrorKind::CancelledByUser);
    assert!(journal_rows(&h.db).is_empty(), "declined: no entry");

    let out = h
        .submit(Arc::new(FakeDialog::answers([true])), &res.token)
        .await
        .expect("sent");
    let rows = journal_rows(&h.db);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].money, db::JournalMoney::Practice);
    assert_eq!(rows[0].account_id, None);
    assert_eq!(rows[0].client_order_ids, vec![out.filled[0].id.clone()]);
    assert!(rows[0].client_order_ids[0].starts_with("pp-"));
    assert_eq!(rows[0].reason.as_deref(), Some("core_plan"));
    assert_eq!(rows[0].outcome, Some(db::JournalOutcome::Filled));
    let order = ledger::get_order(&h.db, &out.filled[0].id)
        .expect("read")
        .expect("order");
    assert_eq!(order.guided_plan_id.as_deref(), Some("plan-p"));

    // A resting limit: `submitted`, then `cancelled` when the user cancels it.
    let d = draft("d2", "BUY", "1", Some("200"));
    let seed = crate::guided::journal::test_seed("plan-q", Money::Practice, &d);
    let res = preview(&h.engine, &mode, std::slice::from_ref(&d), Some(seed))
        .await
        .expect("preview");
    let out = h
        .submit(Arc::new(FakeDialog::answers([true])), &res.token)
        .await
        .expect("sent");
    assert_eq!(out.open.len(), 1);
    let outcome_of = |id: &str| {
        journal_rows(&h.db)
            .into_iter()
            .find(|r| r.client_order_ids == vec![id.to_string()])
            .expect("entry")
            .outcome
    };
    assert_eq!(
        outcome_of(&out.open[0].id),
        Some(db::JournalOutcome::Submitted)
    );
    h.engine
        .cancel_order(&out.open[0].id)
        .await
        .expect("cancel");
    assert_eq!(
        outcome_of(&out.open[0].id),
        Some(db::JournalOutcome::Cancelled)
    );
    assert_eq!(journal_rows(&h.db).len(), 2, "one entry per submit");

    // Without a plan link (not a Guided plan trade) nothing is written.
    let res = h
        .preview(&[draft("d3", "BUY", "1", None)])
        .await
        .expect("preview");
    h.submit(Arc::new(FakeDialog::answers([true])), &res.token)
        .await
        .expect("sent");
    assert_eq!(journal_rows(&h.db).len(), 2);
    assert!(h.fake.submits().is_empty(), "practice never sends");
}
