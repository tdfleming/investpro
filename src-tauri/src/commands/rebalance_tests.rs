//! A coach rebalance from its stored orders to the submitted batch (SAFETY.md §9.3 N-10),
//! through the real preview, gate and practice engine. ClearStreet is a fake.

use std::sync::{Arc, Mutex};

use chrono::{Duration, TimeZone};
use reqwest::Method;
use serde_json::{Value, json};

use super::*;
use crate::clearstreet::read_only::ReadOnlyClient;
use crate::coach::chat::Basis;
use crate::coach::proposals::{CoachProposal, MSG_EXPIRED, MSG_MISMATCH, MSG_UNSUPPORTED, new_id};
use crate::commands::paper::{self as paper_cmd, PaperDeps};
use crate::db::{self, Db, JournalMoney, JournalOutcome, JournalRow};
use crate::guided::plan::PlanInput;
use crate::history::TradingCalendar;
use crate::learn::BroadFunds;
use crate::orders::validate::msg_fractional;
use crate::paper::engine::{PaperEngine, guided_rules};
use crate::paper::ledger;
use crate::safety::dialog::fake::FakeDialog;
use crate::safety::guided::GuidedInputs;
use crate::safety::guided::test_support::guided_store;
use crate::safety::live::test_support::{MARGIN, live, turn_on};
use crate::safety::preview::{PreviewDeps, PreviewResult, PreviewStore, preview_batch_guided};
use crate::safety::submit::{SubmitDeps, SubmitResult, submit_batch};
use crate::testing::fake_api::{
    AAPL_ID, ACCOUNT, FakeApi, PreviewBehaviour, SubmitBehaviour, XLE_ID, instrument, position,
};

/// On the shipped broad-fund list, so it is the core fund here.
const VTI_ID: &str = "2f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5d";

fn now() -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 9, 15, 0, 0)
        .single()
        .expect("time")
}

fn snap(id: &str, symbol: &str, price: &str) -> Value {
    json!({
        "instrument_id": id, "symbol": symbol,
        "session": { "ohlv_applicable": true },
        "last_quote": { "bid": price, "ask": price },
        "last_trade": { "price": price, "size": 1 },
        "short_sale_restricted": false
    })
}

/// 100 AAPL worth 20,000 in a portfolio of 100,000, and `cash`.
fn clearstreet(cash: &str) -> FakeApi {
    let mut apple = position("AAPL", AAPL_ID, "100", true);
    apple["market_value"] = json!("20000");
    FakeApi::new()
        .with_instrument(instrument("VTI", VTI_ID))
        .with_positions(vec![apple])
        .with_balance_field("settled_cash", json!(cash))
        .with_snapshots(vec![
            snap(AAPL_ID, "AAPL", "200"),
            snap(VTI_ID, "VTI", "300"),
            snap(XLE_ID, "XLE", "90"),
        ])
}

/// Accepted: 80 / 15 / 5, at most 10 % in one company.
fn db_with_plan() -> Arc<Db> {
    let db = Db::open_in_memory().expect("db");
    let plan: PlanInput = serde_json::from_value(json!({
        "title": "My plan", "summary": "",
        "targetMix": { "corePct": "80", "companiesPct": "15", "cashPct": "5" },
        "limits": { "positionLimitPct": "10", "hardCeilingPct": "35", "coolOffOverPct": "20",
            "driftBandPct": "5" },
        "reviewEvery": "quarter", "wontDo": [], "source": "user"
    }))
    .expect("plan");
    let draft = plan::save_draft(&db, &plan, now()).expect("draft");
    plan::accept(&db, draft.version, &draft.created_at, now()).expect("accepted");
    Arc::new(db)
}

struct World {
    api: Arc<FakeApi>,
    db: Arc<Db>,
    funds: Arc<BroadFunds>,
    planner: GuidedPlanner,
    chats: Arc<Chats>,
    basis: Arc<Mutex<Option<Basis>>>,
    money: Money,
}

impl World {
    fn new(api: FakeApi, money: Money) -> Self {
        let chats = Chats::new(Arc::new(|_| {}));
        let basis = Arc::new(Mutex::new(Some(Basis {
            money,
            mode_epoch: 1,
            account_id: ACCOUNT,
            revoked: 0,
        })));
        let present = basis.clone();
        chats.set_basis(Arc::new(move || *present.lock().expect("lock")));
        Self {
            api: Arc::new(api),
            db: db_with_plan(),
            funds: Arc::new(BroadFunds::new()),
            planner: GuidedPlanner::new(),
            chats,
            basis,
            money,
        }
    }

