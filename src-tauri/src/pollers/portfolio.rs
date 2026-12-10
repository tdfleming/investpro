//! Portfolio poller (docs/PLAN.md §11, docs/TASKS.md P1-03).
//!
//! Polls balances and positions for the selected account every 10 s while the market is
//! open and every 5 min while it is closed (the hub's `set_market_open` switches pace),
//! and emits `position-update`. Switching accounts calls `PollerHub::trigger_all()` so the
//! next poll runs at once for the new account.
//!
//! N1-04: after each poll, [`plan_health_after_poll`] recomputes plan health (real money
//! only) and emits `plan-health` only when it changed (IPC.md § Events).

use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use serde::Serialize;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{AccountBalances, Position};
use crate::commands::accounts::{fetch_balances, fetch_positions};
use crate::error::AppError;
use crate::guided::health::{HealthService, PlanHealth};
use crate::pollers::{Intervals, PollFn, PollerHub, PollerKind};

/// 10 s open / 5 min closed (PLAN.md §11 allows 5–10 s; the user chose 10 s to halve
/// API calls).
pub const PORTFOLIO_INTERVALS: Intervals =
    Intervals::new(Duration::from_secs(10), Duration::from_secs(300));

/// Payload of the `position-update` Tauri event (docs/IPC.md § Events). The API objects
/// keep their snake_case field names and decimal strings.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PositionUpdateEvent {
    /// The account these positions belong to. Rust-only (not in the event payload): the
    /// alerts engine checks it against the selected account before evaluating P&L rules.
    #[serde(skip)]
    pub account_id: i64,
    pub at: String,
    pub balances: AccountBalances,
    pub positions: Vec<Position>,
}

pub type PositionUpdateEmitter = Arc<dyn Fn(&PositionUpdateEvent) + Send + Sync>;

/// Returns the currently selected account, or `None` when not connected.
pub type SelectedAccount = Arc<dyn Fn() -> Option<i64> + Send + Sync>;

/// One poll: fetches balances and positions together for the selected account and emits
/// `position-update`. Skips the emit when nothing is selected, or when the account changed
/// while the requests were in flight (the triggered poll for the new account follows).
pub async fn poll_once(
    api: &dyn ClearStreetApi,
    selected: &SelectedAccount,
    emit: &PositionUpdateEmitter,
) -> Result<(), AppError> {
    let Some(account_id) = selected() else {
        return Ok(());
    };
    let (balances, positions) = tokio::try_join!(
        fetch_balances(api, account_id),
        fetch_positions(api, account_id)
    )?;
    if selected() != Some(account_id) {
        return Ok(());
    }
    emit(&PositionUpdateEvent {
        account_id,
        at: Utc::now().to_rfc3339(),
        balances,
        positions,
    });
    Ok(())
}

pub type PlanHealthEmitter = Arc<dyn Fn(&PlanHealth) + Send + Sync>;

/// Run after each `position-update`: recomputes plan health from the poll's balances and
/// positions and emits `plan-health` only when it changed (and only for real money; the
/// paper engine emits for practice, N2). Errors are logged, never surfaced: the
/// `plan_health` command still answers on demand.
pub async fn plan_health_after_poll(
    service: &HealthService,
    update: &PositionUpdateEvent,
    emit: &PlanHealthEmitter,
) {
    match service
        .after_poll(
            update.account_id,
            update.balances.clone(),
            update.positions.clone(),
            Utc::now(),
        )
        .await
    {
        Ok(Some(health)) => emit(&health),
        Ok(None) => {}
        Err(e) => {
            tracing::warn!(kind = ?e.kind, error = %e.message, "plan health after a portfolio poll failed")
        }
    }
}

