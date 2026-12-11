//! TASKS.md N5 mock smoke, headless (TESTING.md §7): the coach's proposals end to end
//! against the local mock (`pnpm mock`), its fake coach included, through the **real** gate
//! and the real HTTP clients, with a fake native dialog.
//!
//! - `coach_rebalance` → `coach_proposal_to_drafts` → one batch preview → one native dialog,
//!   with practice money (the mock sees only GETs) and with real money (exactly one
//!   `POST …/orders` to the **mock**, whose body is the previewed JSON).
//! - The search, the alert and the plan draft: proposed, and nothing saved or run.
//!
//! Ignored by default; the mock must be on its usual port (the coach's address is fixed), and
//! the tests share its state:
//! `pnpm mock` then `cargo test rebalance_mock_smoke -- --ignored --test-threads=1`.

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use reqwest::Method;
use rust_decimal::Decimal;
use serde_json::Value;

use super::coach_app::CoachApp;
use super::fake_reads;
use super::guided_mock_smoke::{ACCOUNT, Recording, local_base, mock_orders, mock_reset};
use crate::clearstreet::read_only::ReadOnlyClient;
use crate::coach::proposals::CoachProposal;
use crate::coach::{AnthropicClient, CoachService};
use crate::commands::guided::{GuidedPlanner, PlanDeps};
use crate::commands::paper::{self as paper_cmd, PaperDeps};
use crate::commands::rebalance::{ProposalDrafts, preview_seeds, proposal_to_drafts};
use crate::db::{self, JournalMoney, JournalOutcome, JournalRow};
use crate::guided::plan::PlanInputSource;
use crate::history::TradingCalendar;
use crate::learn::BroadFunds;
use crate::mode::{Mode, Money};
use crate::paper::engine::{PaperEngine, guided_rules};
use crate::paper::ledger;
use crate::safety::dialog::fake::FakeDialog;
use crate::safety::guided::GuidedInputs;
use crate::safety::guided::test_support::guided_store;
use crate::safety::live::test_support::{MARGIN, live, turn_on};
use crate::safety::preview::{PreviewDeps, preview_batch_guided};
use crate::safety::submit::{SubmitDeps, submit_batch};

struct Smoke {
    http: reqwest::Client,
    base: String,
    api: Arc<Recording>,
    app: CoachApp,
    coach: CoachService,
    funds: Arc<BroadFunds>,
    planner: GuidedPlanner,
    money: Money,
}

impl Smoke {
    /// The coach and the orders both read the mock; the session, plan and profile are the
    /// test app's.
    async fn new(money: Money) -> Self {
        let base = local_base();
        let http = reqwest::Client::new();
        mock_reset(&http, &base).await;
        let api = Recording::new(&base);
        let key = Arc::new(|| Some("test".to_owned().into()));
        let anthropic = Arc::new(AnthropicClient::new(key).expect("client"));
        let app = CoachApp::new(anthropic, money).await;
        // The test app's practice account holds a fund the mock has under another id.
        ledger::reset_account(&app.db, Decimal::from(50_000), fake_reads::now()).expect("reset");
        let funds = Arc::new(BroadFunds::new());
        let (list, list_api) = (funds.clone(), api.clone());
        let coach = CoachService {
            gate: app.service.gate.clone(),
            chats: app.service.chats.clone(),
            api: Arc::new(ReadOnlyClient::new(api.clone())),
            db: app.db.clone(),
            accounts: app.service.accounts.clone(),
            core_funds: Arc::new(move || {
                let (funds, api) = (list.clone(), list_api.clone());
                Box::pin(async move { funds.list_with_status(api.as_ref()).await })
            }),
            clock: app.service.clock.clone(),
            start_delay: Duration::ZERO,
        };
        Self {
            http,
            base,
            api,
            app,
            coach,
            funds,
            planner: GuidedPlanner::new(),
            money,
        }
    }

