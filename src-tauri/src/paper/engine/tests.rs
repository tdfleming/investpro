//! Paper engine tests (TESTING.md §7.3): FakeApi behind the read-only view, a fake clock.
//! Like every file under `src/paper/`, this one is scanned by
//! `n9_paper_never_references_trading_guard`.

use std::sync::{Arc, Mutex};

use chrono::{DateTime, TimeZone, Utc};
use reqwest::Method;
use rust_decimal_macros::dec;
use serde_json::{Value, json};

use super::*;
use crate::clearstreet::read_only::ReadOnlyClient;
use crate::guided::rules::CoolOffNeed;
use crate::testing::fake_api::{AAPL_ID, FakeApi, XLE_ID, instrument};

/// A settable clock.
#[derive(Clone)]
struct TestClock(Arc<Mutex<DateTime<Utc>>>);

impl TestClock {
    fn at(t: DateTime<Utc>) -> Self {
        Self(Arc::new(Mutex::new(t)))
    }
    fn set(&self, t: DateTime<Utc>) {
        *self.0.lock().expect("lock") = t;
    }
    fn advance(&self, d: Duration) {
        let mut t = self.0.lock().expect("lock");
        *t += d;
    }
    fn clock(&self) -> Clock {
        let inner = self.0.clone();
        Arc::new(move || *inner.lock().expect("lock"))
    }
}

fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(y, m, d, h, min, 0)
        .single()
        .expect("valid time")
}

/// Thursday 2026-12-10 10:00 New York (15:00 UTC, EST).
fn morning() -> DateTime<Utc> {
    utc(2026, 12, 10, 15, 0)
}

fn snap(id: &str, symbol: &str, bid: &str, ask: &str) -> Value {
    json!({
        "instrument_id": id,
        "symbol": symbol,
        "name": format!("{symbol} Inc."),
        "session": { "ohlv_applicable": true, "previous_close": "200" },
        "last_quote": { "bid": bid, "ask": ask },
        "last_trade": { "price": bid, "size": 100 },
        "short_sale_restricted": false
    })
}

/// A quote poll's snapshot whose bid and ask were quoted at `at` (L2: resting orders fill
/// only from quotes at or after they were placed).
fn polled(id: &str, symbol: &str, bid: &str, ask: &str, at: DateTime<Utc>) -> MarketDataSnapshot {
    let mut s: MarketDataSnapshot = serde_json::from_value(snap(id, symbol, bid, ask)).expect("s");
    let q = s.last_quote.as_mut().expect("quote");
    q.bid_timestamp = Some(at);
    q.ask_timestamp = Some(at);
    s
}

fn draft(id: &str, symbol: &str, side: &str, qty: &str, limit: Option<&str>) -> OrderDraft {
    draft_with(id, symbol, side, qty, limit, "DAY")
}

fn draft_with(
    id: &str,
    symbol: &str,
    side: &str,
    qty: &str,
    limit: Option<&str>,
    tif: &str,
) -> OrderDraft {
    serde_json::from_value(json!({
        "draftId": id,
        "symbol": symbol,
        "side": side,
        "quantity": qty,
        "orderType": if limit.is_some() { "LIMIT" } else { "MARKET" },
        "limitPrice": limit,
        "timeInForce": tif,
        "strategy": "SOR",
        "extendedHours": false,
        "source": "ticket"
    }))
    .expect("draft")
}

struct Harness {
    fake: Arc<FakeApi>,
    db: Arc<Db>,
    clock: TestClock,
    engine: Arc<PaperEngine>,
    updates: Arc<Mutex<Vec<PaperUpdate>>>,
    watched: Arc<Mutex<Vec<Vec<String>>>>,
    changed: Arc<Mutex<usize>>,
}

impl Harness {
    fn new(fake: FakeApi) -> Self {
        Self::with_rules(fake, no_guided_rules())
    }

    fn with_rules(fake: FakeApi, rules: GuidedRules) -> Self {
        let fake = Arc::new(fake);
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let clock = TestClock::at(morning());
        let engine = Arc::new(PaperEngine::new(
            db.clone(),
            Arc::new(ReadOnlyClient::new(fake.clone())),
            clock.clock(),
            rules,
        ));
        let updates = Arc::new(Mutex::new(Vec::new()));
        let watched = Arc::new(Mutex::new(Vec::new()));
        let changed = Arc::new(Mutex::new(0));
        let (u, w, c) = (updates.clone(), watched.clone(), changed.clone());
        engine.set_hooks(EngineHooks {
            emit: Arc::new(move |up| u.lock().expect("lock").push(up.clone())),
            watch: Arc::new(move |ids| w.lock().expect("lock").push(ids)),
            holdings_changed: Arc::new(move || *c.lock().expect("lock") += 1),
        });
        ledger::create_account(&db, dec!(10000), morning()).expect("account");
        Self {
            fake,
            db,
            clock,
            engine,
            updates,
            watched,
            changed,
        }
    }

    /// preview → begin → consume → execute (the dialogs are the command layer's).
    async fn send(&self, drafts: &[OrderDraft]) -> PaperSubmitResult {
        let batch = self.engine.preview(drafts, None).await.expect("preview");
        self.engine.begin_submit(&batch.token).expect("begin");
        let batch = self.engine.consume(&batch.token).expect("consume");
        self.engine.execute(&batch).await.expect("execute")
    }

    fn cash(&self) -> Decimal {
        ledger::get_account(&self.db)
            .expect("read")
            .expect("account")
            .cash
    }

    fn assert_read_only(&self) {
        let calls = self.fake.calls();
        assert!(
            calls.iter().all(|c| c.method == Method::GET && !c.guarded),
            "only unguarded GETs: {calls:?}"
        );
        assert!(self.fake.submits().is_empty());
        assert!(self.fake.mutations().is_empty());
    }
}

fn aapl(bid: &str, ask: &str) -> FakeApi {
    FakeApi::new().with_snapshots(vec![snap(AAPL_ID, "AAPL", bid, ask)])
}

