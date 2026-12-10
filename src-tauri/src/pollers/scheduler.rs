//! Single-kind background poller loop (docs/PLAN.md §11, docs/TASKS.md P1-01).
//!
//! Each [`Poller`] owns a `tokio` task that calls `run_once()` on an open/closed cadence,
//! backs off exponentially on errors (×2 up to 5 min), emits `poller-health` after each
//! run and pause transition, and aborts cleanly when dropped.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use chrono::Utc;
use serde::Serialize;
use tauri::async_runtime::JoinHandle;
use tokio::sync::watch;

use crate::error::{AppError, ErrorKind};

/// Cap on exponential error backoff (5 minutes, docs/TASKS.md P1-01).
pub const MAX_BACKOFF: Duration = Duration::from_secs(300);

/// Which poller emitted a health update (matches `IPC.md` `poller-health`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PollerKind {
    Quotes,
    Portfolio,
    Orders,
    Omni,
    Clock,
}

/// Live state of a poller (matches `IPC.md` `poller-health`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HealthState {
    Ok,
    BackingOff,
    Paused,
    Error,
}

/// Payload of the `poller-health` Tauri event (docs/IPC.md § Events).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PollerHealth {
    pub poller: PollerKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_ok_at: Option<String>,
    pub state: HealthState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// `AppError.kind` of the failed run (P8-07: the 403 and offline banners). Only with a
    /// failure.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_kind: Option<ErrorKind>,
}

/// Callback invoked whenever a poller emits a [`PollerHealth`] update.
pub type HealthEmitter = Arc<dyn Fn(&PollerHealth) + Send + Sync>;

/// Open-market and closed-market polling intervals.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Intervals {
    pub open: Duration,
    pub closed: Duration,
}

impl Intervals {
    pub const fn new(open: Duration, closed: Duration) -> Self {
        Self { open, closed }
    }

    pub const fn fixed(every: Duration) -> Self {
        Self {
            open: every,
            closed: every,
        }
    }

    pub const fn for_market(self, market_open: bool) -> Duration {
        if market_open { self.open } else { self.closed }
    }
}

/// Async poll closure executed by a [`Poller`].
pub type PollFuture = Pin<Box<dyn Future<Output = Result<(), AppError>> + Send>>;
pub type PollFn = Arc<dyn Fn() -> PollFuture + Send + Sync>;

/// Optional per-poller cadence override, read before every sleep. `Some(d)` replaces the
/// open/closed [`Intervals`] with `d` (backoff still applies); `None` keeps them. The
/// orders poller uses it to run every 2 s while open orders exist (PLAN.md §11).
pub type CadenceFn = Arc<dyn Fn() -> Option<Duration> + Send + Sync>;

fn effective_intervals(intervals: Intervals, cadence: Option<&CadenceFn>) -> Intervals {
    cadence
        .and_then(|c| c())
        .map(Intervals::fixed)
        .unwrap_or(intervals)
}