    fn deps(&self) -> PlanDeps<'_> {
        PlanDeps {
            api: self.api.clone(),
            db: &self.db,
            broad_funds: &self.funds,
            planner: &self.planner,
            mode: (Mode::Guided, self.money),
            account: Some(MARGIN),
            now: now(),
        }
    }

    /// Stores a rebalance and returns its id.
    fn propose(&self, orders: &[(&str, Side, &str)]) -> String {
        let orders: Vec<ProposedOrder> = orders
            .iter()
            .map(|(symbol, side, quantity)| ProposedOrder {
                instrument_id: match *symbol {
                    "AAPL" => AAPL_ID,
                    "VTI" => VTI_ID,
                    _ => XLE_ID,
                }
                .into(),
                symbol: (*symbol).into(),
                name: (*symbol).into(),
                side: *side,
                quantity: quantity.parse().expect("quantity"),
            })
            .collect();
        let proposal = CoachProposal::Rebalance {
            proposal_id: new_id(),
            lines: orders.iter().map(ProposedOrder::line).collect(),
            explanation: "Why.".into(),
        };
        let ticket = self.chats.ticket().expect("ticket");
        self.chats
            .store_proposal(ticket, &proposal, Some(orders), now())
            .expect("stored");
        proposal.id().to_owned()
    }

    async fn drafts(&self, id: &str) -> ProposalDrafts {
        proposal_to_drafts(&self.deps(), &self.chats, id)
            .await
            .expect("drafts")
    }

    fn seeds(&self, id: &str, drafts: &[OrderDraft]) -> Result<Vec<TradeSeed>, AppError> {
        let account = (self.money == Money::Real).then_some(ACCOUNT);
        journal_seeds(
            &self.planner,
            &self.chats,
            id,
            self.money,
            account,
            drafts,
            now(),
        )
    }

    /// Oldest first.
    fn journal(&self) -> Vec<JournalRow> {
        let query = db::JournalQuery {
            limit: 100,
            ..Default::default()
        };
        let mut rows = db::list_journal_entries(&self.db, &query).expect("journal");
        rows.reverse();
        rows
    }

    /// A real preview store that reads this plan.
    fn store(&self) -> Arc<PreviewStore> {
        let store = guided_store();
        store.set_guided_inputs(GuidedInputs {
            db: self.db.clone(),
            broad_funds: self.funds.clone(),
            calendar: Arc::new(TradingCalendar::default()),
            subtype: Arc::new(|_| None),
        });
        store
    }

    async fn preview(
        &self,
        store: &Arc<PreviewStore>,
        id: &str,
        drafts: &[OrderDraft],
    ) -> Result<PreviewResult, AppError> {
        let seeds = preview_seeds(&self.deps(), &self.chats, id, drafts).await?;
        let deps = PreviewDeps {
            api: self.api.as_ref(),
            store,
            db: None,
        };
        preview_batch_guided(&deps, ACCOUNT, drafts, Utc::now(), seeds).await
    }

    async fn submit(
        &self,
        store: &Arc<PreviewStore>,
        dialog: &Arc<FakeDialog>,
        token: &str,
    ) -> Result<SubmitResult, AppError> {
        let (live, _) = live();
        turn_on(&live).await;
        let deps = SubmitDeps {
            api: self.api.as_ref(),
            previews: store,
            live: &live,
            dialog: dialog.clone(),
            db: self.db.clone(),
            account: MARGIN,
            current_account: &|| Some(ACCOUNT),
            track_unknown: &|_, _| {},
        };
        submit_batch(&deps, token).await
    }
}

/// A practice order at `limit` (MARKET when `None`), filled at 90 when `fill`.
fn practice_order(
    db: &Db,
    (symbol, id): (&str, &str),
    side: Side,
    quantity: Decimal,
    limit: Option<Decimal>,
    fill: bool,
) {
    use crate::paper::ledger::{NewPaperOrder, PaperOrderType, PaperSide, PaperTimeInForce};
    let order = NewPaperOrder {
        draft_json: "{}".into(),
        instrument_id: id.into(),
        symbol: symbol.into(),
        side: if side == Side::Buy {
            PaperSide::Buy
        } else {
            PaperSide::Sell
        },
        quantity,
        order_type: match limit {
            Some(_) => PaperOrderType::Limit,
            None => PaperOrderType::Market,
        },
        limit_price: limit,
        time_in_force: PaperTimeInForce::Day,
        guided_plan_id: None,
    };
    let order = ledger::place_order(db, &order, now()).expect("order");
    if fill {
        ledger::fill_order(db, &order.id, dec!(90), now()).expect("fill");
    }
}

fn symbols(drafts: &[OrderDraft]) -> Vec<&str> {
    drafts.iter().map(|d| d.symbol.as_str()).collect()
}

fn not_added(d: &ProposalDrafts) -> Vec<(&str, &str)> {
    let rows = d.not_added.iter();
    rows.map(|n| (n.symbol.as_str(), n.message.as_str()))
        .collect()
}