#[tokio::test]
async fn market_buy_fills_at_ask_and_sell_at_bid() {
    let h = Harness::new(aapl("214.90", "215.10"));
    let out = h.send(&[draft("d1", "AAPL", "BUY", "10", None)]).await;
    assert_eq!(out.filled.len(), 1);
    assert_eq!(out.filled[0].filled_price, Some(dec!(215.10)));
    assert_eq!(out.filled[0].status, "filled");
    assert_eq!(h.cash(), dec!(7849.00));

    let out = h.send(&[draft("d2", "AAPL", "SELL", "10", None)]).await;
    assert_eq!(out.filled[0].filled_price, Some(dec!(214.90)));
    assert_eq!(h.cash(), dec!(9998.00));
    assert!(ledger::list_positions(&h.db).expect("read").is_empty());
    assert_eq!(
        *h.changed.lock().expect("lock"),
        2,
        "plan health told twice"
    );
    let last = h
        .updates
        .lock()
        .expect("lock")
        .last()
        .cloned()
        .expect("update");
    assert_eq!(last.account.cash, dec!(9998.00));
    assert_eq!(last.recent_fills.len(), 2);
    h.assert_read_only();
}

#[tokio::test]
async fn marketable_limit_fills_at_once_at_the_ask_not_the_limit() {
    let h = Harness::new(aapl("214.90", "215.10"));
    let out = h
        .send(&[draft("d1", "AAPL", "BUY", "2", Some("216"))])
        .await;
    assert_eq!(out.filled.len(), 1);
    assert_eq!(out.filled[0].filled_price, Some(dec!(215.10)));
    assert_eq!(out.filled[0].limit_price, Some(dec!(216)));
}

#[tokio::test]
async fn resting_limit_fills_on_a_later_poll_that_crosses() {
    let h = Harness::new(aapl("214.90", "215.10"));
    let out = h
        .send(&[draft("d1", "AAPL", "BUY", "5", Some("210"))])
        .await;
    assert_eq!(out.open.len(), 1, "not marketable: rests");
    let id = out.open[0].id.clone();
    assert_eq!(h.engine.watched_ids(), vec![AAPL_ID.to_string()]);
    assert_eq!(
        h.watched.lock().expect("lock").last().cloned(),
        Some(vec![AAPL_ID.to_string()]),
        "the \"paper\" quote owner polls it"
    );
    assert_eq!(*h.changed.lock().expect("lock"), 0);

    // A poll that doesn't cross: nothing happens.
    let still: Vec<MarketDataSnapshot> =
        vec![polled(AAPL_ID, "AAPL", "210.50", "210.20", morning())];
    let mut no_cross = still.clone();
    no_cross[0].last_quote.as_mut().expect("q").ask = Some(dec!(210.01));
    assert!(!h.engine.process_quotes(&no_cross).await.expect("poll"));

    // The ask drops to the limit: fills at the ask.
    let mut cross = still;
    cross[0].last_quote.as_mut().expect("q").ask = Some(dec!(209.95));
    assert!(h.engine.process_quotes(&cross).await.expect("poll"));
    let order = ledger::get_order(&h.db, &id).expect("read").expect("order");
    assert_eq!(order.status, PaperOrderStatus::Filled);
    let fill = ledger::fill_for_order(&h.db, &id)
        .expect("read")
        .expect("fill");
    assert_eq!(fill.price, dec!(209.95));
    assert_eq!(h.cash(), dec!(10000) - dec!(1049.75));
    assert_eq!(*h.changed.lock().expect("lock"), 1);
    // Now only the position is watched (the order is done).
    assert_eq!(h.engine.watched_ids(), vec![AAPL_ID.to_string()]);
    assert_eq!(h.engine.position_ids(), vec![AAPL_ID.to_string()]);
    let views = h.engine.positions().await.expect("positions");
    assert_eq!(views[0].name, "AAPL Inc.");
    assert_eq!(views[0].last_price, Some(dec!(210.50)), "last trade");
    h.assert_read_only();
}

#[tokio::test]
async fn resting_buys_recheck_cash_at_fill_and_cash_never_goes_negative() {
    let h = Harness::new(aapl("214.90", "215.10"));
    // Each fits the $10,000 alone; together they don't. No reservation: the second is
    // rejected when it would fill.
    h.send(&[draft("d1", "AAPL", "BUY", "40", Some("200"))])
        .await;
    h.send(&[draft("d2", "AAPL", "BUY", "40", Some("200"))])
        .await;
    let mut cross: Vec<MarketDataSnapshot> =
        vec![polled(AAPL_ID, "AAPL", "199", "199.50", morning())];
    cross[0].last_quote.as_mut().expect("q").ask = Some(dec!(199.50));
    assert!(h.engine.process_quotes(&cross).await.expect("poll"));
    let orders = ledger::list_orders(&h.db, false, 10).expect("read");
    let statuses: Vec<_> = orders.iter().rev().map(|o| o.status).collect();
    assert_eq!(
        statuses,
        vec![PaperOrderStatus::Filled, PaperOrderStatus::Rejected],
        "oldest first gets the cash"
    );
    assert!(
        orders[0]
            .reject_reason
            .as_deref()
            .is_some_and(|r| r.starts_with("Not enough practice cash"))
    );
    assert_eq!(h.cash(), dec!(10000) - dec!(7980.00));
    assert!(h.cash() >= Decimal::ZERO);
}