    async fn rebalance(&self) -> (String, ProposalDrafts) {
        let proposal = self.coach.rebalance().await.expect("proposal");
        let CoachProposal::Rebalance {
            lines, explanation, ..
        } = &proposal
        else {
            panic!("{proposal:?}");
        };
        assert_eq!(
            lines,
            &[
                "SELL 5 AAPL · Apple Inc.",
                "BUY 5 SPY · SPDR S&P 500 ETF Trust"
            ]
        );
        assert!(!explanation.is_empty());
        let drafts = proposal_to_drafts(&self.deps(), &self.coach.chats, proposal.id())
            .await
            .expect("drafts");
        (proposal.id().to_owned(), drafts)
    }

    fn deps(&self) -> PlanDeps<'_> {
        PlanDeps {
            api: self.api.clone(),
            db: &self.app.db,
            broad_funds: &self.funds,
            planner: &self.planner,
            mode: (Mode::Guided, self.money),
            account: Some(MARGIN),
            now: fake_reads::now(),
        }
    }

    /// The rebalancing entries, oldest first.
    fn journal(&self) -> Vec<JournalRow> {
        let query = db::JournalQuery {
            limit: 100,
            ..Default::default()
        };
        let mut rows = db::list_journal_entries(&self.app.db, &query).expect("journal");
        rows.retain(|r| r.reason.as_deref() == Some("rebalancing"));
        rows.reverse();
        rows
    }
}

#[tokio::test]
#[ignore = "needs the local mock (`pnpm mock`)"]
async fn rebalance_mock_smoke_real() {
    let s = Smoke::new(Money::Real).await;
    let orders_before = mock_orders(&s.http, &s.base).await.len();
    let (id, proposed) = s.rebalance().await;
    assert!(proposed.not_added.is_empty(), "{proposed:?}");
    assert_eq!(proposed.drafts.len(), 2);
    assert!(s.api.non_gets().is_empty(), "nothing previewed yet");

    let store = guided_store();
    store.set_guided_inputs(GuidedInputs {
        db: s.app.db.clone(),
        broad_funds: s.funds.clone(),
        calendar: Arc::new(TradingCalendar::default()),
        subtype: Arc::new(|_| None),
    });
    // The plan part is checked again from the mock's holdings and open orders.
    let seeds = preview_seeds(&s.deps(), &s.coach.chats, &id, &proposed.drafts)
        .await
        .expect("seeds");
    let deps = PreviewDeps {
        api: s.api.as_ref(),
        store: &store,
        db: None,
    };
    let res = preview_batch_guided(&deps, ACCOUNT, &proposed.drafts, Utc::now(), seeds)
        .await
        .expect("preview");
    assert_eq!(res.ready_count, 2);
    let stored = store.begin_submit(&res.token, ACCOUNT).expect("stored");
    store.cancel_submit(&res.token);
    let orders = stored.ready_orders();
    let previewed: Vec<Value> = orders.iter().map(|o| o.request_json.clone()).collect();
    let before = s.api.non_gets().len();

    let (live, _) = live();
    turn_on(&live).await;
    let dialog = Arc::new(FakeDialog::answers([true]));
    let out = submit_batch(
        &SubmitDeps {
            api: s.api.as_ref(),
            previews: &store,
            live: &live,
            dialog: dialog.clone(),
            db: s.app.db.clone(),
            account: MARGIN,
            current_account: &|| Some(ACCOUNT),
            track_unknown: &|_, _| {},
        },
        &res.token,
    )
    .await
    .expect("sent to the mock");
    assert_eq!(out.accepted.len(), 2, "{out:?}");
    let shown = dialog.shown.lock().expect("lock").clone();
    assert_eq!(shown.len(), 1, "{shown:?}");
    assert_eq!(shown[0].0, "Send 2 live orders?");
    assert!(shown[0].1.contains("SELL 5 AAPL") && shown[0].1.contains("BUY 5 SPY"));

    let sent = s.api.non_gets()[before..].to_vec();
    assert_eq!(
        sent,
        [(
            Method::POST,
            format!("/v1/accounts/{ACCOUNT}/orders"),
            Some(Value::Array(previewed))
        )]
    );
    let after = mock_orders(&s.http, &s.base).await.len();
    assert_eq!(after, orders_before + 2);
    let rows = s.journal();
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!(row.money, JournalMoney::Real);
        assert_eq!(row.reason.as_deref(), Some("rebalancing"));
        assert_eq!(row.outcome, Some(JournalOutcome::Submitted));
        assert_eq!(row.broker_order_ids.len(), 1);
    }
}

