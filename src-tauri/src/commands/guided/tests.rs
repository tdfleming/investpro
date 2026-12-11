//! `guided_plan_order` tests (N3-03). The conversion and facts themselves are tested in
//! `guided/convert.rs` and `guided/facts.rs` (SAFETY.md §9.3 names).

use chrono::TimeZone;
use reqwest::Method;
use serde_json::{Value, json};

use super::*;
use crate::error::ErrorKind;
use crate::testing::fake_api::{AAPL_ID, ACCOUNT, FakeApi, XLE_ID, instrument};

/// Wednesday 2026-12-09 15:00 UTC = 10:00 New York.
fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 9, 15, 0, 0)
        .single()
        .expect("time")
}

fn inst(fractionable: bool) -> Instrument {
    let mut v = instrument("AAPL", AAPL_ID);
    v["is_fractionable"] = json!(fractionable);
    serde_json::from_value(v).expect("instrument")
}

fn snapshot_value(id: &str, bid: &str, ask: &str, change_pct: &str) -> Value {
    json!({
        "instrument_id": id, "symbol": "AAPL",
        "session": { "ohlv_applicable": true, "change_percent": change_pct },
        "last_quote": { "bid": bid, "ask": ask },
        "last_trade": { "price": ask, "size": 1 },
        "short_sale_restricted": false
    })
}

fn snapshot(bid: &str, ask: &str, change_pct: &str) -> MarketDataSnapshot {
    serde_json::from_value(snapshot_value(AAPL_ID, bid, ask, change_pct)).expect("snapshot")
}

fn position(id: &str, symbol: &str, qty: Decimal, mv: Decimal, pnl: Option<Decimal>) -> Position {
    serde_json::from_value(json!({
        "account_id": ACCOUNT, "instrument_id": id, "instrument_type": "COMMON_STOCK",
        "symbol": symbol, "position_type": "LONG", "quantity": qty.to_string(),
        "available_quantity": qty.to_string(), "market_value": mv.to_string(),
        "unrealized_pnl": pnl.map(|p| p.to_string())
    }))
    .expect("position")
}

fn portfolio() -> PlanPortfolio {
    PlanPortfolio {
        equity: Some(dec!(10000)),
        positions: vec![],
        cash: dec!(5000),
        open_buys: vec![],
        trades: Some(vec![]),
        day_trade_limit_applies: false,
    }
}

fn limits() -> FactLimits {
    fact_limits(None).expect("defaults")
}

fn req(side: Side, amount: GuidedAmount) -> GuidedOrderRequest {
    GuidedOrderRequest {
        instrument_id: AAPL_ID.into(),
        side,
        amount,
        order_type: None,
        limit_price: None,
        time_in_force: None,
        reason: TradeReason::LongTermBelief,
        reason_note: None,
    }
}

fn dollars(d: &str) -> GuidedAmount {
    GuidedAmount {
        dollars: Some(d.into()),
        ..Default::default()
    }
}

fn build(
    r: &GuidedOrderRequest,
    inst: &Instrument,
    snaps: &[MarketDataSnapshot],
    p: &PlanPortfolio,
) -> Result<GuidedOrderPlan, AppError> {
    build_plan(
        r,
        &PlanContext {
            now: now(),
            instrument: inst,
            snapshots: snaps,
            portfolio: p,
            limits: limits(),
            core_funds: &[],
            earnings: &[],
            earnings_window_end: None,
            day_trade_window: &[],
        },
        "plan-1".into(),
    )
}