#[test]
fn day_orders_expire_at_1600_new_york_across_dst() {
    // Before DST (EST, UTC−5): Friday 2026-03-06 10:00 ET → 16:00 ET = 21:00 UTC.
    assert_eq!(
        day_order_expiry(utc(2026, 3, 6, 15, 0)),
        utc(2026, 3, 6, 21, 0)
    );
    // After a 16:00 placement on Friday → Monday 2026-03-09, now EDT (UTC−4): 20:00 UTC.
    assert_eq!(
        day_order_expiry(utc(2026, 3, 6, 21, 30)),
        utc(2026, 3, 9, 20, 0)
    );
    // Saturday → Monday.
    assert_eq!(
        day_order_expiry(utc(2026, 3, 7, 15, 0)),
        utc(2026, 3, 9, 20, 0)
    );
    // Exactly 16:00 ET counts as after the close.
    assert_eq!(
        day_order_expiry(utc(2026, 3, 9, 20, 0)),
        utc(2026, 3, 10, 20, 0)
    );
    // Fall back: Friday 2026-10-30 (EDT) after the close → Monday 2026-11-02 (EST): 21:00 UTC.
    assert_eq!(
        day_order_expiry(utc(2026, 10, 30, 20, 30)),
        utc(2026, 11, 2, 21, 0)
    );
    // In summer, 15:59 ET (19:59 UTC) → 20:00 UTC the same day.
    assert_eq!(
        day_order_expiry(utc(2026, 7, 1, 19, 59)),
        utc(2026, 7, 1, 20, 0)
    );
    assert_eq!(
        new_york_to_utc(NaiveDate::from_ymd_opt(2026, 3, 8).expect("d"), DAY_CLOSE),
        utc(2026, 3, 8, 20, 0),
        "DST starts 02:00 on 2026-03-08"
    );
}

#[tokio::test]
async fn day_order_expires_after_the_close_and_gtc_stays_open() {
    let h = Harness::new(aapl("214.90", "215.10"));
    // Friday before DST starts, 10:00 ET.
    h.clock.set(utc(2026, 3, 6, 15, 0));
    h.send(&[draft("d1", "AAPL", "BUY", "1", Some("100"))])
        .await;
    h.send(&[draft_with(
        "d2",
        "AAPL",
        "BUY",
        "1",
        Some("100"),
        "GOOD_TILL_CANCEL",
    )])
    .await;
    h.clock.set(utc(2026, 3, 6, 20, 59));
    assert!(!h.engine.expire_due().await.expect("sweep"), "15:59 ET");
    h.clock.set(utc(2026, 3, 6, 21, 0));
    assert!(h.engine.expire_due().await.expect("sweep"), "16:00 ET");
    let orders = ledger::list_orders(&h.db, false, 10).expect("read");
    let day = orders
        .iter()
        .find(|o| o.time_in_force == PaperTimeInForce::Day);
    let gtc = orders
        .iter()
        .find(|o| o.time_in_force == PaperTimeInForce::GoodTillCancel);
    assert_eq!(day.map(|o| o.status), Some(PaperOrderStatus::Expired));
    assert_eq!(gtc.map(|o| o.status), Some(PaperOrderStatus::Open));
    let last = h
        .updates
        .lock()
        .expect("lock")
        .last()
        .cloned()
        .expect("update");
    assert_eq!(last.open_orders.len(), 1);

    // A DAY order placed Friday after the close lives until Monday 16:00 EDT (20:00 UTC).
    h.clock.set(utc(2026, 3, 6, 22, 0));
    h.send(&[draft("d3", "AAPL", "BUY", "1", Some("100"))])
        .await;
    h.clock.set(utc(2026, 3, 9, 19, 59));
    assert!(!h.engine.expire_due().await.expect("sweep"));
    h.clock.set(utc(2026, 3, 9, 20, 0));
    assert!(h.engine.expire_due().await.expect("sweep"));
}

#[tokio::test]
async fn fractional_only_when_the_instrument_is_fractionable() {
    let mut inst = instrument("AAPL", AAPL_ID);
    inst["is_fractionable"] = json!(false);
    let h = Harness::new(aapl("214.90", "215.10").with_instrument(inst));
    let err = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "0.5", None)], None)
        .await
        .expect_err("fractional");
    assert_eq!(err.kind, ErrorKind::Validation);
    assert_eq!(err.message, MSG_DRAFTS_INVALID);
    assert_eq!(
        err.details
            .as_ref()
            .and_then(|d| d.get("d1.quantity"))
            .cloned(),
        Some("AAPL can't be traded in fractional shares.".to_string())
    );
    // XLE is fractionable in the fake.
    let h = Harness::new(FakeApi::new().with_snapshots(vec![snap(XLE_ID, "XLE", "89", "89.10")]));
    let out = h.send(&[draft("d1", "XLE", "BUY", "0.5", None)]).await;
    assert_eq!(out.filled.len(), 1);
}

#[tokio::test]
async fn no_snapshot_means_rejected_no_live_price() {
    // MARKET without a quote: the preview entry is rejected and nothing can be sent.
    let h = Harness::new(FakeApi::new());
    let batch = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "1", None)], None)
        .await
        .expect("preview");
    assert_eq!(
        batch.orders[0].outcome,
        PaperEntryOutcome::Rejected {
            error_type: NO_PRICE_TYPE.into(),
            message: NO_LIVE_PRICE_MESSAGE.into()
        }
    );
    let err = h
        .engine
        .begin_submit(&batch.token)
        .expect_err("nothing ready");
    assert_eq!(err.message, MSG_NOTHING_READY);

    // A LIMIT previews from its limit price, but at submit there's still no snapshot.
    let out = h
        .send(&[draft("d2", "AAPL", "BUY", "1", Some("100"))])
        .await;
    assert_eq!(out.rejected.len(), 1);
    assert_eq!(
        out.rejected[0].reject_reason.as_deref(),
        Some(NO_LIVE_PRICE_MESSAGE)
    );
    assert_eq!(h.cash(), dec!(10000));
}

