//! `guided_instrument_fit` tests (N4-05).

use std::sync::atomic::{AtomicUsize, Ordering};

use chrono::TimeZone;
use reqwest::Method;
use serde_json::{Value, json};

use super::*;
use crate::error::ErrorKind;
use crate::testing::fake_api::{
    AAPL_ID, ACCOUNT, FakeApi, XLE_ID, instrument, option_position, position,
};

const OTHER_ID: &str = "2f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5d";

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 9, 15, 0, 0)
        .single()
        .expect("time")
}

struct World {
    api: Arc<FakeApi>,
    db: Arc<Db>,
    funds: BroadFunds,
    planner: GuidedPlanner,
    basis: FitBasis,
    now: DateTime<Utc>,
}

fn basis(money: Money) -> FitBasis {
    FitBasis {
        mode: Mode::Guided,
        money,
        epoch: 1,
        account_id: Some(ACCOUNT),
    }
}

/// Real money, portfolio value 10,000.
fn world(api: FakeApi) -> World {
    World {
        api: Arc::new(api.with_balance_field("equity", json!("10000.00"))),
        db: Arc::new(Db::open_in_memory().expect("db")),
        funds: BroadFunds::new(),
        planner: GuidedPlanner::new(),
        basis: basis(Money::Real),
        now: now(),
    }
}

impl World {
    async fn fit_with(
        &self,
        id: &str,
        basis: &(dyn Fn() -> FitBasis + Send + Sync),
    ) -> Result<InstrumentFit, AppError> {
        let deps = FitDeps {
            api: self.api.clone(),
            db: &self.db,
            broad_funds: &self.funds,
            planner: &self.planner,
            basis,
            now: self.now,
        };
        instrument_fit(&deps, id).await
    }

    async fn fit(&self, id: &str) -> Result<InstrumentFit, AppError> {
        self.fit_with(id, &|| self.basis).await
    }

    fn sector_reads(&self) -> usize {
        self.api.calls_to(Method::GET, "/fundamentals").len()
    }
}

fn held(symbol: &str, id: &str, value: &str) -> Value {
    let mut p = position(symbol, id, "10", true);
    p["market_value"] = json!(value);
    p
}

fn uuid(n: usize) -> String {
    format!("3f5a1a4e-5b3e-4d8f-9b7a-{n:012}")
}

fn offline() -> AppError {
    AppError::network("offline")
}

#[tokio::test]
async fn fit_shows_what_is_owned_and_the_example_at_the_same_portfolio_value() {
    let w = world(
        FakeApi::new()
            .with_positions(vec![
                held("AAPL", AAPL_ID, "500.00"),
                held("OTH", OTHER_ID, "100"),
            ])
            .with_sector(AAPL_ID, Ok(json!("Technology")))
            .with_sector(OTHER_ID, Ok(json!("Technology"))),
    );
    let fit = w.fit(AAPL_ID).await.expect("fit");
    assert_eq!(
        serde_json::to_value(&fit).expect("json"),
        json!({
            "money": "real", "instrumentId": AAPL_ID, "symbol": "AAPL",
            "owned": { "value": "500.00", "weightPct": "5" },
            "exampleAmount": "1000.00", "weightAfterPct": "15", "limitPct": "10",
            "overLimit": true, "sector": "Technology", "sameSectorCount": 1,
            "asOf": "2026-12-09T15:00:00Z"
        })
    );
    let calls = w.api.calls();
    assert!(calls.iter().all(|c| c.method == Method::GET), "{calls:?}");
    assert!(w.planner.is_empty(), "no plan is stored");

    // Nothing owned, nothing known about the sector: nulls, not missing fields.
    let fit = world(FakeApi::new()).fit(AAPL_ID).await.expect("fit");
    let wire = serde_json::to_value(&fit).expect("json");
    assert_eq!(wire["owned"], Value::Null);
    assert_eq!(wire["sector"], Value::Null);
    assert_eq!(wire["sameSectorCount"], Value::Null);
    assert_eq!(
        (&wire["weightAfterPct"], &wire["overLimit"]),
        (&json!("10"), &json!(false))
    );
    assert_eq!(wire.as_object().map(serde_json::Map::len), Some(11));
}