/// The practice portfolio is empty, so the sell isn't added.
#[tokio::test]
#[ignore = "needs the local mock (`pnpm mock`)"]
async fn rebalance_mock_smoke_practice() {
    let s = Smoke::new(Money::Practice).await;
    let orders_before = mock_orders(&s.http, &s.base).await.len();
    let (id, proposed) = s.rebalance().await;
    assert_eq!(proposed.drafts.len(), 1, "{proposed:?}");
    assert_eq!(proposed.drafts[0].symbol, "SPY");
    assert_eq!(proposed.not_added.len(), 1);
    assert_eq!(
        proposed.not_added[0].message,
        "Guided mode can't sell more than you own. You own 0 of AAPL."
    );

    let engine = PaperEngine::new(
        s.app.db.clone(),
        Arc::new(ReadOnlyClient::new(s.api.clone())),
        Arc::new(Utc::now),
        guided_rules(),
    );
    let (funds, funds_api) = (s.funds.clone(), s.api.clone());
    engine.set_core_funds(Arc::new(move || {
        let (funds, api) = (funds.clone(), funds_api.clone());
        Box::pin(async move { funds.list(api.as_ref()).await.unwrap_or_default() })
    }));
    let seeds = preview_seeds(&s.deps(), &s.coach.chats, &id, &proposed.drafts)
        .await
        .expect("seeds");
    let mode = || (Money::Practice, 0u64);
    let res = paper_cmd::preview(&engine, &mode, &proposed.drafts, seeds)
        .await
        .expect("preview");
    let dialog = Arc::new(FakeDialog::answers([true]));
    let deps = PaperDeps {
        engine: &engine,
        money: &|| Money::Practice,
        dialog: dialog.clone(),
        db: s.app.db.clone(),
    };
    let out = paper_cmd::submit(&deps, &res.token).await.expect("placed");
    assert_eq!(out.filled.len() + out.open.len(), 1, "{out:?}");
    assert_eq!(dialog.shown.lock().expect("lock").len(), 1);
    let rows = s.journal();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].money, JournalMoney::Practice);
    assert_eq!(rows[0].reason.as_deref(), Some("rebalancing"));

    assert!(s.api.non_gets().is_empty(), "{:?}", s.api.non_gets());
    assert_eq!(mock_orders(&s.http, &s.base).await.len(), orders_before);
}

#[tokio::test]
#[ignore = "needs the local mock (`pnpm mock`)"]
async fn rebalance_mock_smoke_other_proposals() {
    let s = Smoke::new(Money::Real).await;
    let alert = s.coach.nl_alert("Tell me if Apple goes above $230".into());
    match alert.await.expect("alert") {
        CoachProposal::Alert { rule, .. } => {
            assert_eq!(rule.symbol.as_deref(), Some("AAPL"));
            assert_eq!(rule.value, "230");
        }
        other => panic!("{other:?}"),
    }
    let search = s.coach.nl_screener("big safe companies".into());
    match search.await.expect("search") {
        CoachProposal::Screener {
            request,
            plain_filters,
            dropped,
            ..
        } => {
            assert_eq!((plain_filters.len(), dropped.len()), (1, 1));
            assert_eq!(
                serde_json::json!(request)["filters"][0]["left"]["name"],
                "market_cap"
            );
        }
        other => panic!("{other:?}"),
    }
    match s.coach.plan_draft().await.expect("plan") {
        CoachProposal::PlanChange { plan, .. } => {
            assert_eq!(plan.source, PlanInputSource::Coach);
        }
        other => panic!("{other:?}"),
    }
    assert!(s.api.non_gets().is_empty(), "{:?}", s.api.non_gets());
    assert!(db::list_alerts(&s.app.db).expect("alerts").is_empty());
}