#[tokio::test]
async fn paper_token_is_single_use_and_expires_after_60_seconds() {
    let h = Harness::new(aapl("214.90", "215.10"));
    let batch = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "1", None)], None)
        .await
        .expect("preview");
    assert!(batch.token.starts_with("pt-"));
    assert_eq!(batch.expires_at, morning() + Duration::seconds(60));
    h.engine.begin_submit(&batch.token).expect("begin");
    let err = h.engine.begin_submit(&batch.token).expect_err("confirming");
    assert_eq!(err.message, MSG_ALREADY_CONFIRMING);
    h.engine.cancel_submit(&batch.token);
    h.engine
        .begin_submit(&batch.token)
        .expect("usable again after the safe button");
    h.engine.consume(&batch.token).expect("consume");
    let err = h.engine.consume(&batch.token).expect_err("single use");
    assert_eq!(err.message, MSG_TOKEN_EXPIRED);
    let err = h.engine.begin_submit(&batch.token).expect_err("single use");
    assert_eq!(err.message, MSG_TOKEN_EXPIRED);

    // Expiry: 59 s is fine, 60 s is not.
    let batch = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "1", None)], None)
        .await
        .expect("preview");
    h.clock.advance(Duration::seconds(59));
    h.engine.begin_submit(&batch.token).expect("59 s");
    h.clock.advance(Duration::seconds(1));
    let err = h.engine.consume(&batch.token).expect_err("expired at 60 s");
    assert_eq!(err.message, MSG_TOKEN_EXPIRED);
    assert_eq!(h.engine.token_count(), 0);

    // A newer preview replaces the older token; invalidation drops everything.
    let first = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "1", None)], None)
        .await
        .expect("preview");
    let second = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "1", None)], None)
        .await
        .expect("preview");
    assert!(h.engine.begin_submit(&first.token).is_err());
    h.engine.invalidate_tokens();
    assert!(h.engine.begin_submit(&second.token).is_err());
}

#[tokio::test]
async fn n_rules_hook_sees_paper_state_and_a_cool_off_keeps_the_token() {
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let s = seen.clone();
    let rules: GuidedRules = Arc::new(move |ctx: &RuleContext<'_>, drafts: &[RuleDraft<'_>]| {
        s.lock().expect("lock").push(format!(
            "{} {} {}",
            ctx.settled_cash.unwrap_or_default(),
            drafts.len(),
            ctx.quotes.len()
        ));
        Ok(GuidedCheck {
            cool_off: Some(CoolOffNeed {
                until: ctx.now + Duration::seconds(30),
                pct: dec!(25),
                pct_text: "25".into(),
            }),
            ..GuidedCheck::default()
        })
    });
    let h = Harness::with_rules(aapl("214.90", "215.10"), rules);
    let batch = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "1", None)], None)
        .await
        .expect("preview");
    assert_eq!(
        seen.lock().expect("lock").clone(),
        vec!["10000 1 1".to_string()]
    );
    h.clock.advance(Duration::seconds(10));
    let err = h.engine.begin_submit(&batch.token).expect_err("cool-off");
    assert_eq!(err.kind, ErrorKind::Blocked);
    assert_eq!(
        err.message,
        "Take a moment: this order is 25% of your portfolio. You can submit in 20 s."
    );
    h.clock.advance(Duration::seconds(20));
    h.engine
        .begin_submit(&batch.token)
        .expect("after the cool-off, token kept");

    // A rule that blocks stores no token.
    let h = Harness::with_rules(
        aapl("214.90", "215.10"),
        Arc::new(|_: &RuleContext<'_>, _: &[RuleDraft<'_>]| {
            Err(GuidedRefusal::Error(AppError::blocked("no")))
        }),
    );
    let err = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "1", None)], None)
        .await
        .expect_err("blocked");
    assert_eq!(err.message, "no");
    assert_eq!(h.engine.token_count(), 0);
}

#[tokio::test]
async fn shapes_practice_cant_hold_are_blocked() {
    let h = Harness::new(aapl("214.90", "215.10"));
    let mut stop = draft("d1", "AAPL", "BUY", "1", None);
    stop.order_type = OrderType::Stop;
    stop.stop_price = Some("220".into());
    let mut ioc = draft("d1", "AAPL", "BUY", "1", Some("200"));
    ioc.time_in_force = TimeInForce::ImmediateOrCancel;
    let mut ext = draft("d1", "AAPL", "BUY", "1", Some("200"));
    ext.extended_hours = true;
    for (d, msg) in [
        (stop, MSG_ORDER_TYPE),
        (ioc, MSG_TIF),
        (ext, MSG_EXTENDED_HOURS),
    ] {
        let err = h.engine.preview(&[d], None).await.expect_err("blocked");
        assert_eq!((err.kind, err.message.as_str()), (ErrorKind::Blocked, msg));
    }
    assert_eq!(h.engine.token_count(), 0);
}

#[tokio::test]
async fn selling_more_than_you_own_is_blocked_at_preview_counting_the_batch() {
    let h = Harness::new(aapl("214.90", "215.10"));
    h.send(&[draft("d1", "AAPL", "BUY", "10", None)]).await;
    let err = h
        .engine
        .preview(
            &[
                draft("d1", "AAPL", "SELL", "6", None),
                draft("d2", "AAPL", "SELL", "6", None),
            ],
            None,
        )
        .await
        .expect_err("oversell");
    assert_eq!(err.kind, ErrorKind::Blocked);
    assert_eq!(
        err.message,
        "You can't sell more than you own. You own 4 of AAPL."
    );
}