/// The weights are those of `guided_plan_order` for an order of exactly $1,000.
#[tokio::test]
async fn fit_agrees_with_guided_plan_order_for_both_kinds_of_money() {
    for money in [Money::Real, Money::Practice] {
        let quote = json!({
            "instrument_id": AAPL_ID, "symbol": "AAPL",
            "session": { "ohlv_applicable": true, "change_percent": "1" },
            "last_quote": { "bid": "100.00", "ask": "100.00" },
            "last_trade": { "price": "100.00", "size": 1 },
            "short_sale_restricted": false
        });
        let mut w = world(
            FakeApi::new()
                .with_positions(vec![held("AAPL", AAPL_ID, "700.00")])
                .with_snapshots(vec![quote]),
        );
        w.basis = basis(money);
        if money == Money::Practice {
            buy_in_practice(&w.db, AAPL_ID, "AAPL", dec!(7));
        }
        let req = GuidedOrderRequest {
            instrument_id: AAPL_ID.into(),
            side: Side::Buy,
            amount: GuidedAmount {
                quantity: Some("10".into()),
                ..Default::default()
            },
            order_type: None,
            limit_price: Some("100".into()),
            time_in_force: None,
            reason: TradeReason::CorePlan,
            reason_note: None,
        };
        let plan = plan_order(
            &PlanDeps {
                api: w.api.clone(),
                db: &w.db,
                broad_funds: &w.funds,
                planner: &w.planner,
                mode: (Mode::Guided, money),
                account: Some(SelectedAccount {
                    id: ACCOUNT,
                    subtype: None,
                }),
                now: now(),
            },
            &req,
        )
        .await
        .expect("plan");
        assert_eq!(plan.estimated_amount, "1000.00");
        let fit = w.fit(AAPL_ID).await.expect("fit");
        assert_eq!(fit.money, money);
        assert_eq!(fit.weight_after_pct, plan.weight_after_pct);
        let owned = fit.owned.expect("owned");
        assert_eq!(owned.weight_pct, plan.weight_before_pct);
        assert_eq!(owned.value, "700.00");
    }
}

/// A practice account of 10,000 that bought `quantity` at 100.
fn buy_in_practice(db: &Db, id: &str, symbol: &str, quantity: Decimal) {
    ledger::create_account(db, dec!(10000), now()).expect("account");
    let order = ledger::NewPaperOrder {
        draft_json: "{}".into(),
        instrument_id: id.into(),
        symbol: symbol.into(),
        side: PaperSide::Buy,
        quantity,
        order_type: PaperOrderType::Market,
        limit_price: None,
        time_in_force: ledger::PaperTimeInForce::Day,
        guided_plan_id: None,
    };
    let order = ledger::place_order(db, &order, now()).expect("order");
    ledger::fill_order(db, &order.id, dec!(100), now()).expect("fill");
}

#[tokio::test]
async fn fit_over_limit_is_decided_before_rounding() {
    // 10.004% and 10.0%: both shown as "10", only one over the limit of 10%.
    for (value, over) in [("0.40", true), ("0.00", false)] {
        let w = world(FakeApi::new().with_positions(vec![held("AAPL", AAPL_ID, value)]));
        let fit = w.fit(AAPL_ID).await.expect("fit");
        assert_eq!(fit.weight_after_pct.as_deref(), Some("10"));
        assert_eq!(fit.limit_pct.as_deref(), Some("10"));
        assert_eq!(fit.over_limit, over, "{value}");
    }
}

#[tokio::test]
async fn fit_short_and_option_positions_are_not_owned_shares() {
    let mut short = position("AAPL", AAPL_ID, "10", false);
    short["market_value"] = json!("-2000.00");
    let option = option_position("AAPL  270115C00190000", &uuid(1), "1", true);
    let w = world(
        FakeApi::new()
            .with_positions(vec![short, option])
            .with_sector(AAPL_ID, Ok(json!("Technology"))),
    );
    let fit = w.fit(AAPL_ID).await.expect("fit");
    assert_eq!(fit.owned, None);
    assert_eq!(fit.weight_after_pct.as_deref(), Some("10"));
    assert_eq!(fit.same_sector_count, Some(0), "an option isn't a company");
    assert_eq!(w.sector_reads(), 1);
}