/// The cash rule: money from a sell in the same batch doesn't count, and a later buy sees
/// what an earlier one uses. The blocked order comes back with the rule's own words.
#[tokio::test]
async fn n10_coach_order_proposal_blocked_draft_not_added() {
    let w = World::new(clearstreet("16000"), Money::Real);
    let id = w.propose(&[
        ("AAPL", Side::Sell, "60"),
        ("VTI", Side::Buy, "50"),
        ("XLE", Side::Buy, "20"),
    ]);
    let d = w.drafts(&id).await;
    assert_eq!(symbols(&d.drafts), ["AAPL", "VTI"]);
    let rows = not_added(&d);
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, "XLE");
    assert!(rows[0].1.contains("settled cash"), "{rows:?}");

    // The draft `guided_plan_order` would make: a protected DAY limit order.
    let wire = serde_json::to_value(&d).expect("json");
    let buy = &wire["drafts"][1];
    assert_eq!(buy["orderType"], "LIMIT");
    assert_eq!(buy["timeInForce"], "DAY");
    assert_eq!(buy["strategy"], "SOR");
    assert_eq!(buy["limitPrice"], "301.5");
    assert_eq!(wire["notAdded"][0]["symbol"], "XLE");
    assert!(!wire.to_string().contains("token"), "{wire}");
    // Only reads, and nothing previewed.
    assert!(w.api.calls().iter().all(|c| c.method == Method::GET));
    assert!(w.journal().is_empty());
}

/// N-2 for more than is owned, the field checks, and the plan itself.
#[tokio::test]
async fn orders_that_break_a_rule_or_lead_away_from_the_plan_are_not_added() {
    let mut whole = instrument("XLE", XLE_ID);
    whole["is_fractionable"] = json!(false);
    let mut apple = position("AAPL", AAPL_ID, "100", true);
    apple["market_value"] = json!("20000");
    let mut energy = position("XLE", XLE_ID, "10", true);
    energy["market_value"] = json!("900");
    let api = clearstreet("80000")
        .with_instrument(whole)
        .with_positions(vec![apple, energy]);
    let w = World::new(api, Money::Real);
    let id = w.propose(&[
        ("AAPL", Side::Sell, "101"),
        ("XLE", Side::Buy, "1.5"),
        ("VTI", Side::Buy, "10"),
    ]);
    let d = w.drafts(&id).await;
    assert_eq!(symbols(&d.drafts), ["VTI"]);
    assert_eq!(
        not_added(&d),
        [
            (
                "AAPL",
                "Guided mode can't sell more than you own. You own 100 of AAPL."
            ),
            ("XLE", msg_fractional("XLE").as_str()),
        ]
    );

    // Companies are at 20.9 % and the plan wants 15 %: a company is trimmed, not added to.
    let id = w.propose(&[("XLE", Side::Buy, "10")]);
    assert_eq!(not_added(&w.drafts(&id).await), [("XLE", MSG_WRONG_WAY)]);

    // After the sell there is room for companies, but not for this much of one.
    let id = w.propose(&[("AAPL", Side::Sell, "90"), ("XLE", Side::Buy, "120")]);
    let d = w.drafts(&id).await;
    assert_eq!(symbols(&d.drafts), ["AAPL"]);
    assert_eq!(
        not_added(&d),
        [(
            "XLE",
            "This would put XLE above your limit of 10% for one company."
        )]
    );
}

/// A company above the limit may be trimmed even when companies together are on target.
#[tokio::test]
async fn a_company_over_the_limit_can_be_trimmed_on_target() {
    let mut apple = position("AAPL", AAPL_ID, "75", true);
    apple["market_value"] = json!("15000");
    let mut energy = position("XLE", XLE_ID, "1", true);
    energy["market_value"] = json!("90");
    let w = World::new(
        clearstreet("80000").with_positions(vec![apple, energy]),
        Money::Real,
    );
    let id = w.propose(&[("AAPL", Side::Sell, "25"), ("XLE", Side::Buy, "50")]);
    assert_eq!(symbols(&w.drafts(&id).await.drafts), ["AAPL", "XLE"]);
}