#[tokio::test]
async fn preview_entries_are_local_estimates_and_the_dialog_copy_is_exact() {
    let h = Harness::new(FakeApi::new().with_snapshots(vec![
        snap(AAPL_ID, "AAPL", "214.90", "215.10"),
        snap(XLE_ID, "XLE", "89.30", "89.40"),
    ]));
    let batch = h
        .engine
        .preview(
            &[
                draft("d1", "AAPL", "BUY", "1", Some("150")),
                draft("d2", "XLE", "BUY", "10", None),
            ],
            Some(crate::guided::journal::test_seed(
                "plan-1",
                Money::Practice,
                &draft("d1", "AAPL", "BUY", "1", Some("150")),
            )),
        )
        .await
        .expect("preview");
    let PaperEntryOutcome::Ready {
        net_amount,
        buying_power_after,
        ..
    } = batch.orders[1].outcome
    else {
        panic!("ready");
    };
    assert_eq!(net_amount, dec!(894.00), "market buy estimated at the ask");
    assert_eq!(buying_power_after, dec!(9106.00));
    assert_eq!(
        batch.orders[0].order.guided_plan_id.as_deref(),
        Some("plan-1")
    );
    assert!(batch.orders[0].id.starts_with("pp-"));
    assert_eq!(
        batch.orders[0].summary,
        "BUY 1 AAPL LMT 150.00 DAY \u{b7} OPEN"
    );
    let copy = practice_dialog_copy(&batch.ready_orders()).expect("copy");
    assert_eq!(copy.title, "Send 2 practice orders?");
    assert_eq!(
        copy.message,
        "PRACTICE MONEY: nothing is sent to ClearStreet.\n\n\
         BUY 1 AAPL LMT 150.00 DAY OPEN\n\
         BUY 10 XLE MKT DAY OPEN\n\n\
         Est. cost  $1,044.00"
    );
    assert_eq!(
        (copy.safe_label.as_str(), copy.confirm_label.as_str()),
        ("Cancel", "Send practice orders")
    );
    let one = practice_dialog_copy(&batch.ready_orders()[..1]).expect("copy");
    assert_eq!(one.title, "Send 1 practice order?");
    assert_eq!(one.confirm_label, "Send practice order");
    h.assert_read_only();
}

#[tokio::test]
async fn cancel_only_open_orders_and_list_fills_pages() {
    let h = Harness::new(aapl("214.90", "215.10"));
    let out = h
        .send(&[draft("d1", "AAPL", "BUY", "1", Some("100"))])
        .await;
    let id = out.open[0].id.clone();
    h.engine.cancel_order(&id).await.expect("cancel");
    let err = h.engine.cancel_order(&id).await.expect_err("not open");
    assert_eq!(err.message, ledger::ORDER_NOT_OPEN_MESSAGE);
    assert!(h.engine.watched_ids().is_empty());
    let all = h.engine.list_orders(false).await.expect("list");
    assert_eq!(all[0].status, "cancelled");
    assert!(h.engine.list_orders(true).await.expect("list").is_empty());

    for i in 0..51 {
        h.send(&[draft(&format!("b{i}"), "AAPL", "BUY", "0.01", None)])
            .await;
    }
    let page = h.engine.list_fills(None).await.expect("page 1");
    assert_eq!(page.items.len(), 50);
    assert_eq!(page.next_page_token.as_deref(), Some("50"));
    let page = h.engine.list_fills(Some("50")).await.expect("page 2");
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.next_page_token, None);
    assert_eq!(
        h.engine.list_fills(Some("x")).await.expect_err("bad").kind,
        ErrorKind::Validation
    );
    let filled = h.engine.list_orders(false).await.expect("list");
    assert!(filled[0].filled_price.is_some() && filled[0].filled_at.is_some());
}

#[tokio::test]
async fn reset_drops_tokens_and_clears_holdings() {
    let h = Harness::new(aapl("214.90", "215.10"));
    h.send(&[draft("d1", "AAPL", "BUY", "1", None)]).await;
    let batch = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "1", None)], None)
        .await
        .expect("preview");
    let account = h.engine.reset_account(dec!(5000)).await.expect("reset");
    assert_eq!((account.cash, account.reset_count), (dec!(5000), 1));
    assert!(
        h.engine.begin_submit(&batch.token).is_err(),
        "token dropped"
    );
    assert!(h.engine.positions().await.expect("read").is_empty());
    assert!(h.engine.watched_ids().is_empty());
}

#[test]
fn starting_cash_is_whole_dollars_in_range() {
    assert_eq!(validate_starting_cash("10000").expect("ok"), dec!(10000));
    assert_eq!(validate_starting_cash("1000.00").expect("ok"), dec!(1000));
    for bad in ["999", "1000000.01", "1000.5", "abc", "", "-5000", "1e4"] {
        let err = validate_starting_cash(bad).expect_err(bad);
        assert_eq!(
            err.details
                .as_ref()
                .and_then(|d| d.get("startingCash"))
                .cloned(),
            Some(MSG_STARTING_CASH.to_string()),
            "{bad}"
        );
    }
}

#[tokio::test]
async fn practice_portfolio_values_holdings_at_a_fresh_snapshot() {
    let h = Harness::new(aapl("214.90", "215.10"));
    let ro = ReadOnlyClient::new(h.fake.clone());
    let p = practice_portfolio(&h.db, &ro)
        .await
        .expect("read")
        .expect("some");
    assert_eq!((p.equity, p.positions.len()), (dec!(10000), 0));

    h.send(&[draft("d1", "AAPL", "BUY", "10", None)]).await;
    let p = practice_portfolio(&h.db, &ro)
        .await
        .expect("read")
        .expect("some");
    assert_eq!(
        p.positions[0].market_value,
        dec!(2149.00),
        "10 × last 214.90"
    );
    assert_eq!(p.positions[0].closing_price, Some(dec!(200)));
    assert_eq!(p.equity, dec!(7849.00) + dec!(2149.00));

    // No price for a holding → unknown.
    h.fake.set_snapshots(vec![]);
    assert_eq!(practice_portfolio(&h.db, &ro).await.expect("read"), None);
    h.assert_read_only();

    // No account → unknown, and nothing is read from ClearStreet.
    let fake = Arc::new(FakeApi::new());
    let empty = Arc::new(Db::open_in_memory().expect("db"));
    let ro = ReadOnlyClient::new(fake.clone());
    assert_eq!(practice_portfolio(&empty, &ro).await.expect("read"), None);
    assert!(fake.calls().is_empty());
}

// ---- safety-review fixes (M1, L1, L2, L4) ----------------------------------------------

/// M1: a quantity above the practice cap is a field error, before any amount is computed.
#[tokio::test]
async fn m1_preview_caps_the_quantity() {
    let h = Harness::new(aapl("214.90", "215.10"));
    let err = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "1000000001", Some("1"))], None)
        .await
        .expect_err("too many");
    assert_eq!(err.kind, ErrorKind::Validation);
    assert_eq!(
        err.details
            .as_ref()
            .and_then(|d| d.get("d1.quantity"))
            .cloned(),
        Some(ledger::MSG_QUANTITY_TOO_LARGE.to_string())
    );
    assert_eq!(h.engine.token_count(), 0);
}