#[test]
fn guided_plan_buy_dollars_is_a_protected_limit_day_sor_draft() {
    let i = inst(false);
    let snaps = [snapshot("189.99", "190.01", "1")];
    let plan = build(&req(Side::Buy, dollars("1000")), &i, &snaps, &portfolio()).expect("plan");
    assert_eq!(plan.price, "190.01");
    assert_eq!(plan.limit_price, "190.97");
    // 1000 / 190.97 = 5.236… → 5 whole shares.
    assert_eq!(plan.quantity, "5");
    assert_eq!(plan.estimated_amount, "954.85");
    assert_eq!(plan.weight_before_pct.as_deref(), Some("0"));
    assert_eq!(plan.weight_after_pct.as_deref(), Some("9.5"));
    assert_eq!(plan.cash_after, "4045.15");
    let d = &plan.draft;
    assert_eq!(d.symbol, "AAPL");
    assert_eq!(d.instrument_id.as_deref(), Some(AAPL_ID));
    assert_eq!(d.side, Side::Buy);
    assert_eq!(d.quantity, "5");
    assert_eq!(d.order_type, OrderType::Limit);
    assert_eq!(d.limit_price.as_deref(), Some("190.97"));
    assert_eq!(d.time_in_force, TimeInForce::Day);
    assert_eq!(d.strategy, StrategyKind::Sor);
    assert!(!d.extended_hours);
    assert_eq!(d.source, DraftSource::Ticket);
    assert!(plan.blocks.is_empty());
    let kinds: Vec<_> = plan.facts.iter().map(|f| f.kind).collect();
    assert_eq!(
        kinds,
        vec![facts::FactKind::FitsPlan, facts::FactKind::CashAfter]
    );

    // IPC shape: camelCase, money/quantity strings.
    let v = serde_json::to_value(&plan).expect("json");
    for key in [
        "planId",
        "draft",
        "price",
        "limitPrice",
        "quantity",
        "estimatedAmount",
        "weightBeforePct",
        "weightAfterPct",
        "cashAfter",
        "facts",
        "blocks",
    ] {
        assert!(v.get(key).is_some(), "{key}");
    }
    assert_eq!(v["draft"]["orderType"], "LIMIT");
}

#[test]
fn guided_plan_fractional_market_buy_and_user_limit() {
    let i = inst(true);
    let snaps = [snapshot("189.99", "190.01", "1")];
    let mut r = req(Side::Buy, dollars("1000"));
    r.order_type = Some(OrderType::Market);
    r.time_in_force = Some(TimeInForce::GoodTillCancel);
    let plan = build(&r, &i, &snaps, &portfolio()).expect("market");
    // MARKET BUY converts at N-3's ask × 1.01 = 191.9101 → 5.2107 shares; no limit sent.
    assert_eq!(plan.quantity, "5.2107");
    assert_eq!(plan.draft.limit_price, None);
    assert_eq!(plan.draft.time_in_force, TimeInForce::GoodTillCancel);
    assert_eq!(plan.estimated_amount, "999.99");

    let mut r = req(Side::Buy, dollars("1000"));
    r.limit_price = Some("200".into());
    let plan = build(&r, &i, &snaps, &portfolio()).expect("user limit");
    assert_eq!(plan.limit_price, "200");
    assert_eq!(plan.quantity, "5");
}