/// The preview has the last word: it reads everything again.
#[tokio::test]
async fn n10_coach_rebalance_rechecked_at_preview() {
    let w = World::new(clearstreet("80000"), Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50"), ("VTI", Side::Buy, "50")]);
    let d = w.drafts(&id).await;
    assert_eq!(d.drafts.len(), 2);

    // Most of the shares were sold elsewhere in the meantime.
    w.api
        .set_positions(vec![position("AAPL", AAPL_ID, "10", true)]);
    let store = w.store();
    let err = w
        .preview(&store, &id, &d.drafts)
        .await
        .expect_err("blocked");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (
            ErrorKind::Blocked,
            "AAPL: This trade wouldn't bring you closer to your plan."
        )
    );
    // And the gate's own rules, without the plan's recheck in front of them.
    let seeds = w.seeds(&id, &d.drafts).expect("seeds");
    let deps = PreviewDeps {
        api: w.api.as_ref(),
        store: &store,
        db: None,
    };
    let err = preview_batch_guided(&deps, ACCOUNT, &d.drafts, Utc::now(), seeds)
        .await
        .expect_err("blocked");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (
            ErrorKind::Blocked,
            "Guided mode can't sell more than you own. You own 10 of AAPL."
        )
    );
    assert!(w.api.submits().is_empty());
}

/// One preview, one native dialog with every order, one request, one entry per order.
#[tokio::test]
async fn a_rebalance_is_one_batch_with_one_dialog_and_an_entry_per_order() {
    let api = clearstreet("80000").on_submit(SubmitBehaviour::Statuses(vec!["NEW", "REJECTED"]));
    let w = World::new(api, Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50"), ("VTI", Side::Buy, "50")]);
    let d = w.drafts(&id).await;
    let store = w.store();
    let res = w.preview(&store, &id, &d.drafts).await.expect("preview");
    assert_eq!(res.ready_count, 2);
    assert!(w.journal().is_empty(), "nothing before the dialog");

    let declined = Arc::new(FakeDialog::answers([false]));
    let err = w.submit(&store, &declined, &res.token).await;
    assert_eq!(err.expect_err("declined").kind, ErrorKind::CancelledByUser);
    assert!(w.journal().is_empty() && w.api.submits().is_empty());

    let dialog = Arc::new(FakeDialog::answers([true]));
    let out = w.submit(&store, &dialog, &res.token).await.expect("sent");
    assert_eq!((out.accepted.len(), out.rejected.len()), (1, 1));
    let shown = dialog.shown.lock().expect("lock").clone();
    assert_eq!(shown.len(), 1);
    for part in [
        "SELL 50 AAPL",
        "BUY 50 VTI",
        "reason: Rebalancing to my plan",
    ] {
        assert!(shown[0].1.contains(part), "{part}: {}", shown[0].1);
    }
    assert_eq!(w.api.submits().len(), 1);

    let rows = w.journal();
    assert_eq!(rows.len(), 2);
    for (row, (symbol, side, outcome)) in rows.iter().zip([
        ("AAPL", "SELL", JournalOutcome::Submitted),
        ("VTI", "BUY", JournalOutcome::NotSent),
    ]) {
        assert_eq!(row.symbol.as_deref(), Some(symbol));
        assert_eq!(row.side.as_deref(), Some(side));
        assert_eq!(row.reason.as_deref(), Some("rebalancing"));
        assert_eq!(row.quantity.as_deref(), Some("50"));
        assert_eq!(row.plan_version, Some(1));
        assert_eq!(row.money, JournalMoney::Real);
        assert_eq!(row.client_order_ids.len(), 1);
        assert_eq!(row.outcome, Some(outcome));
    }
    assert_ne!(rows[0].client_order_ids, rows[1].client_order_ids);
    assert_eq!(rows[0].broker_order_ids.len(), 1);
    assert!(rows[1].broker_order_ids.is_empty());
}

/// An order ClearStreet refused at preview isn't sent, so it isn't in the journal.
#[tokio::test]
async fn an_order_rejected_at_preview_gets_no_entry() {
    let api = clearstreet("80000").with_preview(PreviewBehaviour::ErrorFor(vec!["VTI".into()]));
    let w = World::new(api, Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50"), ("VTI", Side::Buy, "50")]);
    let d = w.drafts(&id).await;
    let store = w.store();
    let res = w.preview(&store, &id, &d.drafts).await.expect("preview");
    assert_eq!(res.ready_count, 1);
    let dialog = Arc::new(FakeDialog::answers([true]));
    w.submit(&store, &dialog, &res.token).await.expect("sent");
    let rows = w.journal();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].symbol.as_deref(), Some("AAPL"));
}