#[tokio::test]
async fn fit_a_broad_fund_has_no_limit_and_no_sector() {
    // The shipped list's first symbol, resolved to this id.
    let symbol = crate::learn::broad_funds().expect("list")[0].symbol.clone();
    let w = world(
        FakeApi::new()
            .with_instrument(instrument(&symbol, OTHER_ID))
            .with_positions(vec![
                held(&symbol, OTHER_ID, "9000.00"),
                held("AAPL", AAPL_ID, "500.00"),
            ])
            .with_sector(AAPL_ID, Ok(json!("Technology"))),
    );
    let fit = w.fit(OTHER_ID).await.expect("fit");
    assert_eq!(fit.weight_after_pct.as_deref(), Some("100"));
    assert_eq!((fit.limit_pct, fit.over_limit), (None, false));
    assert_eq!((fit.sector, fit.same_sector_count), (None, None));
    assert_eq!(w.sector_reads(), 0);

    // Held next to a company, it isn't one: its sector isn't asked.
    let fit = w.fit(AAPL_ID).await.expect("fit");
    assert_eq!(fit.same_sector_count, Some(0));
    assert_eq!(w.sector_reads(), 1);
}

#[tokio::test]
async fn fit_unreadable_holdings_are_an_error() {
    let w = world(FakeApi::new().with_positions(vec![json!({ "instrument_id": 5 })]));
    w.fit(AAPL_ID).await.expect_err("positions");

    // Practice: no account, then a holding without a price right now.
    let mut w = world(FakeApi::new());
    w.basis = basis(Money::Practice);
    let err = w.fit(AAPL_ID).await.expect_err("no practice account");
    assert_eq!(err.message, ledger::NO_ACCOUNT_MESSAGE);
    buy_in_practice(&w.db, AAPL_ID, "AAPL", dec!(7));
    let err = w.fit(AAPL_ID).await.expect_err("no price");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Blocked, "No live price for AAPL right now.")
    );
    // Another instrument: you own none of it, but the portfolio's value isn't known.
    let fit = w.fit(XLE_ID).await.expect("fit");
    assert_eq!((fit.owned, fit.weight_after_pct), (None, None));
    assert!(!fit.over_limit);
    assert_eq!(fit.limit_pct.as_deref(), Some("10"));
}

#[tokio::test]
async fn fit_a_portfolio_without_value_has_no_weights() {
    let w = world(FakeApi::new().with_positions(vec![held("AAPL", AAPL_ID, "500.00")]));
    let api = FakeApi::new().with_positions(vec![held("AAPL", AAPL_ID, "500.00")]);
    let w = World {
        api: Arc::new(api.with_balance_field("equity", json!("0"))),
        ..w
    };
    let fit = w.fit(AAPL_ID).await.expect("fit");
    let owned = fit.owned.expect("owned");
    assert_eq!((owned.value.as_str(), owned.weight_pct), ("500.00", None));
    assert_eq!((fit.weight_after_pct, fit.over_limit), (None, false));
}

#[tokio::test]
async fn fit_one_unknown_sector_makes_the_count_unknown_but_never_fails() {
    for unknown in [Ok(Value::Null), Ok(json!(" ")), Err(offline())] {
        let failed = unknown.is_err();
        let w = world(
            FakeApi::new()
                .with_positions(vec![
                    held("AAPL", AAPL_ID, "1"),
                    held("XLE", XLE_ID, "1"),
                    held("OTH", OTHER_ID, "1"),
                ])
                .with_sector(AAPL_ID, Ok(json!("Technology")))
                .with_sector(OTHER_ID, Ok(json!("Technology")))
                .with_sector(XLE_ID, unknown),
        );
        let fit = w.fit(AAPL_ID).await.expect("fit");
        assert_eq!(fit.sector.as_deref(), Some("Technology"));
        assert_eq!(fit.same_sector_count, None);
        // For the instrument itself: no sector, so nothing to count either.
        let fit = w.fit(XLE_ID).await.expect("fit");
        assert_eq!((fit.sector, fit.same_sector_count), (None, None));
        // What was read is remembered for a day; a failed read is tried again.
        assert_eq!(w.sector_reads(), if failed { 4 } else { 3 });
        let later = World {
            now: now() + Duration::hours(SECTOR_HOURS),
            ..w
        };
        later.fit(AAPL_ID).await.expect("fit");
        assert_eq!(later.sector_reads(), if failed { 7 } else { 6 });
    }
}