#[test]
fn guided_plan_sell_everything_and_validation() {
    let i = inst(true);
    let snaps = [snapshot("189.99", "190.01", "-6")];
    let mut p = portfolio();
    p.positions = vec![position(
        AAPL_ID,
        "AAPL",
        dec!(2.5),
        dec!(475),
        Some(dec!(-20)),
    )];
    let all = GuidedAmount {
        all: Some(true),
        ..Default::default()
    };
    let plan = build(&req(Side::Sell, all.clone()), &i, &snaps, &p).expect("sell all");
    assert_eq!(plan.quantity, "2.5");
    assert_eq!(plan.price, "189.99");
    // 189.99 − 0.94995 = 189.04005 → 189.04 (down, away from the market).
    assert_eq!(plan.limit_price, "189.04");
    assert_eq!(plan.weight_before_pct.as_deref(), Some("4.8"));
    assert_eq!(plan.weight_after_pct.as_deref(), Some("0"));
    assert!(
        plan.facts
            .iter()
            .any(|f| f.kind == facts::FactKind::PanicSell)
    );

    // Nothing held: the N-2 message.
    let err = build(&req(Side::Sell, all.clone()), &i, &snaps, &portfolio()).expect_err("none");
    assert_eq!(err.kind, ErrorKind::Validation);
    assert_eq!(
        err.message,
        "Guided mode can't sell more than you own. You own 0 of AAPL."
    );
    // "all" on a BUY, two amounts, a bad reason, a long note.
    let bad = [
        req(Side::Buy, all),
        req(
            Side::Buy,
            GuidedAmount {
                dollars: Some("5".into()),
                quantity: Some("1".into()),
                all: None,
            },
        ),
        req(Side::Buy, dollars("-5")),
        GuidedOrderRequest {
            reason: TradeReason::Unrecognized,
            ..req(Side::Buy, dollars("5"))
        },
        GuidedOrderRequest {
            reason_note: Some("x".repeat(281)),
            ..req(Side::Buy, dollars("5"))
        },
        GuidedOrderRequest {
            order_type: Some(OrderType::Stop),
            ..req(Side::Buy, dollars("5"))
        },
        GuidedOrderRequest {
            instrument_id: "../orders".into(),
            ..req(Side::Buy, dollars("5"))
        },
    ];
    for r in &bad {
        assert_eq!(
            build(r, &i, &snaps, &portfolio()).expect_err("bad").kind,
            ErrorKind::Validation,
            "{r:?}"
        );
    }
    // No live price.
    let err = build(&req(Side::Buy, dollars("5")), &i, &[], &portfolio()).expect_err("price");
    assert_eq!(err.kind, ErrorKind::Blocked);
    assert_eq!(err.message, "No live price for AAPL right now.");
}

#[test]
fn guided_plan_cash_after_counts_open_buys_and_unknown_equity_has_no_weights() {
    let i = inst(false);
    let other: MarketDataSnapshot =
        serde_json::from_value(snapshot_value(XLE_ID, "99", "100", "0")).expect("snap");
    let snaps = [snapshot("189.99", "190.01", "1"), other];
    let mut p = portfolio();
    p.open_buys = vec![
        (XLE_ID.into(), dec!(10), Some(dec!(50))),
        (XLE_ID.into(), dec!(1), None),
    ];
    let plan = build(&req(Side::Buy, dollars("1000")), &i, &snaps, &p).expect("plan");
    // 5000 − 500 − 1 × 100 × 1.01 − 954.85.
    assert_eq!(plan.cash_after, "3444.15");

    p.equity = None;
    let plan = build(&req(Side::Buy, dollars("1000")), &i, &snaps, &p).expect("plan");
    assert_eq!(plan.weight_before_pct, None);
    let v = serde_json::to_value(&plan).expect("json");
    assert!(v.get("weightAfterPct").is_none());
}

#[test]
fn guided_plans_are_kept_ten_minutes() {
    let planner = GuidedPlanner::new();
    let i = inst(false);
    let snaps = [snapshot("189.99", "190.01", "1")];
    let plan = build(&req(Side::Buy, dollars("1000")), &i, &snaps, &portfolio()).expect("plan");
    planner.insert(
        plan.clone(),
        Money::Practice,
        TradeReason::CorePlan,
        None,
        now(),
    );
    let got = planner
        .get("plan-1", now() + Duration::minutes(9))
        .expect("kept");
    assert_eq!(got.plan, plan);
    assert_eq!(got.money, Money::Practice);
    assert_eq!(got.reason, TradeReason::CorePlan);
    assert!(
        planner
            .get("plan-1", now() + Duration::minutes(10))
            .is_none()
    );
    assert!(planner.is_empty());

    // The store is bounded.
    for n in 0..(MAX_STORED_PLANS + 5) {
        let mut p = plan.clone();
        p.plan_id = format!("p{n}");
        planner.insert(
            p,
            Money::Real,
            TradeReason::Other,
            None,
            now() + Duration::seconds(n as i64),
        );
    }
    assert_eq!(planner.len(), MAX_STORED_PLANS);
    assert!(planner.get("p0", now()).is_none());
}