/// The entries are written together, before the request: when one can't be, none is and
/// nothing is sent.
#[tokio::test]
async fn nothing_is_sent_when_an_entry_cant_be_written() {
    let w = World::new(clearstreet("80000"), Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50"), ("VTI", Side::Buy, "50")]);
    let d = w.drafts(&id).await;
    let store = w.store();
    let res = w.preview(&store, &id, &d.drafts).await.expect("preview");
    w.db.execute_batch_for_test(
        "CREATE TRIGGER no_vti BEFORE INSERT ON journal_entries WHEN NEW.symbol = 'VTI'
         BEGIN SELECT RAISE(ABORT, 'no'); END",
    )
    .expect("trigger");
    let dialog = Arc::new(FakeDialog::answers([true]));
    assert!(w.submit(&store, &dialog, &res.token).await.is_err());
    assert!(w.api.submits().is_empty());
    assert!(w.journal().is_empty());
}

/// The preview takes any of the proposal's drafts, once each and unchanged.
#[tokio::test]
async fn a_preview_holds_only_the_proposals_own_drafts() {
    let w = World::new(clearstreet("80000"), Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50"), ("VTI", Side::Buy, "50")]);
    let before = w.seeds(&id, &[]).expect_err("no drafts yet");
    assert_eq!(before.message, MSG_MISMATCH);
    let drafts = w.drafts(&id).await.drafts;
    assert_eq!(w.seeds(&id, &drafts[1..]).expect("subset").len(), 1);
    let reversed = [drafts[1].clone(), drafts[0].clone()];
    let seeds = w.seeds(&id, &reversed).expect("any order");
    assert_eq!(seeds[0].symbol, "VTI");

    let mut more = drafts.clone();
    more[1].quantity = "51".into();
    let twice = [drafts[0].clone(), drafts[0].clone()];
    let other = w.propose(&[("AAPL", Side::Sell, "50")]);
    let theirs = w.drafts(&other).await.drafts;
    for bad in [&more[..], &twice, &theirs, &[]] {
        let err = w.seeds(&id, bad).expect_err("refused");
        assert_eq!(
            (err.kind, err.message.as_str()),
            (ErrorKind::Blocked, MSG_MISMATCH)
        );
    }
    // Asking again makes new drafts; the old ones no longer count.
    w.drafts(&id).await;
    assert!(w.seeds(&id, &drafts).is_err());
    // A trade plan's id still goes to the trade plans.
    let err = w.seeds("plan-1", &drafts).expect_err("unknown");
    assert_eq!(err.message, crate::guided::journal::MSG_PLAN_EXPIRED);
}

#[tokio::test]
async fn c4_proposal_other_account_refused() {
    let w = World::new(clearstreet("80000"), Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50")]);
    let drafts = w.drafts(&id).await.drafts;
    // The gate's account, though nothing has told the coach about it yet.
    let mut deps = w.deps();
    deps.account = Some(crate::safety::live::SelectedAccount {
        id: 22070,
        subtype: None,
    });
    let err = proposal_to_drafts(&deps, &w.chats, &id)
        .await
        .expect_err("other account");
    assert_eq!(err.message, MSG_EXPIRED);
    let err = journal_seeds(
        &w.planner,
        &w.chats,
        &id,
        Money::Real,
        Some(22070),
        &drafts,
        now(),
    );
    assert_eq!(err.expect_err("other account").message, MSG_EXPIRED);
    // And once the session has changed, for either.
    if let Some(basis) = w.basis.lock().expect("lock").as_mut() {
        basis.account_id = 22070;
    }
    for deps in [deps, w.deps()] {
        let err = proposal_to_drafts(&deps, &w.chats, &id).await;
        assert_eq!(err.expect_err("other account").message, MSG_EXPIRED);
    }
}

#[tokio::test]
async fn drafts_need_guided_mode_a_plan_and_a_live_rebalance() {
    let w = World::new(clearstreet("80000"), Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50")]);
    let mut pro = w.deps();
    pro.mode = (Mode::Pro, Money::Real);
    let err = proposal_to_drafts(&pro, &w.chats, &id).await;
    assert_eq!(err.expect_err("pro").message, GUIDED_ONLY_MESSAGE);

    let mut late = w.deps();
    late.now = now() + Duration::minutes(proposals::TTL_MINUTES);
    let err = proposal_to_drafts(&late, &w.chats, &id).await;
    let err = err.expect_err("late");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Validation, MSG_EXPIRED)
    );

    let mut other = World::new(clearstreet("80000"), Money::Real);
    other.db = Arc::new(Db::open_in_memory().expect("db"));
    let id = other.propose(&[("AAPL", Side::Sell, "50")]);
    let err = proposal_to_drafts(&other.deps(), &other.chats, &id).await;
    assert_eq!(err.expect_err("no plan").message, MSG_NO_PLAN);

    // A suggestion that makes no orders.
    let alert = CoachProposal::Screener {
        proposal_id: new_id(),
        request: Default::default(),
        plain_filters: vec![],
        dropped: vec![],
    };
    let ticket = w.chats.ticket().expect("ticket");
    w.chats
        .store_proposal(ticket, &alert, None, now())
        .expect("stored");
    let err = proposal_to_drafts(&w.deps(), &w.chats, alert.id()).await;
    assert_eq!(err.expect_err("no orders").message, MSG_UNSUPPORTED);
}

/// The same path with practice money: the practice rules, dialog, ledger and journal, and
/// nothing but reads at ClearStreet.
#[tokio::test]
async fn a_practice_rebalance_is_one_practice_batch() {
    let w = World::new(clearstreet("0"), Money::Practice);
    ledger::create_account(&w.db, dec!(100000), now()).expect("account");
    // A little XLE, so buying more of it is a rebalance (L1).
    practice_order(
        &w.db,
        ("XLE", XLE_ID),
        Side::Buy,
        dec!(1),
        Some(dec!(90)),
        true,
    );
    let engine = PaperEngine::new(
        w.db.clone(),
        Arc::new(ReadOnlyClient::new(w.api.clone())),
        Arc::new(now),
        guided_rules(),
    );
    let (funds, api) = (w.funds.clone(), w.api.clone());
    engine.set_core_funds(Arc::new(move || {
        let (funds, api) = (funds.clone(), api.clone());
        Box::pin(async move { funds.list(api.as_ref()).await.expect("funds") })
    }));
    let id = w.propose(&[
        ("AAPL", Side::Sell, "5"),
        ("VTI", Side::Buy, "50"),
        ("XLE", Side::Buy, "50"),
    ]);
    let d = w.drafts(&id).await;
    assert_eq!(symbols(&d.drafts), ["VTI", "XLE"]);
    assert_eq!(
        not_added(&d),
        [(
            "AAPL",
            "Guided mode can't sell more than you own. You own 0 of AAPL."
        )]
    );
    let seeds = preview_seeds(&w.deps(), &w.chats, &id, &d.drafts)
        .await
        .expect("seeds");
    let mode = || (Money::Practice, 1u64);
    let res = paper_cmd::preview(&engine, &mode, &d.drafts, seeds)
        .await
        .expect("preview");
    assert_eq!(
        res.guided.as_ref().and_then(|g| g.acknowledge.clone()),
        None
    );
    let dialog = Arc::new(FakeDialog::answers([true]));
    let deps = PaperDeps {
        engine: &engine,
        money: &|| Money::Practice,
        dialog: dialog.clone(),
        db: w.db.clone(),
    };
    let out = paper_cmd::submit(&deps, &res.token).await.expect("placed");
    assert_eq!(out.filled.len(), 2);
    assert_eq!(dialog.shown.lock().expect("lock").len(), 1);
    let rows = w.journal();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row.money, JournalMoney::Practice);
        assert_eq!(row.reason.as_deref(), Some("rebalancing"));
        assert_eq!(row.client_order_ids.len(), 1);
        assert_eq!(row.outcome, Some(JournalOutcome::Filled));
    }
    assert!(w.api.calls().iter().all(|c| c.method == Method::GET));
}