/// Computes the sleep duration after a run: `base × 2^consecutive_errors`, capped at
/// `MAX_BACKOFF` (or `base` if `base` itself exceeds `MAX_BACKOFF`).
pub fn compute_delay(intervals: Intervals, market_open: bool, consecutive_errors: u32) -> Duration {
    let base = intervals.for_market(market_open);
    if consecutive_errors == 0 {
        return base;
    }
    let factor = 2u32.saturating_pow(consecutive_errors);
    let cap = MAX_BACKOFF.max(base);
    base.saturating_mul(factor).min(cap)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Control {
    paused: bool,
    market_open: bool,
    /// Incremented by `trigger_now()` to interrupt an active sleep and run immediately.
    generation: u64,
}

/// Handle to one background poller task. Dropping it aborts the task.
pub struct Poller {
    kind: PollerKind,
    control_tx: watch::Sender<Control>,
    task: JoinHandle<()>,
}

impl Poller {
    pub fn spawn(
        kind: PollerKind,
        intervals: Intervals,
        paused: bool,
        market_open: bool,
        run_once: PollFn,
        emit: HealthEmitter,
    ) -> Self {
        Self::spawn_with_cadence(kind, intervals, None, paused, market_open, run_once, emit)
    }

    /// Like [`Poller::spawn`], with an optional [`CadenceFn`] that can override the
    /// interval after each run.
    pub fn spawn_with_cadence(
        kind: PollerKind,
        intervals: Intervals,
        cadence: Option<CadenceFn>,
        paused: bool,
        market_open: bool,
        run_once: PollFn,
        emit: HealthEmitter,
    ) -> Self {
        let (control_tx, control_rx) = watch::channel(Control {
            paused,
            market_open,
            generation: 0,
        });
        let fut = run_loop(kind, intervals, cadence, control_rx, run_once, emit);
        // Prefer the current Tokio runtime when entered (e.g. async commands and paused-time
        // tests); fall back to Tauri's runtime when called from synchronous `setup()`.
        let task = match tokio::runtime::Handle::try_current() {
            Ok(h) => JoinHandle::Tokio(h.spawn(fut)),
            Err(_) => tauri::async_runtime::spawn(fut),
        };
        Self {
            kind,
            control_tx,
            task,
        }
    }

    pub fn kind(&self) -> PollerKind {
        self.kind
    }

    pub fn is_paused(&self) -> bool {
        self.control_tx.borrow().paused
    }

    pub fn set_paused(&self, paused: bool) {
        self.control_tx.send_if_modified(|c| {
            if c.paused == paused {
                false
            } else {
                c.paused = paused;
                true
            }
        });
    }

    pub fn set_market_open(&self, market_open: bool) {
        self.control_tx.send_if_modified(|c| {
            if c.market_open == market_open {
                false
            } else {
                c.market_open = market_open;
                true
            }
        });
    }

    /// Wakes an unpaused poller immediately (e.g. after switching accounts).
    pub fn trigger_now(&self) {
        self.control_tx.send_modify(|c| {
            c.generation = c.generation.wrapping_add(1);
        });
    }
}

impl Drop for Poller {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn run_loop(
    kind: PollerKind,
    intervals: Intervals,
    cadence: Option<CadenceFn>,
    mut control_rx: watch::Receiver<Control>,
    run_once: PollFn,
    emit: HealthEmitter,
) {
    let mut last_ok_at: Option<String> = None;
    let mut consecutive_errors: u32 = 0;
    let mut emitted_paused = false;

    loop {
        let ctrl = *control_rx.borrow_and_update();

        if ctrl.paused {
            if !emitted_paused {
                emit(&PollerHealth {
                    poller: kind,
                    last_ok_at: last_ok_at.clone(),
                    state: HealthState::Paused,
                    message: None,
                    error_kind: None,
                });
                emitted_paused = true;
            }
            if control_rx.changed().await.is_err() {
                break;
            }
            continue;
        }

        if emitted_paused {
            // Resumed from a pause: start fresh without stale backoff.
            consecutive_errors = 0;
            emitted_paused = false;
        }

        let result = (run_once)().await;
        match result {
            Ok(()) => {
                consecutive_errors = 0;
                last_ok_at = Some(Utc::now().to_rfc3339());
                emit(&PollerHealth {
                    poller: kind,
                    last_ok_at: last_ok_at.clone(),
                    state: HealthState::Ok,
                    message: None,
                    error_kind: None,
                });
            }
            Err(err) => {
                consecutive_errors = consecutive_errors.saturating_add(1);
                let state = if err.kind == ErrorKind::Unauthorized {
                    HealthState::Error
                } else {
                    HealthState::BackingOff
                };
                tracing::debug!(
                    poller = ?kind,
                    consecutive_errors,
                    kind = ?err.kind,
                    "poller run failed"
                );
                emit(&PollerHealth {
                    poller: kind,
                    last_ok_at: last_ok_at.clone(),
                    state,
                    message: Some(err.message),
                    error_kind: Some(err.kind),
                });
            }
        }

        // Wait until either the next scheduled tick or a control change (pause / trigger /
        // market-open change). Re-read control first in case `run_once` triggered a pause
        // (e.g. a 401 hook calling `PollerHub::pause_all()`).
        let mut after = *control_rx.borrow_and_update();
        if after.paused {
            continue;
        }

        let current = effective_intervals(intervals, cadence.as_ref());
        let delay = compute_delay(current, after.market_open, consecutive_errors);
        let sleep = tokio::time::sleep(delay);
        tokio::pin!(sleep);

        loop {
            tokio::select! {
                biased;
                changed = control_rx.changed() => {
                    if changed.is_err() {
                        return;
                    }
                    let next = *control_rx.borrow_and_update();
                    if next.paused || next.generation != after.generation {
                        break;
                    }
                    if next.market_open != after.market_open {
                        // Market open/closed changed mid-sleep: reset timer to the new cadence.
                        after = next;
                        let new_delay = compute_delay(current, next.market_open, consecutive_errors);
                        sleep.as_mut().reset(tokio::time::Instant::now() + new_delay);
                    }
                }
                () = &mut sleep => {
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;

    fn ok_fn(counter: Arc<AtomicUsize>) -> PollFn {
        Arc::new(move || {
            let c = counter.clone();
            Box::pin(async move {
                c.fetch_add(1, Ordering::SeqCst);
                Ok(())
            })
        })
    }

    fn toggle_fn(counter: Arc<AtomicUsize>, should_fail: Arc<AtomicBool>) -> PollFn {
        Arc::new(move || {
            let c = counter.clone();
            let f = should_fail.clone();
            Box::pin(async move {
                c.fetch_add(1, Ordering::SeqCst);
                if f.load(Ordering::SeqCst) {
                    Err(AppError::network("offline"))
                } else {
                    Ok(())
                }
            })
        })
    }

    fn collect_health() -> (Arc<Mutex<Vec<PollerHealth>>>, HealthEmitter) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let seen = events.clone();
        let emit: HealthEmitter = Arc::new(move |h| seen.lock().expect("lock").push(h.clone()));
        (events, emit)
    }

    async fn advance(dur: Duration) {
        tokio::time::advance(dur).await;
        tokio::task::yield_now().await;
    }

    #[test]
    fn delay_doubles_on_error_and_caps_at_five_minutes() {
        let iv = Intervals::new(Duration::from_secs(5), Duration::from_secs(60));
        assert_eq!(compute_delay(iv, true, 0), Duration::from_secs(5));
        assert_eq!(compute_delay(iv, true, 1), Duration::from_secs(10));
        assert_eq!(compute_delay(iv, true, 2), Duration::from_secs(20));
        assert_eq!(compute_delay(iv, true, 3), Duration::from_secs(40));
        assert_eq!(compute_delay(iv, true, 4), Duration::from_secs(80));
        assert_eq!(compute_delay(iv, true, 5), Duration::from_secs(160));
        assert_eq!(compute_delay(iv, true, 6), Duration::from_secs(300));
        assert_eq!(compute_delay(iv, true, 20), Duration::from_secs(300));

        // Closed interval uses `closed`.
        assert_eq!(compute_delay(iv, false, 0), Duration::from_secs(60));
        assert_eq!(compute_delay(iv, false, 1), Duration::from_secs(120));
        assert_eq!(compute_delay(iv, false, 2), Duration::from_secs(240));
        assert_eq!(compute_delay(iv, false, 3), Duration::from_secs(300));
    }

    #[test]
    fn health_serialises_camel_case_matching_ipc_md() {
        let v = serde_json::to_value(PollerHealth {
            poller: PollerKind::Portfolio,
            last_ok_at: Some("2026-12-04T15:00:00Z".into()),
            state: HealthState::BackingOff,
            message: Some("offline".into()),
            error_kind: Some(ErrorKind::Network),
        })
        .expect("ser");
        assert_eq!(
            v,
            serde_json::json!({
                "poller": "portfolio",
                "lastOkAt": "2026-12-04T15:00:00Z",
                "state": "backing_off",
                "message": "offline",
                "errorKind": "network"
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn respects_open_and_closed_intervals_and_emits_health() {
        let count = Arc::new(AtomicUsize::new(0));
        let (events, emit) = collect_health();
        let iv = Intervals::new(Duration::from_secs(5), Duration::from_secs(60));

        let poller = Poller::spawn(
            PollerKind::Quotes,
            iv,
            false,
            true,
            ok_fn(count.clone()),
            emit,
        );

        // Initial run executes immediately.
        tokio::task::yield_now().await;
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // Not yet at 4 s.
        advance(Duration::from_secs(4)).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // Second run fires at 5 s.
        advance(Duration::from_secs(1)).await;
        assert_eq!(count.load(Ordering::SeqCst), 2);

        // Switch to market closed: interval becomes 60 s.
        poller.set_market_open(false);
        tokio::task::yield_now().await;
        advance(Duration::from_secs(30)).await;
        assert_eq!(count.load(Ordering::SeqCst), 2);
        advance(Duration::from_secs(30)).await;
        assert_eq!(count.load(Ordering::SeqCst), 3);

        let seen = events.lock().expect("lock");
        assert_eq!(seen.len(), 3);
        assert!(seen.iter().all(|e| e.poller == PollerKind::Quotes
            && e.state == HealthState::Ok
            && e.last_ok_at.is_some()));
    }

    #[tokio::test(start_paused = true)]
    async fn backoff_doubles_on_errors_and_resets_on_recovery() {
        let count = Arc::new(AtomicUsize::new(0));
        let fail = Arc::new(AtomicBool::new(true));
        let (events, emit) = collect_health();
        let iv = Intervals::new(Duration::from_secs(5), Duration::from_secs(60));

        let _poller = Poller::spawn(
            PollerKind::Portfolio,
            iv,
            false,
            true,
            toggle_fn(count.clone(), fail.clone()),
            emit,
        );

        // Run 1 (t=0): fails -> next delay 10 s.
        tokio::task::yield_now().await;
        assert_eq!(count.load(Ordering::SeqCst), 1);

        advance(Duration::from_secs(9)).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // Run 2 (t=10): fails -> next delay 20 s.
        advance(Duration::from_secs(1)).await;
        assert_eq!(count.load(Ordering::SeqCst), 2);

        advance(Duration::from_secs(19)).await;
        assert_eq!(count.load(Ordering::SeqCst), 2);

        // Run 3 (t=30): succeeds -> resets delay back to 5 s.
        fail.store(false, Ordering::SeqCst);
        advance(Duration::from_secs(1)).await;
        assert_eq!(count.load(Ordering::SeqCst), 3);

        advance(Duration::from_secs(5)).await;
        assert_eq!(count.load(Ordering::SeqCst), 4);

        let states: Vec<HealthState> = events
            .lock()
            .expect("lock")
            .iter()
            .map(|e| e.state)
            .collect();
        assert_eq!(
            states,
            vec![
                HealthState::BackingOff,
                HealthState::BackingOff,
                HealthState::Ok,
                HealthState::Ok,
            ]
        );
        // P8-07: failures carry their error kind (offline banner); recoveries clear it.
        let kinds: Vec<Option<ErrorKind>> = events
            .lock()
            .expect("lock")
            .iter()
            .map(|e| e.error_kind)
            .collect();
        assert_eq!(
            kinds,
            vec![
                Some(ErrorKind::Network),
                Some(ErrorKind::Network),
                None,
                None
            ]
        );
    }

    #[tokio::test(start_paused = true)]
    async fn pause_stops_calls_and_resume_restarts_immediately() {
        let count = Arc::new(AtomicUsize::new(0));
        let (events, emit) = collect_health();
        let iv = Intervals::fixed(Duration::from_secs(5));

        let poller = Poller::spawn(
            PollerKind::Orders,
            iv,
            false,
            true,
            ok_fn(count.clone()),
            emit,
        );

        tokio::task::yield_now().await;
        assert_eq!(count.load(Ordering::SeqCst), 1);

        poller.set_paused(true);
        tokio::task::yield_now().await;

        // Even after a long wait, no more calls happen while paused.
        advance(Duration::from_secs(600)).await;
        assert_eq!(count.load(Ordering::SeqCst), 1);

        // Resuming runs immediately, then continues on the 5 s cadence.
        poller.set_paused(false);
        tokio::task::yield_now().await;
        assert_eq!(count.load(Ordering::SeqCst), 2);

        advance(Duration::from_secs(5)).await;
        assert_eq!(count.load(Ordering::SeqCst), 3);

        let states: Vec<HealthState> = events
            .lock()
            .expect("lock")
            .iter()
            .map(|e| e.state)
            .collect();
        assert_eq!(
            states,
            vec![
                HealthState::Ok,
                HealthState::Paused,
                HealthState::Ok,
                HealthState::Ok,
            ]
        );
    }
}