/// M1: an estimate too large for a `Decimal` is `validation` "That amount is too large.",
/// never a panic; the database stays usable afterwards.
#[tokio::test]
async fn m1_preview_amount_that_overflows_is_an_error_not_a_panic() {
    let h = Harness::new(aapl("214.90", "215.10"));
    let err = h
        .engine
        .preview(
            &[draft(
                "d1",
                "AAPL",
                "BUY",
                "1000000000",
                Some("100000000000000000000"),
            )],
            None,
        )
        .await
        .expect_err("overflow");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Validation, checked::MSG_TOO_LARGE)
    );
    assert_eq!(h.engine.token_count(), 0);
    assert!(h.engine.get_account().await.expect("db usable").is_some());
}

/// L1: the paper tokens are dropped (a reset, or a mode/money change) while a preview is
/// reading: the preview refuses to store its batch.
#[tokio::test]
async fn l1_preview_refuses_to_store_after_tokens_were_dropped() {
    let slot: Arc<OnceLock<std::sync::Weak<PaperEngine>>> = Arc::new(OnceLock::new());
    let hook = slot.clone();
    let rules: GuidedRules = Arc::new(move |_: &RuleContext<'_>, _: &[RuleDraft<'_>]| {
        // Runs after the preview's awaits, just before the store.
        if let Some(engine) = hook.get().and_then(std::sync::Weak::upgrade) {
            engine.invalidate_tokens();
        }
        Ok(GuidedCheck::default())
    });
    let h = Harness::with_rules(aapl("214.90", "215.10"), rules);
    slot.set(Arc::downgrade(&h.engine)).expect("set once");
    let err = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "1", None)], None)
        .await
        .expect_err("changed");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Blocked, MSG_STATE_CHANGED)
    );
    assert_eq!(h.engine.token_count(), 0, "nothing stored");

    // The caller's mode check also refuses.
    let h = Harness::new(aapl("214.90", "215.10"));
    let err = h
        .engine
        .preview_checked(&[draft("d1", "AAPL", "BUY", "1", None)], None, &|| false)
        .await
        .expect_err("mode changed");
    assert_eq!(err.message, MSG_STATE_CHANGED);
    assert_eq!(h.engine.token_count(), 0);
}

/// L2: a resting order fills only from a quote (on its side) at or after its creation;
/// a snapshot without that timestamp is skipped.
#[tokio::test]
async fn l2_resting_orders_ignore_quotes_older_than_the_order_or_without_a_time() {
    let h = Harness::new(aapl("214.90", "215.10"));
    let out = h
        .send(&[draft("d1", "AAPL", "BUY", "1", Some("210"))])
        .await;
    let id = out.open[0].id.clone();
    let is_open = |h: &Harness| {
        ledger::get_order(&h.db, &id)
            .expect("read")
            .expect("order")
            .status
            == PaperOrderStatus::Open
    };

    // Crosses, but quoted a minute before the order was placed.
    let stale = vec![polled(
        AAPL_ID,
        "AAPL",
        "208.90",
        "209.00",
        morning() - Duration::minutes(1),
    )];
    assert!(!h.engine.process_quotes(&stale).await.expect("poll"));
    assert!(is_open(&h));

    // Crosses, no quote time at all.
    let untimed: Vec<MarketDataSnapshot> =
        vec![serde_json::from_value(snap(AAPL_ID, "AAPL", "208.90", "209.00")).expect("s")];
    assert!(!h.engine.process_quotes(&untimed).await.expect("poll"));
    assert!(is_open(&h));

    // A fresh bid doesn't make a stale ask usable for a buy.
    let mut wrong_side = polled(AAPL_ID, "AAPL", "208.90", "209.00", morning());
    wrong_side.last_quote.as_mut().expect("q").ask_timestamp =
        Some(morning() - Duration::seconds(1));
    assert!(!h.engine.process_quotes(&[wrong_side]).await.expect("poll"));
    assert!(is_open(&h));

    // Quoted at the order's creation time: fills.
    let fresh = vec![polled(AAPL_ID, "AAPL", "208.90", "209.00", morning())];
    assert!(h.engine.process_quotes(&fresh).await.expect("poll"));
    assert!(!is_open(&h));
}

/// Makes every practice fill of `symbol` fail inside the ledger transaction (a database
/// error part-way through a batch).
fn fail_fills_of(db: &Db, symbol: &str) {
    db.execute_batch_for_test(&format!(
        "CREATE TRIGGER fail_fill BEFORE INSERT ON paper_fills WHEN NEW.symbol = '{symbol}'
         BEGIN SELECT RAISE(ABORT, 'nope'); END;"
    ))
    .expect("trigger");
}

fn two_symbols() -> FakeApi {
    FakeApi::new().with_snapshots(vec![
        snap(AAPL_ID, "AAPL", "214.90", "215.10"),
        snap(XLE_ID, "XLE", "89.30", "89.40"),
    ])
}

/// L4: a submit that fails part-way still watches, emits `paper-update` and tells plan
/// health about what already filled, then returns the error.
#[tokio::test]
async fn l4_execute_error_mid_batch_still_reports_what_happened() {
    let h = Harness::new(two_symbols());
    fail_fills_of(&h.db, "XLE");
    let batch = h
        .engine
        .preview(
            &[
                draft("d1", "AAPL", "BUY", "1", None),
                draft("d2", "XLE", "BUY", "1", None),
            ],
            None,
        )
        .await
        .expect("preview");
    h.engine.begin_submit(&batch.token).expect("begin");
    let batch = h.engine.consume(&batch.token).expect("consume");
    let updates_before = h.updates.lock().expect("lock").len();
    h.engine.execute(&batch).await.expect_err("XLE fill fails");

    assert_eq!(h.cash(), dec!(10000) - dec!(215.10), "AAPL filled");
    assert_eq!(*h.changed.lock().expect("lock"), 1, "plan health told");
    let updates = h.updates.lock().expect("lock").clone();
    assert!(updates.len() > updates_before, "paper-update emitted");
    let last = updates.last().expect("update");
    assert_eq!(last.account.cash, dec!(10000) - dec!(215.10));
    assert_eq!(last.recent_fills.len(), 1);
    assert!(
        h.engine.watched_ids().contains(&AAPL_ID.to_string()),
        "watch refreshed"
    );
}