fn deps<'a>(
    api: Arc<FakeApi>,
    db: &'a Arc<Db>,
    funds: &'a BroadFunds,
    planner: &'a GuidedPlanner,
    mode: (Mode, Money),
) -> PlanDeps<'a> {
    PlanDeps {
        api,
        db,
        broad_funds: funds,
        planner,
        mode,
        account: Some(SelectedAccount {
            id: ACCOUNT,
            subtype: Some(AccountSubtype::Margin),
        }),
        now: now(),
    }
}

#[tokio::test]
async fn guided_plan_order_reads_only_and_sends_nothing() {
    let api = Arc::new(
        FakeApi::new().with_snapshots(vec![snapshot_value(AAPL_ID, "189.99", "190.01", "1")]),
    );
    let db = Arc::new(Db::open_in_memory().expect("db"));
    let funds = BroadFunds::new();
    let planner = GuidedPlanner::new();
    let d = deps(
        api.clone(),
        &db,
        &funds,
        &planner,
        (Mode::Guided, Money::Real),
    );
    let plan = plan_order(&d, &req(Side::Buy, dollars("1000")))
        .await
        .expect("plan");
    assert_eq!(plan.quantity, "5.2364");
    assert!(planner.get(&plan.plan_id, now()).is_some());
    let calls = api.calls();
    assert!(!calls.is_empty());
    assert!(calls.iter().all(|c| c.method == Method::GET), "{calls:?}");
    assert!(api.submits().is_empty());
    assert!(api.mutations().is_empty());
    assert!(!calls.iter().any(|c| c.path.ends_with("/orders/preview")));
}

#[tokio::test]
async fn guided_plan_order_is_guided_only_and_practice_needs_an_account() {
    let api = Arc::new(
        FakeApi::new().with_snapshots(vec![snapshot_value(AAPL_ID, "189.99", "190.01", "1")]),
    );
    let db = Arc::new(Db::open_in_memory().expect("db"));
    let funds = BroadFunds::new();
    let planner = GuidedPlanner::new();

    let d = deps(api.clone(), &db, &funds, &planner, (Mode::Pro, Money::Real));
    let err = plan_order(&d, &req(Side::Buy, dollars("1000")))
        .await
        .expect_err("pro");
    assert_eq!(err.kind, ErrorKind::Blocked);
    assert_eq!(err.message, GUIDED_ONLY_MESSAGE);
    assert!(api.calls().is_empty());

    let d = deps(
        api.clone(),
        &db,
        &funds,
        &planner,
        (Mode::Guided, Money::Practice),
    );
    let err = plan_order(&d, &req(Side::Buy, dollars("1000")))
        .await
        .expect_err("no practice account");
    assert_eq!(err.kind, ErrorKind::Blocked);
    assert_eq!(err.message, ledger::NO_ACCOUNT_MESSAGE);

    // With a practice account: practice cash, no real balances read.
    ledger::create_account(&db, dec!(10000), now()).expect("account");
    let before = api.calls().len();
    let plan = plan_order(&d, &req(Side::Buy, dollars("1000")))
        .await
        .expect("practice plan");
    assert_eq!(plan.cash_after, "9000.00");
    let calls = api.calls();
    assert!(
        !calls[before..]
            .iter()
            .any(|c| c.path.contains("/balances") || c.path.contains("/accounts/")),
        "{calls:?}"
    );
    assert!(calls.iter().all(|c| c.method == Method::GET));
    assert_eq!(
        planner.get(&plan.plan_id, now()).expect("kept").money,
        Money::Practice
    );

    // Real money without a selected account.
    let mut d = deps(api, &db, &funds, &planner, (Mode::Guided, Money::Real));
    d.account = None;
    assert_eq!(
        plan_order(&d, &req(Side::Buy, dollars("1000")))
            .await
            .expect_err("no account")
            .kind,
        ErrorKind::NotConnected
    );
}