#[tokio::test]
async fn fit_the_number_of_sector_reads_is_bounded() {
    let many = |count: usize| {
        let positions = (0..count).map(|n| held(&format!("C{n}"), &uuid(n), "1"));
        let mut api = FakeApi::new()
            .with_positions(positions.collect())
            .with_sector(AAPL_ID, Ok(json!("Technology")));
        for n in 0..count {
            let sector = if n % 2 == 0 { "Technology" } else { "Energy" };
            api = api.with_sector(&uuid(n), Ok(json!(sector)));
        }
        world(api)
    };
    let w = many(MAX_SECTOR_COMPANIES);
    let fit = w.fit(AAPL_ID).await.expect("fit");
    assert_eq!(fit.same_sector_count, Some(15));
    assert_eq!(w.sector_reads(), MAX_SECTOR_COMPANIES + 1);

    let w = many(MAX_SECTOR_COMPANIES + 1);
    let fit = w.fit(AAPL_ID).await.expect("fit");
    assert_eq!(fit.sector.as_deref(), Some("Technology"));
    assert_eq!(fit.same_sector_count, None);
    assert_eq!(w.sector_reads(), 1);
}

#[tokio::test]
async fn fit_is_for_guided_mode_and_for_stocks_and_funds() {
    let mut w = world(FakeApi::new());
    w.basis.mode = Mode::Pro;
    let err = w.fit(AAPL_ID).await.expect_err("pro");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Blocked, FIT_GUIDED_ONLY_MESSAGE)
    );
    w.basis = basis(Money::Real);
    let err = w.fit("AAPL").await.expect_err("not an id");
    assert_eq!(err.kind, ErrorKind::Validation);
    assert!(w.api.calls().is_empty());
    w.basis.account_id = None;
    let err = w.fit(AAPL_ID).await.expect_err("not connected");
    assert_eq!(err.kind, ErrorKind::NotConnected);

    let mut option = instrument("AAPL  270115C00190000", OTHER_ID);
    option["instrument_type"] = json!("OPTION");
    let mut index = instrument("SPX", OTHER_ID);
    index["instrument_type"] = json!("INDEX");
    for (other, message) in [(option, rules::MSG_OPTION), (index, rules::MSG_INSTRUMENT)] {
        let w = world(FakeApi::new().with_instrument(other));
        let err = w.fit(OTHER_ID).await.expect_err(message);
        assert_eq!(
            (err.kind, err.message.as_str()),
            (ErrorKind::Blocked, message)
        );
    }
}

#[tokio::test]
async fn fit_is_dropped_when_the_money_or_account_changes_during_the_reads() {
    let before = basis(Money::Real);
    for after in [
        basis(Money::Practice),
        FitBasis { epoch: 3, ..before },
        FitBasis {
            account_id: Some(ACCOUNT + 1),
            ..before
        },
        FitBasis {
            account_id: None,
            ..before
        },
    ] {
        // Also when the reads failed.
        for id in [AAPL_ID, OTHER_ID] {
            let reads = AtomicUsize::new(0);
            let changing = || match reads.fetch_add(1, Ordering::SeqCst) {
                0 => before,
                _ => after,
            };
            let w = world(FakeApi::new());
            let err = w.fit_with(id, &changing).await.expect_err("changed");
            assert_eq!(
                (err.kind, err.message.as_str()),
                (ErrorKind::Blocked, FIT_CHANGED_MESSAGE)
            );
        }
    }
}