/// L4: a quote poll that fails part-way still emits and tells plan health about the
/// fills that already happened, then returns the error.
#[tokio::test]
async fn l4_sweep_error_mid_poll_still_reports_what_happened() {
    let h = Harness::new(two_symbols());
    h.send(&[draft("d1", "AAPL", "BUY", "1", Some("210"))])
        .await;
    h.send(&[draft("d2", "XLE", "BUY", "1", Some("80"))]).await;
    fail_fills_of(&h.db, "XLE");
    let updates_before = h.updates.lock().expect("lock").len();
    let poll = vec![
        polled(AAPL_ID, "AAPL", "208.90", "209.00", morning()),
        polled(XLE_ID, "XLE", "78.90", "79.00", morning()),
    ];
    h.engine
        .process_quotes(&poll)
        .await
        .expect_err("XLE fill fails");

    assert_eq!(h.cash(), dec!(10000) - dec!(209.00), "AAPL filled");
    assert_eq!(*h.changed.lock().expect("lock"), 1, "plan health told");
    let updates = h.updates.lock().expect("lock").clone();
    assert!(updates.len() > updates_before, "paper-update emitted");
    assert_eq!(
        updates.last().expect("update").account.cash,
        dec!(10000) - dec!(209.00)
    );
}

// ---- N3-02: the N-rules in practice ------------------------------------------------------

const MSG_CLOSED: &str =
    "Market orders are only placed while the market is open. Use a limit order.";

fn guided(fake: FakeApi) -> Harness {
    Harness::with_rules(fake, guided_rules())
}

async fn preview_err(h: &Harness, d: OrderDraft) -> AppError {
    h.engine.preview(&[d], None).await.expect_err("blocked")
}

/// N-1 in practice, from a fresh market-hours read in the preview: MARKET only while the
/// regular session is on (closed, after an early close, holidays); a failed read blocks
/// MARKET. LIMIT orders are fine either way. Nothing is stored when blocked.
#[tokio::test]
async fn n1_practice_market_order_follows_fresh_market_hours() {
    use crate::testing::fake_api::market_hours;
    let market = || draft("d1", "AAPL", "BUY", "1", None);
    let limit = || draft("d1", "AAPL", "BUY", "1", Some("100"));

    // Pre-market.
    let h = guided(aapl("214.90", "215.10").with_market_hours(market_hours(
        false,
        Some("pre_market"),
        "TRADING_DAY",
        None,
        None,
    )));
    assert_eq!(preview_err(&h, market()).await.message, MSG_CLOSED);
    assert_eq!(h.engine.token_count(), 0);
    h.engine.preview(&[limit()], None).await.expect("limit ok");

    // After an early close (13:00 ET): the session read still says regular, but now is
    // outside today's regular schedule.
    let h = guided(aapl("214.90", "215.10").with_market_hours(market_hours(
        true,
        Some("regular"),
        "EARLY_CLOSE",
        Some(("2026-12-10T14:30:00Z", "2026-12-10T18:00:00Z")),
        None,
    )));
    h.clock.set(utc(2026, 12, 10, 18, 30));
    assert_eq!(preview_err(&h, market()).await.message, MSG_CLOSED);

    // A market holiday.
    let h = guided(
        aapl("214.90", "215.10")
            .with_market_hours(market_hours(false, None, "HOLIDAY", None, None)),
    );
    assert_eq!(preview_err(&h, market()).await.message, MSG_CLOSED);

    // The read fails: blocked, never allowed.
    let h = guided(aapl("214.90", "215.10").market_hours_error(AppError::network("offline")));
    let err = preview_err(&h, market()).await;
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Blocked, MSG_CLOSED)
    );
    assert_eq!(h.fake.gets_to("/calendars/market-hours"), 1, "read fresh");

    // Open: allowed.
    let h = guided(aapl("214.90", "215.10"));
    let batch = h.engine.preview(&[market()], None).await.expect("open");
    assert!(batch.guided.cool_off.is_none() && batch.guided.acknowledge.is_none());
    h.assert_read_only();
}

/// N-3 in practice, at preview: a BUY must fit the paper cash less open practice BUY
/// orders (no margin), not just at the fill.
#[tokio::test]
async fn n3_practice_buy_over_paper_cash_blocked_at_preview() {
    let h = guided(aapl("214.90", "215.10"));
    let err = preview_err(&h, draft("d1", "AAPL", "BUY", "100", Some("150"))).await;
    assert_eq!(err.kind, ErrorKind::Blocked);
    assert_eq!(
        err.message,
        "This costs more than your settled cash ($10,000.00). Guided mode never borrows money."
    );
    assert_eq!(h.engine.token_count(), 0);

    // A resting practice BUY (30 × 100) is counted against the cash.
    ledger::place_order(
        &h.db,
        &NewPaperOrder {
            draft_json: "{}".into(),
            instrument_id: AAPL_ID.into(),
            symbol: "AAPL".into(),
            side: PaperSide::Buy,
            quantity: dec!(30),
            order_type: PaperOrderType::Limit,
            limit_price: Some(dec!(100)),
            time_in_force: PaperTimeInForce::GoodTillCancel,
            guided_plan_id: None,
        },
        morning(),
    )
    .expect("resting buy");
    let err = preview_err(&h, draft("d1", "AAPL", "BUY", "50", Some("150"))).await;
    assert_eq!(
        err.message,
        "This costs more than your settled cash ($7,000.00). Guided mode never borrows money."
    );
    // Sells never need cash; a small buy fits.
    h.engine
        .preview(&[draft("d1", "AAPL", "BUY", "1", Some("150"))], None)
        .await
        .expect("fits");
}

