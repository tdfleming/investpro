//! Omni response poller registration (docs/PLAN.md §11, docs/TASKS.md P4-02).
//!
//! One hub poller (`PollerKind::Omni`) runs [`OmniPoller::poll_due`]: it polls each
//! active Omni response when it is due and emits `omni-response`. Its cadence is the time
//! until the next response is due (1 s, then ×1.5 up to 5 s), or 60 s when idle;
//! `omni_send` triggers it so a new response is picked up at once. Pause/resume,
//! `poller-health` (`poller: "omni"`) and error backoff come from the scheduler.

use std::sync::Arc;

use tokio::time::Instant;

use crate::clearstreet::ClearStreetApi;
use crate::omni::poller::{IDLE_INTERVAL, OmniPoller};
use crate::pollers::{CadenceFn, Intervals, PollFn, PollerHub, PollerKind};

/// Registers the Omni poller on `hub`.
pub fn register_omni_poller(hub: &PollerHub, api: Arc<dyn ClearStreetApi>, omni: Arc<OmniPoller>) {
    let cadence_omni = omni.clone();
    let cadence: CadenceFn = Arc::new(move || Some(cadence_omni.cadence(Instant::now())));
    let run_once: PollFn = Arc::new(move || {
        let api = api.clone();
        let omni = omni.clone();
        Box::pin(async move { omni.poll_due(api.as_ref()).await })
    });
    hub.register_with_cadence(
        PollerKind::Omni,
        Intervals::fixed(IDLE_INTERVAL),
        Some(cadence),
        run_once,
    );
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use crate::omni::fake::OmniFake;
    use crate::omni::poller::OmniResponseEvent;
    use crate::pollers::{HealthEmitter, HealthState, PollerHealth};

    const THREAD: &str = "019dbae9-73b3-7fe0-bd14-25fe57e91475";
    const R1: &str = "019dbae9-73b4-7760-a947-8b4bcab57c49";

    async fn settle(d: Duration) {
        tokio::time::advance(d).await;
        for _ in 0..5 {
            tokio::task::yield_now().await;
        }
    }

    #[tokio::test(start_paused = true)]
    async fn hub_polls_a_tracked_response_to_the_end_and_reports_health() {
        let health: Arc<Mutex<Vec<PollerHealth>>> = Arc::default();
        let sink = health.clone();
        let emit_health: HealthEmitter =
            Arc::new(move |h| sink.lock().expect("lock").push(h.clone()));
        let hub = PollerHub::new(emit_health);

        let events: Arc<Mutex<Vec<OmniResponseEvent>>> = Arc::default();
        let ev = events.clone();
        let omni = Arc::new(OmniPoller::new(Arc::new(move |e| {
            ev.lock().expect("lock").push(e.clone())
        })));
        let path = format!("/v1/omni-ai/responses/{R1}");
        let api = Arc::new(
            OmniFake::new()
                .get(
                    &path,
                    json!({ "id": R1, "thread_id": THREAD, "status": "running",
                    "content": { "parts": [{ "type": "thinking", "thoughts": ["…"] }] } }),
                )
                .get(
                    &path,
                    json!({ "id": R1, "thread_id": THREAD, "status": "succeeded",
                    "content": { "parts": [{ "type": "text", "text": "Done" }] } }),
                ),
        );
        register_omni_poller(&hub, api.clone(), omni.clone());
        settle(Duration::ZERO).await;
        assert!(api.calls().is_empty(), "idle: nothing to poll");

        omni.track(R1, THREAD, 19816);
        hub.trigger(PollerKind::Omni);
        settle(Duration::ZERO).await;
        settle(Duration::from_secs(1)).await;
        assert_eq!(api.calls().len(), 1);
        settle(Duration::from_millis(1500)).await;
        assert_eq!(api.calls().len(), 2);
        settle(Duration::from_secs(30)).await;
        assert_eq!(api.calls().len(), 2, "stopped after the final status");

        let events = events.lock().expect("lock");
        assert_eq!(events.len(), 2);
        assert!(events[1].is_final);
        let health = health.lock().expect("lock");
        assert!(health.iter().all(|h| h.poller == PollerKind::Omni));
        assert!(health.iter().any(|h| h.state == HealthState::Ok));
        assert_eq!(
            serde_json::to_value(&health[0]).expect("json")["poller"],
            json!("omni")
        );
    }
}