/// Registers the portfolio poller on `hub`.
pub fn register_portfolio_poller(
    hub: &PollerHub,
    api: Arc<dyn ClearStreetApi>,
    selected: SelectedAccount,
    emit: PositionUpdateEmitter,
) {
    let run_once: PollFn = Arc::new(move || {
        let api = api.clone();
        let selected = selected.clone();
        let emit = emit.clone();
        Box::pin(async move { poll_once(api.as_ref(), &selected, &emit).await })
    });
    hub.register(PollerKind::Portfolio, PORTFOLIO_INTERVALS, run_once);
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicI64, AtomicUsize, Ordering};

    use async_trait::async_trait;
    use reqwest::Method;
    use serde_json::Value;

    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::commands::accounts::tests::fixture;
    use crate::pollers::{HealthEmitter, HealthState, PollerHealth};
    use crate::safety::TradingGuard;

    /// Serves balances/positions for any account id (rewriting `account_id`), counting
    /// calls per path. `fail` makes every call a network error.
    struct FakePortfolioApi {
        calls: Mutex<Vec<String>>,
        fail: AtomicBool,
    }

    impl FakePortfolioApi {
        fn new() -> Self {
            Self {
                calls: Mutex::new(vec![]),
                fail: AtomicBool::new(false),
            }
        }

        fn calls_for(&self, path: &str) -> usize {
            self.calls
                .lock()
                .expect("lock")
                .iter()
                .filter(|p| p.as_str() == path)
                .count()
        }
    }

    #[async_trait]
    impl ClearStreetApi for FakePortfolioApi {
        async fn get_json(
            &self,
            path: &str,
            _: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            self.calls.lock().expect("lock").push(path.to_string());
            if self.fail.load(Ordering::SeqCst) {
                return Err(AppError::network("offline"));
            }
            let segs: Vec<&str> = path.trim_matches('/').split('/').collect();
            let id: i64 = segs[2].parse().expect("account id");
            let data = match segs[3] {
                "balances" => {
                    let mut b = fixture("balances", "MarginAccountBalances");
                    b["account_id"] = Value::from(id);
                    b
                }
                "positions" => {
                    let mut list = fixture("positions", "LongAndShortPositions");
                    for p in list.as_array_mut().expect("array") {
                        p["account_id"] = Value::from(id);
                    }
                    list
                }
                other => panic!("unexpected path segment {other}"),
            };
            Ok(Envelope {
                data: Some(data),
                error: None,
                metadata: ResponseMetadata::default(),
                http_status: 200,
            })
        }

        async fn send_json(
            &self,
            _: Method,
            _: &str,
            _: Option<Value>,
            _: Option<&TradingGuard<'_>>,
            _: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!("the portfolio poller never sends")
        }
    }

    struct Harness {
        hub: Arc<PollerHub>,
        api: Arc<FakePortfolioApi>,
        account: Arc<AtomicI64>,
        events: Arc<Mutex<Vec<PositionUpdateEvent>>>,
        health: Arc<Mutex<Vec<PollerHealth>>>,
    }

    fn harness(market_open: bool) -> Harness {
        let health = Arc::new(Mutex::new(Vec::new()));
        let seen_health = health.clone();
        let health_emit: HealthEmitter =
            Arc::new(move |h| seen_health.lock().expect("lock").push(h.clone()));
        let hub = Arc::new(PollerHub::new(health_emit));
        hub.set_market_open(market_open);

        let api = Arc::new(FakePortfolioApi::new());
        let account = Arc::new(AtomicI64::new(19816));
        let sel = account.clone();
        let selected: SelectedAccount = Arc::new(move || {
            let id = sel.load(Ordering::SeqCst);
            (id != 0).then_some(id)
        });
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        register_portfolio_poller(
            &hub,
            api.clone(),
            selected,
            Arc::new(move |ev| seen.lock().expect("lock").push(ev.clone())),
        );
        Harness {
            hub,
            api,
            account,
            events,
            health,
        }
    }

    async fn advance(dur: Duration) {
        tokio::time::advance(dur).await;
        // Let the poll's two concurrent fetches and the emit finish.
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }

    fn event_count(h: &Harness) -> usize {
        h.events.lock().expect("lock").len()
    }

    #[tokio::test(start_paused = true)]
    async fn emits_position_update_every_10s_while_open() {
        let h = harness(true);
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1, "first poll runs immediately");

        advance(Duration::from_secs(9)).await;
        assert_eq!(event_count(&h), 1);
        advance(Duration::from_secs(1)).await;
        assert_eq!(event_count(&h), 2);
        advance(Duration::from_secs(10)).await;
        assert_eq!(event_count(&h), 3);

        assert_eq!(h.api.calls_for("/v1/accounts/19816/balances"), 3);
        assert_eq!(h.api.calls_for("/v1/accounts/19816/positions"), 3);

        let events = h.events.lock().expect("lock");
        let last = events.last().expect("event");
        assert_eq!(last.balances.account_id, 19816);
        assert!(!last.positions.is_empty());
        assert!(last.positions.iter().all(|p| p.account_id == 19816));
        drop(events);

        let health = h.health.lock().expect("lock");
        assert!(
            health
                .iter()
                .all(|e| e.poller == PollerKind::Portfolio && e.state == HealthState::Ok)
        );
    }

    #[tokio::test(start_paused = true)]
    async fn polls_every_5_minutes_while_closed_and_speeds_up_on_open() {
        let h = harness(false);
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1);

        advance(Duration::from_secs(299)).await;
        assert_eq!(event_count(&h), 1);
        advance(Duration::from_secs(1)).await;
        assert_eq!(event_count(&h), 2);

        // Clock poller reports the market opened: cadence drops to 10 s.
        h.hub.set_market_open(true);
        advance(Duration::ZERO).await;
        advance(Duration::from_secs(10)).await;
        assert_eq!(event_count(&h), 3);
    }

    #[tokio::test(start_paused = true)]
    async fn switching_account_and_triggering_polls_new_account_at_once() {
        let h = harness(false);
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1);

        // What select_account does: change the selection, then trigger_all().
        h.account.store(22070, Ordering::SeqCst);
        h.hub.trigger_all();
        advance(Duration::ZERO).await;

        assert_eq!(event_count(&h), 2, "polled without waiting 5 min");
        assert_eq!(h.api.calls_for("/v1/accounts/22070/balances"), 1);
        assert_eq!(h.api.calls_for("/v1/accounts/22070/positions"), 1);
        assert_eq!(h.events.lock().expect("lock")[1].balances.account_id, 22070);
    }

    #[tokio::test(start_paused = true)]
    async fn pause_stops_polling_and_errors_back_off() {
        let h = harness(true);
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1);

        h.hub.pause_all();
        advance(Duration::from_secs(600)).await;
        assert_eq!(event_count(&h), 1, "no polls while paused");

        h.api.fail.store(true, Ordering::SeqCst);
        h.hub.resume_all();
        advance(Duration::ZERO).await;
        assert_eq!(event_count(&h), 1, "failed poll emits nothing");
        let last = h.health.lock().expect("lock").last().cloned().expect("h");
        assert_eq!(last.state, HealthState::BackingOff);
        assert_eq!(last.message.as_deref(), Some("offline"));

        // Backoff doubles the 10 s interval to 20 s; recovery emits again.
        h.api.fail.store(false, Ordering::SeqCst);
        advance(Duration::from_secs(10)).await;
        assert_eq!(event_count(&h), 1);
        advance(Duration::from_secs(10)).await;
        assert_eq!(event_count(&h), 2);
    }

    #[tokio::test]
    async fn poll_once_skips_without_selected_account_or_after_a_switch() {
        let api = FakePortfolioApi::new();
        let emitted = Arc::new(AtomicUsize::new(0));
        let n = emitted.clone();
        let emit: PositionUpdateEmitter = Arc::new(move |_| {
            n.fetch_add(1, Ordering::SeqCst);
        });

        let none: SelectedAccount = Arc::new(|| None);
        poll_once(&api, &none, &emit).await.expect("ok");
        assert_eq!(api.calls.lock().expect("lock").len(), 0);

        // The selection changes between the first and second read.
        let reads = Arc::new(AtomicUsize::new(0));
        let r = reads.clone();
        let switching: SelectedAccount = Arc::new(move || {
            Some(if r.fetch_add(1, Ordering::SeqCst) == 0 {
                19816
            } else {
                22070
            })
        });
        poll_once(&api, &switching, &emit).await.expect("ok");
        assert_eq!(emitted.load(Ordering::SeqCst), 0, "stale result dropped");
    }

    mod plan_health {
        use super::*;
        use crate::db::Db;
        use crate::guided::health::{HealthStatus, Money};
        use crate::guided::plan::{
            self, GuidedLimits, PlanInput, PlanInputSource, ReviewEvery, TargetMix,
        };
        use crate::learn::BroadFunds;
        use crate::testing::fake_api::FakeApi;

        /// `money` stands in for the mode service (`ModeService::current`).
        fn service(store: Arc<Db>, selected: i64, money: Arc<Mutex<Money>>) -> HealthService {
            HealthService::new(
                store,
                Arc::new(FakeApi::new()),
                Arc::new(BroadFunds::new()),
                Arc::new(move || *money.lock().expect("lock")),
                Arc::new(|| None),
                Arc::new(move || Some(selected)),
            )
        }

        fn accept_all_cash_plan(store: &Db) {
            let p = PlanInput {
                title: "My plan".into(),
                summary: String::new(),
                target_mix: TargetMix {
                    core_pct: "0".into(),
                    companies_pct: "0".into(),
                    cash_pct: "100".into(),
                },
                limits: GuidedLimits::default(),
                review_every: ReviewEvery::Quarter,
                wont_do: vec![],
                source: PlanInputSource::User,
            };
            let v = plan::save_draft(store, &p, Utc::now()).expect("draft");
            plan::accept(store, v.version, &v.created_at, Utc::now()).expect("accept");
        }

        fn update(account_id: i64) -> PositionUpdateEvent {
            PositionUpdateEvent {
                account_id,
                at: Utc::now().to_rfc3339(),
                balances: serde_json::from_value(fixture("balances", "CashAccountBalances"))
                    .expect("b"),
                positions: vec![],
            }
        }

        type Seen = Arc<Mutex<Vec<PlanHealth>>>;

        fn recorder() -> (PlanHealthEmitter, Seen) {
            let seen: Seen = Arc::new(Mutex::new(Vec::new()));
            let s = seen.clone();
            (
                Arc::new(move |h: &PlanHealth| s.lock().expect("lock").push(h.clone())),
                seen,
            )
        }

        #[tokio::test]
        async fn emits_plan_health_only_when_it_changes() {
            let store = Arc::new(Db::open_in_memory().expect("db"));
            let svc = service(store.clone(), 19816, Arc::new(Mutex::new(Money::Real)));
            let (emit, seen) = recorder();

            plan_health_after_poll(&svc, &update(19816), &emit).await;
            plan_health_after_poll(&svc, &update(19816), &emit).await;
            {
                let seen = seen.lock().expect("lock");
                assert_eq!(seen.len(), 1, "same value twice emits once");
                assert_eq!(seen[0].status, HealthStatus::NoPlan);
                assert_eq!(seen[0].money, Money::Real);
            }

            accept_all_cash_plan(&store);
            plan_health_after_poll(&svc, &update(19816), &emit).await;
            let seen = seen.lock().expect("lock");
            assert_eq!(seen.len(), 2, "status changed");
            assert_eq!(
                seen[1].status,
                HealthStatus::OnTrack,
                "all cash, plan says 100 % cash"
            );
        }

        #[tokio::test]
        async fn no_emit_for_practice_money_or_a_stale_account() {
            let store = Arc::new(Db::open_in_memory().expect("db"));
            let money = Arc::new(Mutex::new(Money::Practice));
            let svc = service(store.clone(), 19816, money.clone());
            let (emit, seen) = recorder();
            // Practice (the first-run default): the paper engine emits, not the poller.
            plan_health_after_poll(&svc, &update(19816), &emit).await;
            assert!(seen.lock().expect("lock").is_empty());

            *money.lock().expect("lock") = Money::Real;
            plan_health_after_poll(&svc, &update(22070), &emit).await;
            assert!(
                seen.lock().expect("lock").is_empty(),
                "poll for another account"
            );
        }
    }

    #[test]
    fn event_serialises_with_camel_case_wrapper_and_snake_case_api_objects() {
        let balances: AccountBalances =
            serde_json::from_value(fixture("balances", "MarginAccountBalances")).expect("b");
        let positions: Vec<Position> =
            serde_json::from_value(fixture("positions", "LongAndShortPositions")).expect("p");
        let v = serde_json::to_value(PositionUpdateEvent {
            account_id: 19816,
            at: "2026-12-05T15:00:00+00:00".into(),
            balances,
            positions,
        })
        .expect("ser");
        assert_eq!(v["at"], "2026-12-05T15:00:00+00:00");
        assert!(v.get("accountId").is_none(), "account id stays in Rust");
        assert_eq!(v["balances"]["account_id"], 19816);
        assert!(v["balances"]["buying_power"].is_string(), "money as string");
        assert!(v["positions"][0]["quantity"].is_string(), "qty as string");
        assert!(v["positions"][0]["instrument_id"].is_string());
    }
}