/// N-5 / N-6 in practice come from the same rules: a big BUY gets the acknowledgment and
/// the cool-off, which `begin_submit` enforces on the engine clock.
#[tokio::test]
async fn practice_rules_give_acknowledgment_and_cool_off() {
    let h = guided(aapl("214.90", "215.10"));
    // 15 × 150 = 2,250 of 10,000: 22.5 % (limit 10 %, cool-off over 20 %).
    let batch = h
        .engine
        .preview(&[draft("d1", "AAPL", "BUY", "15", Some("150"))], None)
        .await
        .expect("preview");
    let ack = batch.guided.acknowledge.as_ref().expect("acknowledge");
    assert_eq!(
        ack.message,
        "This makes AAPL 22.5% of your portfolio. Your plan's limit is 10%."
    );
    let err = h.engine.begin_submit(&batch.token).expect_err("cool-off");
    assert_eq!(
        err.message,
        "Take a moment: this order is 22.5% of your portfolio. You can submit in 30 s."
    );
    h.clock.advance(Duration::seconds(30));
    h.engine
        .begin_submit(&batch.token)
        .expect("after the cool-off");
}

/// DAY expiry follows an early close learned from the preview's market-hours read.
#[tokio::test]
async fn practice_day_order_expires_at_an_early_close() {
    use crate::testing::fake_api::market_hours;
    let h = Harness::new(aapl("214.90", "215.10").with_market_hours(market_hours(
        true,
        Some("regular"),
        "EARLY_CLOSE",
        Some(("2026-12-10T14:30:00Z", "2026-12-10T18:00:00Z")),
        None,
    )));
    h.send(&[draft("d1", "AAPL", "BUY", "1", Some("100"))])
        .await;
    h.clock.set(utc(2026, 12, 10, 17, 59));
    assert!(!h.engine.expire_due().await.expect("sweep"), "12:59 ET");
    h.clock.set(utc(2026, 12, 10, 18, 0));
    assert!(
        h.engine.expire_due().await.expect("sweep"),
        "13:00 ET early close"
    );
    let orders = ledger::list_orders(&h.db, false, 10).expect("read");
    assert_eq!(orders[0].status, PaperOrderStatus::Expired);
}

/// DAY expiry skips a holiday: an order placed on a market holiday lasts until the next
/// session's close, not 16:00 that day.
#[tokio::test]
async fn practice_day_order_placed_on_a_holiday_expires_at_the_next_close() {
    use crate::testing::fake_api::market_hours;
    let h = Harness::new(aapl("214.90", "215.10").with_market_hours(market_hours(
        false,
        None,
        "HOLIDAY",
        None,
        Some(("2026-12-11T14:30:00Z", "2026-12-11T21:00:00Z")),
    )));
    h.send(&[draft("d1", "AAPL", "BUY", "1", Some("100"))])
        .await;
    h.clock.set(utc(2026, 12, 10, 21, 0));
    assert!(
        !h.engine.expire_due().await.expect("sweep"),
        "not at 16:00 on the holiday"
    );
    h.clock.set(utc(2026, 12, 11, 20, 59));
    assert!(!h.engine.expire_due().await.expect("sweep"));
    h.clock.set(utc(2026, 12, 11, 21, 0));
    assert!(
        h.engine.expire_due().await.expect("sweep"),
        "next session's close"
    );
}

/// With no market-hours data for today, the sweep reads it once (throttled) before
/// expiring DAY orders, and unknown days keep the 16:00 weekday rule.
#[tokio::test]
async fn sweep_reads_market_hours_when_today_is_unknown() {
    let h = Harness::new(aapl("214.90", "215.10").market_hours_error(AppError::network("x")));
    h.send(&[draft("d1", "AAPL", "BUY", "1", Some("100"))])
        .await;
    let reads = h.fake.gets_to("/calendars/market-hours");
    assert!(!h.engine.expire_due().await.expect("sweep"));
    assert!(!h.engine.expire_due().await.expect("sweep"));
    assert_eq!(
        h.fake.gets_to("/calendars/market-hours"),
        reads + 1,
        "one read, then throttled"
    );
    h.clock.set(utc(2026, 12, 10, 21, 0));
    assert!(
        h.engine.expire_due().await.expect("sweep"),
        "16:00 ET fallback"
    );
}

#[test]
fn learned_closes_drive_day_expiry() {
    use crate::testing::fake_api::market_hours;
    let mut closes = SessionCloses::new();
    // Wednesday before Thanksgiving: today closes normally, Thursday is a holiday, Friday
    // closes early (13:00 ET).
    let mut m: MarketHoursDetail = serde_json::from_value(market_hours(
        true,
        Some("regular"),
        "TRADING_DAY",
        Some(("2026-11-25T14:30:00Z", "2026-11-25T21:00:00Z")),
        Some(("2026-11-27T14:30:00Z", "2026-11-27T18:00:00Z")),
    ))
    .expect("detail");
    m.date = NaiveDate::from_ymd_opt(2026, 11, 25).expect("d");
    learn_closes(&mut closes, &m);
    let thanksgiving = NaiveDate::from_ymd_opt(2026, 11, 26).expect("d");
    assert_eq!(closes.get(&thanksgiving), Some(&None));
    // Placed Wednesday after the close: skips Thursday, ends at Friday's early close.
    assert_eq!(
        day_order_expiry_with(utc(2026, 11, 25, 22, 0), &closes),
        utc(2026, 11, 27, 18, 0)
    );
    // Placed Wednesday morning: Wednesday's close.
    assert_eq!(
        day_order_expiry_with(utc(2026, 11, 25, 15, 0), &closes),
        utc(2026, 11, 25, 21, 0)
    );
    // Nothing learned: the 16:00 weekday rule.
    assert_eq!(
        day_order_expiry_with(utc(2026, 3, 6, 21, 30), &SessionCloses::new()),
        day_order_expiry(utc(2026, 3, 6, 21, 30))
    );
}