/// An open ClearStreet order with its instrument and limit price.
fn open_order(symbol: &str, id: &str, side: &str, qty: &str, limit: &str) -> Value {
    let mut o = crate::testing::fake_api::order(&new_id(), symbol, side, qty, "NEW");
    o["instrument_id"] = json!(id);
    o["limit_price"] = json!(limit);
    o
}

/// M1: the orders of a first rebalance, still open, would be doubled by a second one.
#[tokio::test]
async fn m1_an_instrument_with_an_open_order_is_not_added() {
    let api = clearstreet("80000").with_open_orders(vec![
        open_order("AAPL", AAPL_ID, "SELL", "50", "199"),
        open_order("VTI", VTI_ID, "BUY", "50", "301.5"),
    ]);
    let w = World::new(api, Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "10"), ("VTI", Side::Buy, "10")]);
    let d = w.drafts(&id).await;
    assert!(d.drafts.is_empty(), "{:?}", d.drafts);
    assert_eq!(
        not_added(&d),
        [
            ("AAPL", msg_open_order("AAPL").as_str()),
            ("VTI", msg_open_order("VTI").as_str()),
        ]
    );
    assert_eq!(
        msg_open_order("AAPL"),
        "You already have an open order for AAPL. Wait until it fills, or cancel it first."
    );
}

/// M1: open orders count in the mix as if they had filled.
#[tokio::test]
async fn m1_open_orders_count_in_the_mix() {
    let mut apple = position("AAPL", AAPL_ID, "100", true);
    apple["market_value"] = json!("20000");
    let mut energy = position("XLE", XLE_ID, "10", true);
    energy["market_value"] = json!("900");
    let api = clearstreet("80000").with_positions(vec![apple, energy]);
    let w = World::new(api, Money::Real);
    // Companies at 20.9 % and the plan wants 15 %: buying more of one leads away.
    let id = w.propose(&[("XLE", Side::Buy, "1")]);
    assert_eq!(not_added(&w.drafts(&id).await), [("XLE", MSG_WRONG_WAY)]);
    // With 6,000 of AAPL being sold, companies are at 14.9 %: a little XLE leads closer.
    w.api
        .set_open_orders(vec![open_order("AAPL", AAPL_ID, "SELL", "30", "200")]);
    let d = w.drafts(&id).await;
    assert_eq!(symbols(&d.drafts), ["XLE"], "{:?}", d.not_added);
}

/// M1: an open-order read that fails is an error, never "none".
#[tokio::test]
async fn m1_an_unreadable_open_order_list_is_an_error() {
    let api = clearstreet("80000").with_open_orders(vec![json!("not an order")]);
    let w = World::new(api, Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50"), ("VTI", Side::Buy, "50")]);
    proposal_to_drafts(&w.deps(), &w.chats, &id)
        .await
        .expect_err("no drafts without the open orders");
}

/// M1: an order placed after the drafts were made blocks their preview.
#[tokio::test]
async fn m1_an_open_order_placed_since_the_drafts_blocks_the_preview() {
    let w = World::new(clearstreet("80000"), Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50"), ("VTI", Side::Buy, "50")]);
    let d = w.drafts(&id).await;
    assert_eq!(d.drafts.len(), 2);
    w.api
        .set_open_orders(vec![open_order("VTI", VTI_ID, "BUY", "50", "301.5")]);
    let store = w.store();
    let err = w
        .preview(&store, &id, &d.drafts)
        .await
        .expect_err("blocked");
    assert_eq!(
        (err.kind, err.message.as_str()),
        (ErrorKind::Blocked, msg_open_order("VTI").as_str())
    );
    // An unreadable list blocks it too.
    w.api.set_open_orders(vec![json!("not an order")]);
    w.preview(&store, &id, &d.drafts)
        .await
        .expect_err("blocked");
    assert!(w.api.submits().is_empty());
}

/// M1 with practice money: the practice ledger's open orders.
#[tokio::test]
async fn m1_practice_open_orders_count_too() {
    let w = World::new(clearstreet("0"), Money::Practice);
    ledger::create_account(&w.db, dec!(100000), now()).expect("account");
    let id = w.propose(&[("VTI", Side::Buy, "50")]);
    let d = w.drafts(&id).await;
    assert_eq!(symbols(&d.drafts), ["VTI"]);
    practice_order(
        &w.db,
        ("VTI", VTI_ID),
        Side::Buy,
        dec!(50),
        Some(dec!(300)),
        false,
    );
    let err = preview_seeds(&w.deps(), &w.chats, &id, &d.drafts)
        .await
        .expect_err("blocked");
    assert_eq!(err.message, msg_open_order("VTI"));
    let id = w.propose(&[("VTI", Side::Buy, "50")]);
    assert_eq!(
        not_added(&w.drafts(&id).await),
        [("VTI", msg_open_order("VTI").as_str())]
    );
}

/// L1: a rebalance buys more of what is held, or a broad fund; nothing new.
#[tokio::test]
async fn l1_a_buy_of_something_not_held_and_not_a_broad_fund_is_not_added() {
    let w = World::new(clearstreet("80000"), Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50"), ("XLE", Side::Buy, "10")]);
    let d = w.drafts(&id).await;
    assert_eq!(symbols(&d.drafts), ["AAPL"]);
    assert_eq!(
        not_added(&d),
        [(
            "XLE",
            "You don't own XLE, and it isn't on the broad-fund list. A rebalance only buys those."
        )]
    );
}

/// M2: the facts the journal records come back for each draft, with the earnings date and
/// ClearStreet's name, and a later buy's facts see the earlier buys.
#[tokio::test]
async fn m2_each_draft_comes_with_its_facts_and_name() {
    let api = clearstreet("80000").with_earnings(&["2026-12-10".to_string()]);
    let w = World::new(api, Money::Real);
    let id = w.propose(&[
        ("AAPL", Side::Sell, "10"),
        ("VTI", Side::Buy, "50"),
        ("VTI", Side::Buy, "60"),
    ]);
    let d = w.drafts(&id).await;
    assert_eq!(d.drafts.len(), 3, "{:?}", d.not_added);
    assert_eq!((d.facts.len(), d.names.len()), (3, 3));
    // What the review shows is what the journal records.
    let seeds = w.seeds(&id, &d.drafts).expect("seeds");
    for seed in &seeds {
        assert_eq!(d.facts[&seed.draft.draft_id], seed.facts);
        assert_eq!(d.names[&seed.draft.draft_id], "Apple Inc.");
    }
    let ids: Vec<&str> = d.drafts.iter().map(|x| x.draft_id.as_str()).collect();
    let wire = serde_json::to_value(&d).expect("json");
    assert!(wire["facts"][ids[1]].is_array(), "{wire}");
    assert!(wire["names"][ids[1]].is_string(), "{wire}");
    let text = serde_json::to_string(&d.facts[ids[1]]).expect("json");
    assert!(text.contains("earnings_soon"), "{text}");
    // The second VTI buy's facts count the first one's cash and fund buy.
    assert_ne!(d.facts[ids[1]], d.facts[ids[2]]);
}

/// L3: once a submit may have sent the orders, the proposal makes no more drafts and no
/// preview. A declined dialog doesn't count.
#[tokio::test]
async fn l3_a_sent_rebalance_cant_be_drafted_or_previewed_again() {
    use crate::guided::journal::MSG_ALREADY_SENT;
    for behaviour in [
        SubmitBehaviour::Ok,
        SubmitBehaviour::Statuses(vec!["REJECTED", "REJECTED"]),
        SubmitBehaviour::Timeout { stored: false },
    ] {
        let w = World::new(
            clearstreet("80000").on_submit(behaviour.clone()),
            Money::Real,
        );
        let id = w.propose(&[("AAPL", Side::Sell, "50"), ("VTI", Side::Buy, "50")]);
        let d = w.drafts(&id).await;
        let store = w.store();
        let res = w.preview(&store, &id, &d.drafts).await.expect("preview");
        let declined = Arc::new(FakeDialog::answers([false]));
        let err = w.submit(&store, &declined, &res.token).await;
        assert_eq!(err.expect_err("declined").kind, ErrorKind::CancelledByUser);
        // Not marked: the drafts can be previewed again.
        let res = w.preview(&store, &id, &d.drafts).await.expect("again");
        let dialog = Arc::new(FakeDialog::answers([true]));
        let _ = w.submit(&store, &dialog, &res.token).await;
        w.api.set_open_orders(vec![]);
        let err = w.preview(&store, &id, &d.drafts).await.expect_err("sent");
        assert_eq!(err.message, MSG_ALREADY_SENT, "{behaviour:?}");
        let err = proposal_to_drafts(&w.deps(), &w.chats, &id).await;
        assert_eq!(err.expect_err("sent").message, MSG_ALREADY_SENT);
    }
}

/// L3: a send refused before anything left the app doesn't mark the proposal.
#[tokio::test]
async fn l3_a_refusal_before_sending_does_not_mark() {
    let api = clearstreet("80000").on_submit(SubmitBehaviour::Err(AppError::blocked("No.")));
    let w = World::new(api, Money::Real);
    let id = w.propose(&[("AAPL", Side::Sell, "50"), ("VTI", Side::Buy, "50")]);
    let d = w.drafts(&id).await;
    let store = w.store();
    let res = w.preview(&store, &id, &d.drafts).await.expect("preview");
    let dialog = Arc::new(FakeDialog::answers([true]));
    let out = w.submit(&store, &dialog, &res.token).await.expect("result");
    assert!(out.accepted.is_empty() && out.unknown.is_empty());
    assert!(out.rejected.iter().all(|r| r.error_type == "NOT_SENT"));
    w.preview(&store, &id, &d.drafts).await.expect("not marked");
    w.drafts(&id).await;
}

/// L3 with practice money: a placed batch marks the proposal; a declined one doesn't.
#[tokio::test]
async fn l3_a_placed_practice_rebalance_cant_be_previewed_again() {
    let w = World::new(clearstreet("0"), Money::Practice);
    ledger::create_account(&w.db, dec!(100000), now()).expect("account");
    let engine = PaperEngine::new(
        w.db.clone(),
        Arc::new(ReadOnlyClient::new(w.api.clone())),
        Arc::new(now),
        guided_rules(),
    );
    let (funds, api) = (w.funds.clone(), w.api.clone());
    engine.set_core_funds(Arc::new(move || {
        let (funds, api) = (funds.clone(), api.clone());
        Box::pin(async move { funds.list(api.as_ref()).await.expect("funds") })
    }));
    let id = w.propose(&[("VTI", Side::Buy, "50")]);
    let d = w.drafts(&id).await;
    let mode = || (Money::Practice, 1u64);
    for (answer, placed) in [(false, false), (true, true)] {
        let seeds = w.seeds(&id, &d.drafts).expect("seeds");
        let res = paper_cmd::preview(&engine, &mode, &d.drafts, seeds)
            .await
            .expect("preview");
        let deps = PaperDeps {
            engine: &engine,
            money: &|| Money::Practice,
            dialog: Arc::new(FakeDialog::answers([answer])),
            db: w.db.clone(),
        };
        assert_eq!(paper_cmd::submit(&deps, &res.token).await.is_ok(), placed);
    }
    let err = w.seeds(&id, &d.drafts).expect_err("sent");
    assert_eq!(err.message, crate::guided::journal::MSG_ALREADY_SENT);
}
