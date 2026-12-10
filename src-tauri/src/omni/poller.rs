//! Omni response poller (TASKS.md P4-02, PLAN.md §11).
//!
//! Each response started by `omni_send` is polled with `GET /v1/omni-ai/responses/{id}`:
//! first after 1 s, then every previous delay × 1.5, capped at 5 s. Polling stops on
//! `succeeded`, `failed`, `canceled` or an unknown status (the spec says to treat unknown
//! statuses as terminal). On `steered` / `merged` with `continued_in_response_id`, the
//! continuation is polled at once. Every change is emitted as `omni-response`; the last
//! event for a response has `final: true`.
//!
//! The parts of every response seen are kept in a bounded in-memory [`ResponseStore`] so
//! `omni_action_to_drafts` can find a structured action by id. Parts are kept and emitted
//! exactly as ClearStreet sent them (JSON values), so a part type or action this app
//! doesn't know yet never breaks polling.
//!
//! Every response is tracked under the account that was selected when it was sent, and
//! that account travels in each `omni-response` event (`accountId`) and in the store. When
//! the selected account changes, or the session leaves `Connected` (forget, lock, 401),
//! [`OmniPoller::observe_session`] drops every active poll and the whole store; a pasted
//! API key does the same through [`OmniPoller::clear`]. A poll already in flight when that
//! happens is discarded (nothing stored, nothing emitted). Because pollers only pause
//! while the session is not connected, which clears everything, [`MAX_LIFETIME`] never
//! counts paused time.
//!
//! The poller itself is one hub poller (`PollerKind::Omni`, see `pollers/omni.rs`): it gets
//! pause/resume, `poller-health` and error backoff from the scheduler. Its cadence is the
//! time until the next response is due, or [`IDLE_INTERVAL`] when nothing is active.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::time::Instant;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{OmniError, ResponseStatus};
use crate::commands::watchlists::id_segment;
use crate::error::{AppError, ErrorKind};
use crate::session::SessionState;

/// First poll after a response starts.
pub const FIRST_DELAY: Duration = Duration::from_secs(1);
/// Longest gap between polls of one response.
pub const MAX_DELAY: Duration = Duration::from_secs(5);
/// Cadence when no response is being polled. `omni_send` triggers the poller, so this
/// only bounds how often an idle poller wakes up.
pub const IDLE_INTERVAL: Duration = Duration::from_secs(60);
/// Shortest cadence the poller asks for (a continuation is due "at once").
pub const MIN_CADENCE: Duration = Duration::from_millis(100);
/// A response still not final after this long is given up on (polling stops; the answer
/// stays readable in the thread's messages once it ends).
pub const MAX_LIFETIME: Duration = Duration::from_secs(15 * 60);
/// Most `continued_in_response_id` hops followed from one sent message.
pub const MAX_HOPS: u32 = 20;
/// Responses whose parts are kept for `omni_action_to_drafts`; the oldest is evicted.
pub const STORE_CAPACITY: usize = 200;

/// TASKS.md P4-02: `failed` with `error.code == "execution_interrupted"`.
pub const INTERRUPTED_CODE: &str = "execution_interrupted";
pub const INTERRUPTED_MESSAGE: &str = "Omni was interrupted. Send your message again.";
pub const FAILED_MESSAGE: &str = "Omni couldn't finish that answer. Try again.";
pub const LOST_CODE: &str = "unavailable";
pub const LOST_MESSAGE: &str = "Omni's answer couldn't be loaded. Send your message again.";
pub const TIMEOUT_CODE: &str = "timeout";
pub const TIMEOUT_MESSAGE: &str = "Omni took too long to answer. Try again.";

/// `GET /v1/omni-ai/responses/{id}` → `data` (spec `Response`), with the parts kept raw.
#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct ResponseSnapshot {
    pub id: String,
    pub thread_id: String,
    pub status: ResponseStatus,
    #[serde(default)]
    pub content: Option<SnapshotContent>,
    #[serde(default)]
    pub continued_in_response_id: Option<String>,
    #[serde(default)]
    pub error: Option<OmniError>,
    /// The assistant message this response writes (target of `omni_feedback`).
    #[serde(default)]
    pub output_message_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct SnapshotContent {
    #[serde(default)]
    pub parts: Vec<Value>,
}

impl ResponseSnapshot {
    pub fn parts(&self) -> Vec<Value> {
        self.content
            .as_ref()
            .map(|c| c.parts.clone())
            .unwrap_or_default()
    }
}

/// `GET /v1/omni-ai/responses/{id}`.
pub async fn fetch_response(
    api: &dyn ClearStreetApi,
    response_id: &str,
) -> Result<ResponseSnapshot, AppError> {
    let id = id_segment("responseId", response_id)?;
    let env = api
        .get_json(&format!("{}/responses/{id}", super::BASE), &[])
        .await?;
    match env.data {
        Some(d) if !d.is_null() => Ok(serde_json::from_value(d)?),
        _ => Err(AppError::api("Omni's answer is missing.")),
    }
}

/// Error carried by a final `omni-response` event. `message` is a user-facing sentence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OmniEventError {
    pub code: String,
    pub message: String,
}

/// Payload of the `omni-response` event (IPC.md § Events). `parts` are the API's
/// `ResponseContentPart`s, unchanged.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OmniResponseEvent {
    /// The account the response was sent for (the UI drops events for other accounts).
    pub account_id: i64,
    pub response_id: String,
    pub thread_id: String,
    pub status: ResponseStatus,
    pub parts: Vec<Value>,
    #[serde(rename = "final")]
    pub is_final: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continued_in_response_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<OmniEventError>,
    /// The response's `output_message_id` once ClearStreet reports it (UI: feedback target).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_message_id: Option<String>,
}

pub type OmniEmitter = Arc<dyn Fn(&OmniResponseEvent) + Send + Sync>;

/// What `omni_action_to_drafts` needs from a response.
#[derive(Debug, Clone, PartialEq)]
pub struct StoredResponse {
    /// The account selected when the response was sent (or, for a store miss, the account
    /// whose thread list contains the response's thread).
    pub account_id: i64,
    pub thread_id: String,
    pub parts: Vec<Value>,
}

/// Bounded map response id → parts, oldest evicted first.
pub struct ResponseStore {
    capacity: usize,
    inner: Mutex<VecDeque<(String, StoredResponse)>>,
}

impl ResponseStore {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            inner: Mutex::new(VecDeque::new()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, VecDeque<(String, StoredResponse)>> {
        // Holds plain data only; a panic elsewhere can't leave it half-updated.
        self.inner.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Inserts or replaces `id` (it becomes the newest entry).
    pub fn insert(&self, id: &str, stored: StoredResponse) {
        let mut inner = self.lock();
        inner.retain(|(k, _)| k != id);
        inner.push_back((id.to_string(), stored));
        while inner.len() > self.capacity {
            inner.pop_front();
        }
    }

    pub fn get(&self, id: &str) -> Option<StoredResponse> {
        self.lock()
            .iter()
            .find(|(k, _)| k == id)
            .map(|(_, v)| v.clone())
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    /// Drops every stored response.
    pub fn clear(&self) {
        self.lock().clear();
    }
}

/// What was last emitted for a response (to emit only on change).
#[derive(Debug, Clone, PartialEq)]
struct Emitted {
    status: ResponseStatus,
    parts: Vec<Value>,
    continued: Option<String>,
}

#[derive(Debug, Clone)]
struct Active {
    account_id: i64,
    response_id: String,
    thread_id: String,
    delay: Duration,
    next_due: Instant,
    /// When the user's message was sent (continuations keep it).
    started: Instant,
    hops: u32,
    last: Option<Emitted>,
}

impl Active {
    fn new(account_id: i64, response_id: String, thread_id: String, now: Instant) -> Self {
        Self {
            account_id,
            response_id,
            thread_id,
            delay: FIRST_DELAY,
            next_due: now + FIRST_DELAY,
            started: now,
            hops: 0,
            last: None,
        }
    }

    fn final_event(&self, error: OmniEventError) -> OmniResponseEvent {
        let (status, parts) = match &self.last {
            Some(e)
                if e.status != ResponseStatus::Queued && e.status != ResponseStatus::Running =>
            {
                (e.status, e.parts.clone())
            }
            Some(e) => (ResponseStatus::Failed, e.parts.clone()),
            None => (ResponseStatus::Failed, vec![]),
        };
        OmniResponseEvent {
            account_id: self.account_id,
            response_id: self.response_id.clone(),
            thread_id: self.thread_id.clone(),
            status,
            parts,
            is_final: true,
            continued_in_response_id: None,
            error: Some(error),
            output_message_id: None,
        }
    }
}

/// What to do with an active response after one poll.
enum Next {
    Keep(Active),
    Done,
    Continue(Active),
}

fn next_delay(delay: Duration) -> Duration {
    delay.mul_f64(1.5).min(MAX_DELAY)
}

/// Errors that won't fix themselves by polling again: give up on the response.
fn is_permanent(err: &AppError) -> bool {
    matches!(
        err.kind,
        ErrorKind::Api | ErrorKind::Forbidden | ErrorKind::Validation | ErrorKind::Internal
    )
}

fn failure_error(snapshot: &ResponseSnapshot) -> Option<OmniEventError> {
    if snapshot.status != ResponseStatus::Failed {
        return None;
    }
    let code = snapshot
        .error
        .as_ref()
        .map(|e| e.code.clone())
        .unwrap_or_else(|| "failed".to_string());
    let message = if code == INTERRUPTED_CODE {
        INTERRUPTED_MESSAGE
    } else {
        FAILED_MESSAGE
    };
    if let Some(e) = &snapshot.error {
        tracing::info!(code = %e.code, response_id = %snapshot.id, "omni response failed");
    }
    Some(OmniEventError {
        code,
        message: message.to_string(),
    })
}

/// Applies one successful poll. Returns what to do next and the event to emit, if any.
fn apply_snapshot(
    mut a: Active,
    snapshot: ResponseSnapshot,
    store: &ResponseStore,
    now: Instant,
) -> (Next, Option<OmniResponseEvent>) {
    let parts = snapshot.parts();
    let thread_id = if snapshot.thread_id.is_empty() {
        a.thread_id.clone()
    } else {
        snapshot.thread_id.clone()
    };
    store.insert(
        &a.response_id,
        StoredResponse {
            account_id: a.account_id,
            thread_id: thread_id.clone(),
            parts: parts.clone(),
        },
    );
    a.thread_id = thread_id.clone();

    let continued = match snapshot.status {
        ResponseStatus::Steered | ResponseStatus::Merged => snapshot
            .continued_in_response_id
            .clone()
            .filter(|id| !id.is_empty()),
        _ => None,
    };
    let still_running = matches!(
        snapshot.status,
        ResponseStatus::Queued | ResponseStatus::Running
    );

    let mut event = OmniResponseEvent {
        account_id: a.account_id,
        response_id: a.response_id.clone(),
        thread_id: thread_id.clone(),
        status: snapshot.status,
        parts: parts.clone(),
        is_final: false,
        continued_in_response_id: continued.clone(),
        error: None,
        output_message_id: snapshot
            .output_message_id
            .clone()
            .filter(|id| !id.is_empty()),
    };

    let next = if still_running {
        a.delay = next_delay(a.delay);
        a.next_due = now + a.delay;
        Next::Keep(a.clone())
    } else if let Some(next_id) = continued {
        if a.hops >= MAX_HOPS || id_segment("continuedInResponseId", &next_id).is_err() {
            tracing::warn!(response_id = %a.response_id, hops = a.hops, "omni continuation not followed");
            event.is_final = true;
            event.continued_in_response_id = None;
            event.error = Some(OmniEventError {
                code: LOST_CODE.into(),
                message: LOST_MESSAGE.into(),
            });
            Next::Done
        } else {
            Next::Continue(Active {
                account_id: a.account_id,
                response_id: next_id,
                thread_id,
                delay: FIRST_DELAY,
                // The spec: poll the continuation at once.
                next_due: now,
                started: a.started,
                hops: a.hops + 1,
                last: None,
            })
        }
    } else {
        // succeeded / failed / canceled / unknown, or steered/merged with nowhere to go.
        event.is_final = true;
        event.error = failure_error(&snapshot);
        Next::Done
    };

    let emitted = Emitted {
        status: event.status,
        parts,
        continued: event.continued_in_response_id.clone(),
    };
    let changed = a.last.as_ref() != Some(&emitted);
    let event = (changed || event.is_final).then_some(event);
    let next = match next {
        Next::Keep(mut k) => {
            k.last = Some(emitted);
            Next::Keep(k)
        }
        other => other,
    };
    (next, event)
}

/// Active polls plus what scopes them. One lock so a clear and a poll's result can't
/// interleave.
#[derive(Default)]
struct Tracked {
    active: Vec<Active>,
    /// Bumped by every [`OmniPoller::clear`]; a poll started under an older generation is
    /// discarded when it returns.
    generation: u64,
    /// The selected account last seen by [`OmniPoller::observe_session`].
    session_account: Option<i64>,
    /// Responses taken out of `active` by a running [`OmniPoller::poll_due`] (id →
    /// account), so [`OmniPoller::tracked_account`] still sees them while in flight.
    in_flight: Vec<(String, i64)>,
}

impl Tracked {
    /// Drops every active and in-flight poll and bumps the generation. The caller clears
    /// the store while still holding the lock.
    fn reset(&mut self) {
        self.active.clear();
        self.in_flight.clear();
        self.generation = self.generation.wrapping_add(1);
    }
}

/// Tracks active responses and the parts store; polled by the hub's Omni poller.
pub struct OmniPoller {
    tracked: Mutex<Tracked>,
    store: ResponseStore,
    emit: OmniEmitter,
}

impl OmniPoller {
    pub fn new(emit: OmniEmitter) -> Self {
        Self {
            tracked: Mutex::new(Tracked::default()),
            store: ResponseStore::new(STORE_CAPACITY),
            emit,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Tracked> {
        // Plain data; recovering from poisoning keeps polling working.
        self.tracked.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn store(&self) -> &ResponseStore {
        &self.store
    }

    /// Starts polling `response_id` for `account_id` (first poll after [`FIRST_DELAY`]).
    /// Already tracked → nothing changes. Call `PollerHub::trigger(PollerKind::Omni)`
    /// afterwards so the poller picks up the new cadence.
    pub fn track(&self, response_id: &str, thread_id: &str, account_id: i64) {
        let mut tracked = self.lock();
        if tracked.active.iter().any(|a| a.response_id == response_id) {
            return;
        }
        tracked.active.push(Active::new(
            account_id,
            response_id.to_string(),
            thread_id.to_string(),
            Instant::now(),
        ));
    }

    /// The account a response belongs to, as far as this poller knows: being polled
    /// (also while a poll of it is in flight), or stored (finished, or read for an
    /// action). `None` when the poller has never seen it in this generation.
    pub fn tracked_account(&self, response_id: &str) -> Option<i64> {
        let tracked = self.lock();
        tracked
            .active
            .iter()
            .find(|a| a.response_id == response_id)
            .map(|a| a.account_id)
            .or_else(|| {
                tracked
                    .in_flight
                    .iter()
                    .find(|(id, _)| id == response_id)
                    .map(|(_, a)| *a)
            })
            .or_else(|| self.store.get(response_id).map(|s| s.account_id))
    }

    /// The current clear generation (see [`OmniPoller::store_if_current`]).
    pub fn generation(&self) -> u64 {
        self.lock().generation
    }

    /// Stores `stored` under `id` only if nothing was cleared since `generation` was
    /// read. Returns whether it was stored. For callers that read a response across
    /// awaits (`omni_action_to_drafts` on a store miss).
    pub fn store_if_current(&self, generation: u64, id: &str, stored: StoredResponse) -> bool {
        let tracked = self.lock();
        if tracked.generation != generation {
            return false;
        }
        self.store.insert(id, stored);
        true
    }

    /// Drops every active poll and every stored response (account switch, session ended,
    /// API key pasted). A poll in flight is discarded when it returns.
    pub fn clear(&self) {
        let mut tracked = self.lock();
        tracked.reset();
        // Under the same lock, so a poll can't store a result after this.
        self.store.clear();
    }

    /// Called on every session state change: a different selected account, or any state
    /// other than `Connected`, clears everything. The check and the clear happen under
    /// one lock, so a `track` for the new account can't be wiped by a late clear.
    pub fn observe_session(&self, state: &SessionState) {
        let mut tracked = self.lock();
        let changed = match state {
            SessionState::Connected {
                selected_account_id,
                ..
            } => {
                let changed = tracked
                    .session_account
                    .is_some_and(|a| a != *selected_account_id);
                tracked.session_account = Some(*selected_account_id);
                changed
            }
            _ => {
                tracked.session_account = None;
                true
            }
        };
        if changed {
            tracked.reset();
            self.store.clear();
        }
    }

    /// Response ids being polled (tests, diagnostics).
    pub fn active_ids(&self) -> Vec<String> {
        self.lock()
            .active
            .iter()
            .map(|a| a.response_id.clone())
            .collect()
    }

    /// The hub's cadence: time until the next response is due, or [`IDLE_INTERVAL`].
    pub fn cadence(&self, now: Instant) -> Duration {
        self.lock()
            .active
            .iter()
            .map(|a| a.next_due.saturating_duration_since(now))
            .min()
            .map(|d| d.max(MIN_CADENCE))
            .unwrap_or(IDLE_INTERVAL)
    }

    /// Polls every response that is due, emits events, and updates the active set.
    /// Returns the first error met (after handling every due response) so the hub shows
    /// `backing_off` and slows down; transient errors keep the response active. If the
    /// poller is cleared while a poll is in flight, the rest of the run is discarded.
    ///
    /// Every event is emitted while holding the poller's lock after checking that nothing
    /// was cleared, so no event can follow a clear. The emitter must not call back into
    /// the poller.
    pub async fn poll_due(&self, api: &dyn ClearStreetApi) -> Result<(), AppError> {
        let now = Instant::now();
        let mut due: Vec<Active> = Vec::new();
        let mut expired: Vec<Active> = Vec::new();
        let generation = {
            let mut tracked = self.lock();
            let mut keep = Vec::with_capacity(tracked.active.len());
            for a in tracked.active.drain(..) {
                if now.saturating_duration_since(a.started) > MAX_LIFETIME {
                    expired.push(a);
                } else if a.next_due <= now {
                    due.push(a);
                } else {
                    keep.push(a);
                }
            }
            tracked.active = keep;
            // Give-ups are emitted under the same lock as the drain, so a clear can't
            // slip in between (no event after a clear).
            for a in expired {
                tracing::warn!(response_id = %a.response_id, "omni response gave up after the time limit");
                (self.emit)(&a.final_event(OmniEventError {
                    code: TIMEOUT_CODE.into(),
                    message: TIMEOUT_MESSAGE.into(),
                }));
            }
            tracked.in_flight = due
                .iter()
                .map(|a| (a.response_id.clone(), a.account_id))
                .collect();
            tracked.generation
        };

        let mut first_error: Option<AppError> = None;
        let mut queue: VecDeque<Active> = due.into();
        let mut back: Vec<Active> = Vec::new();
        while let Some(mut a) = queue.pop_front() {
            let polled_at = Instant::now();
            let result = fetch_response(api, &a.response_id).await;
            let mut tracked = self.lock();
            if tracked.generation != generation {
                // Cleared (account switch, session change) while this poll was in flight.
                tracing::debug!(response_id = %a.response_id, "omni poll discarded after a session change");
                return Ok(());
            }
            match result {
                Ok(snapshot) => {
                    let (next, event) = apply_snapshot(a, snapshot, &self.store, polled_at);
                    if let Some(event) = event {
                        (self.emit)(&event);
                    }
                    match next {
                        Next::Keep(k) => back.push(k),
                        Next::Done => {}
                        // Polled in this same run ("at once"); bounded by MAX_HOPS.
                        Next::Continue(c) => {
                            tracked
                                .in_flight
                                .push((c.response_id.clone(), c.account_id));
                            queue.push_back(c);
                        }
                    }
                    drop(tracked);
                }
                Err(err) if is_permanent(&err) => {
                    tracing::warn!(
                        response_id = %a.response_id,
                        kind = ?err.kind,
                        request_id = ?err.request_id,
                        "omni response can't be polled; giving up"
                    );
                    (self.emit)(&a.final_event(OmniEventError {
                        code: LOST_CODE.into(),
                        message: LOST_MESSAGE.into(),
                    }));
                    drop(tracked);
                    first_error.get_or_insert(err);
                }
                Err(err) => {
                    drop(tracked);
                    // Network, 5xx, 429, 401: try again later (the hub backs off and a
                    // 401 pauses every poller until the session reconnects).
                    tracing::debug!(response_id = %a.response_id, kind = ?err.kind, "omni poll failed");
                    a.delay = next_delay(a.delay);
                    a.next_due = polled_at + a.delay;
                    back.push(a);
                    first_error.get_or_insert(err);
                }
            }
        }

        {
            let mut tracked = self.lock();
            if tracked.generation == generation {
                for a in back {
                    if !tracked
                        .active
                        .iter()
                        .any(|x| x.response_id == a.response_id)
                    {
                        tracked.active.push(a);
                    }
                }
                tracked.in_flight.clear();
            }
        }
        match first_error {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::omni::fake::OmniFake;
    use serde_json::json;

    const ACCOUNT: i64 = 19816;
    const THREAD: &str = "019dbae9-73b3-7fe0-bd14-25fe57e91475";
    const R1: &str = "019dbae9-73b4-7760-a947-8b4bcab57c49";
    const R2: &str = "019dbaec-8dd3-7fa3-89d0-5303609f125f";

    fn path(id: &str) -> String {
        format!("/v1/omni-ai/responses/{id}")
    }

    fn snap(id: &str, status: &str, parts: Value) -> Value {
        json!({ "id": id, "thread_id": THREAD, "status": status, "content": { "parts": parts } })
    }

    fn thinking() -> Value {
        json!([{ "type": "thinking", "thoughts": ["Looking up AAPL…"] }])
    }

    fn prefill() -> Value {
        json!([
            { "type": "text", "text": "Here is the order." },
            { "type": "structured_action", "action_id": "act-1", "clicked": false,
              "action": { "prefill_order": { "action_type": "NEW", "orders": [{
                  "symbol": "AAPL", "side": "BUY", "quantity": "1", "order_type": "LIMIT",
                  "time_in_force": "DAY", "limit_price": "150" }] } } }
        ])
    }

    fn recorder() -> (OmniEmitter, Arc<Mutex<Vec<OmniResponseEvent>>>) {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = events.clone();
        (
            Arc::new(move |e: &OmniResponseEvent| sink.lock().expect("lock").push(e.clone())),
            events,
        )
    }

    async fn advance(d: Duration) {
        tokio::time::advance(d).await;
    }

    /// Runs the poller the way the hub would: poll, then sleep the cadence, `rounds` times.
    async fn drive(
        poller: &OmniPoller,
        api: &OmniFake,
        rounds: usize,
    ) -> Vec<Result<(), AppError>> {
        let mut results = vec![];
        for _ in 0..rounds {
            let wait = poller.cadence(Instant::now());
            advance(wait).await;
            results.push(poller.poll_due(api).await);
            if poller.active_ids().is_empty() {
                break;
            }
        }
        results
    }

    #[tokio::test(start_paused = true)]
    async fn polls_at_1s_then_x1_5_capped_at_5s() {
        let (emit, _events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new().get(&path(R1), snap(R1, "running", thinking()));
        let start = Instant::now();
        poller.track(R1, THREAD, ACCOUNT);
        assert_eq!(poller.cadence(start), FIRST_DELAY);
        let mut gaps = vec![];
        let mut last = start;
        for _ in 0..7 {
            let wait = poller.cadence(Instant::now());
            advance(wait).await;
            poller.poll_due(&api).await.expect("ok");
            let t = Instant::now();
            gaps.push((t - last).as_millis());
            last = t;
        }
        assert_eq!(gaps, vec![1000, 1500, 2250, 3375, 5000, 5000, 5000]);
        // Idle cadence once nothing is active.
        let idle = OmniPoller::new(recorder().0);
        assert_eq!(idle.cadence(Instant::now()), IDLE_INTERVAL);
    }

    #[tokio::test(start_paused = true)]
    async fn final_event_carries_output_message_id() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let mut done = snap(R1, "succeeded", prefill());
        done["output_message_id"] = json!("019dbafd-db61-73a0-8bd9-d4034d132f81");
        let api = OmniFake::new()
            .get(&path(R1), snap(R1, "running", thinking()))
            .get(&path(R1), done);
        poller.track(R1, THREAD, ACCOUNT);
        drive(&poller, &api, 5).await;
        let events = events.lock().expect("lock").clone();
        let first = serde_json::to_value(&events[0]).expect("json");
        assert!(
            first.get("outputMessageId").is_none(),
            "absent until reported"
        );
        let last = serde_json::to_value(events.last().expect("event")).expect("json");
        assert_eq!(last["final"], json!(true));
        assert_eq!(
            last["outputMessageId"],
            json!("019dbafd-db61-73a0-8bd9-d4034d132f81")
        );
    }

    #[tokio::test(start_paused = true)]
    async fn queued_running_succeeded_emits_parts_and_stops() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new()
            .get(&path(R1), snap(R1, "queued", json!([])))
            .get(&path(R1), snap(R1, "running", thinking()))
            .get(&path(R1), snap(R1, "running", thinking()))
            .get(&path(R1), snap(R1, "succeeded", prefill()));
        poller.track(R1, THREAD, ACCOUNT);
        let results = drive(&poller, &api, 10).await;
        assert!(results.iter().all(Result::is_ok));
        assert!(poller.active_ids().is_empty(), "stopped on succeeded");
        assert_eq!(api.calls().len(), 4, "no polls after the final status");

        let events = events.lock().expect("lock").clone();
        let statuses: Vec<_> = events.iter().map(|e| (e.status, e.is_final)).collect();
        // The repeated identical `running` snapshot is not emitted twice.
        assert_eq!(
            statuses,
            vec![
                (ResponseStatus::Queued, false),
                (ResponseStatus::Running, false),
                (ResponseStatus::Succeeded, true)
            ]
        );
        assert_eq!(
            events[1].parts,
            thinking().as_array().cloned().expect("arr")
        );
        let last = serde_json::to_value(&events[2]).expect("json");
        assert_eq!(last["responseId"], json!(R1));
        assert_eq!(last["threadId"], json!(THREAD));
        assert_eq!(last["final"], json!(true));
        assert_eq!(last["status"], json!("succeeded"));
        assert_eq!(
            last["parts"][1]["action"]["prefill_order"]["orders"][0]["limit_price"],
            json!("150")
        );
        assert!(last.get("error").is_none());
        assert!(last.get("continuedInResponseId").is_none());

        // Parts stored for omni_action_to_drafts.
        let stored = poller.store().get(R1).expect("stored");
        assert_eq!(stored.parts, prefill().as_array().cloned().expect("arr"));
    }

    #[tokio::test(start_paused = true)]
    async fn failed_execution_interrupted_says_send_again() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new().get(
            &path(R1),
            json!({ "id": R1, "thread_id": THREAD, "status": "failed",
                    "error": { "code": "execution_interrupted", "message": "worker restarted" } }),
        );
        poller.track(R1, THREAD, ACCOUNT);
        drive(&poller, &api, 3).await;
        let events = events.lock().expect("lock").clone();
        assert_eq!(events.len(), 1);
        assert!(events[0].is_final);
        assert_eq!(events[0].status, ResponseStatus::Failed);
        assert_eq!(
            events[0].error,
            Some(OmniEventError {
                code: "execution_interrupted".into(),
                message: "Omni was interrupted. Send your message again.".into()
            })
        );
        assert!(poller.active_ids().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn other_failures_get_a_generic_message() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new().get(
            &path(R1),
            json!({ "id": R1, "thread_id": THREAD, "status": "failed",
                    "error": { "code": "model_error", "message": "internal detail" } }),
        );
        poller.track(R1, THREAD, ACCOUNT);
        drive(&poller, &api, 3).await;
        let e = events.lock().expect("lock")[0].clone();
        assert_eq!(e.error.expect("error").message, FAILED_MESSAGE);
    }

    #[tokio::test(start_paused = true)]
    async fn canceled_is_final_without_error() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new()
            .get(&path(R1), snap(R1, "running", thinking()))
            .get(&path(R1), snap(R1, "canceled", thinking()));
        poller.track(R1, THREAD, ACCOUNT);
        drive(&poller, &api, 5).await;
        let events = events.lock().expect("lock").clone();
        let last = events.last().expect("event");
        assert_eq!(last.status, ResponseStatus::Canceled);
        assert!(last.is_final);
        assert!(last.error.is_none());
        assert!(poller.active_ids().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn unknown_status_is_terminal() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new().get(&path(R1), snap(R1, "archived", json!([])));
        poller.track(R1, THREAD, ACCOUNT);
        drive(&poller, &api, 3).await;
        let e = events.lock().expect("lock")[0].clone();
        assert_eq!(e.status, ResponseStatus::Other);
        assert!(e.is_final);
        assert!(poller.active_ids().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn steered_follows_the_continuation_at_once() {
        for status in ["steered", "merged"] {
            let (emit, events) = recorder();
            let poller = OmniPoller::new(emit);
            let api = OmniFake::new()
                .get(
                    &path(R1),
                    json!({ "id": R1, "thread_id": THREAD, "status": status,
                            "continued_in_response_id": R2, "content": { "parts": thinking() } }),
                )
                .get(&path(R2), snap(R2, "running", thinking()))
                .get(&path(R2), snap(R2, "succeeded", prefill()));
            poller.track(R1, THREAD, ACCOUNT);
            advance(FIRST_DELAY).await;
            poller.poll_due(&api).await.expect("ok");
            // R1's poll and R2's first poll happen in the same run.
            assert_eq!(
                api.calls()
                    .iter()
                    .map(|c| c.path.clone())
                    .collect::<Vec<_>>(),
                vec![path(R1), path(R2)]
            );
            assert_eq!(poller.active_ids(), vec![R2.to_string()]);
            drive(&poller, &api, 5).await;
            let events = events.lock().expect("lock").clone();
            let first = serde_json::to_value(&events[0]).expect("json");
            assert_eq!(first["status"], json!(status));
            assert_eq!(first["final"], json!(false));
            assert_eq!(first["continuedInResponseId"], json!(R2));
            let last = events.last().expect("last");
            assert_eq!(last.response_id, R2);
            assert_eq!(last.thread_id, THREAD);
            assert!(last.is_final);
            assert!(poller.store().get(R1).is_some() && poller.store().get(R2).is_some());
        }
    }

    #[tokio::test(start_paused = true)]
    async fn steered_without_continuation_is_final() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new().get(&path(R1), snap(R1, "steered", json!([])));
        poller.track(R1, THREAD, ACCOUNT);
        drive(&poller, &api, 3).await;
        let e = events.lock().expect("lock")[0].clone();
        assert!(e.is_final);
        assert!(poller.active_ids().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn continuation_loops_stop_after_max_hops() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        // R1 → R2 → R1 → … forever.
        let api = OmniFake::new()
            .get(&path(R1), json!({ "id": R1, "thread_id": THREAD, "status": "merged", "continued_in_response_id": R2 }))
            .get(&path(R2), json!({ "id": R2, "thread_id": THREAD, "status": "merged", "continued_in_response_id": R1 }));
        poller.track(R1, THREAD, ACCOUNT);
        advance(FIRST_DELAY).await;
        poller.poll_due(&api).await.expect("ok");
        assert_eq!(api.calls().len() as u32, MAX_HOPS + 1);
        let last = events.lock().expect("lock").last().cloned().expect("event");
        assert!(last.is_final);
        assert_eq!(last.error.expect("error").message, LOST_MESSAGE);
        assert!(poller.active_ids().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn transient_errors_keep_polling_and_permanent_ones_give_up() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new()
            .get_err(&path(R1), AppError::network("down"))
            .get_err(&path(R1), AppError::server())
            .get(&path(R1), snap(R1, "succeeded", prefill()));
        poller.track(R1, THREAD, ACCOUNT);
        let results = drive(&poller, &api, 5).await;
        assert_eq!(results.len(), 3);
        assert!(results[0].is_err() && results[1].is_err() && results[2].is_ok());
        assert!(events.lock().expect("lock").last().expect("e").is_final);

        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new().get_err(
            &path(R1),
            AppError::api("Resource not found").with_http_status(404),
        );
        poller.track(R1, THREAD, ACCOUNT);
        let results = drive(&poller, &api, 5).await;
        assert_eq!(results.len(), 1);
        assert!(results[0].is_err());
        let e = events.lock().expect("lock")[0].clone();
        assert!(e.is_final);
        assert_eq!(e.status, ResponseStatus::Failed);
        assert_eq!(e.thread_id, THREAD);
        assert_eq!(e.error.expect("error").message, LOST_MESSAGE);
        assert!(poller.active_ids().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn unauthorized_keeps_the_response_for_after_reconnect() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new().get_err(&path(R1), AppError::unauthorized());
        poller.track(R1, THREAD, ACCOUNT);
        advance(FIRST_DELAY).await;
        assert!(poller.poll_due(&api).await.is_err());
        assert_eq!(poller.active_ids(), vec![R1.to_string()]);
        assert!(events.lock().expect("lock").is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn gives_up_after_the_time_limit() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new().get(&path(R1), snap(R1, "running", thinking()));
        poller.track(R1, THREAD, ACCOUNT);
        advance(FIRST_DELAY).await;
        poller.poll_due(&api).await.expect("ok");
        advance(MAX_LIFETIME).await;
        poller.poll_due(&api).await.expect("ok");
        let events = events.lock().expect("lock").clone();
        let last = events.last().expect("event");
        assert!(last.is_final);
        assert_eq!(last.error.as_ref().expect("error").message, TIMEOUT_MESSAGE);
        assert_eq!(last.parts, thinking().as_array().cloned().expect("arr"));
        assert!(poller.active_ids().is_empty());
    }

    #[tokio::test(start_paused = true)]
    async fn tracking_twice_is_a_no_op() {
        let poller = OmniPoller::new(recorder().0);
        poller.track(R1, THREAD, ACCOUNT);
        poller.track(R1, THREAD, ACCOUNT);
        assert_eq!(poller.active_ids().len(), 1);
    }

    #[test]
    fn store_is_bounded_and_evicts_the_oldest() {
        let store = ResponseStore::new(3);
        for i in 0..5 {
            store.insert(
                &format!("r{i}"),
                StoredResponse {
                    account_id: ACCOUNT,
                    thread_id: "t".into(),
                    parts: vec![json!(i)],
                },
            );
        }
        assert_eq!(store.len(), 3);
        assert!(store.get("r0").is_none() && store.get("r1").is_none());
        // Re-inserting refreshes an entry.
        store.insert(
            "r2",
            StoredResponse {
                account_id: ACCOUNT,
                thread_id: "t".into(),
                parts: vec![],
            },
        );
        store.insert(
            "r5",
            StoredResponse {
                account_id: ACCOUNT,
                thread_id: "t".into(),
                parts: vec![],
            },
        );
        assert!(store.get("r2").is_some());
        assert!(store.get("r3").is_none());
        assert_eq!(STORE_CAPACITY, 200);
    }

    fn connected(account_id: i64) -> SessionState {
        SessionState::Connected {
            host: "localhost:4011".into(),
            build: "mock".into(),
            account_ids: vec![ACCOUNT, 22070],
            selected_account_id: account_id,
            key_expires_at: None,
        }
    }

    #[tokio::test(start_paused = true)]
    async fn events_and_store_carry_the_account() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new().get(&path(R1), snap(R1, "succeeded", prefill()));
        poller.track(R1, THREAD, ACCOUNT);
        assert_eq!(poller.tracked_account(R1), Some(ACCOUNT));
        assert_eq!(poller.tracked_account(R2), None);
        drive(&poller, &api, 3).await;
        let e = events.lock().expect("lock")[0].clone();
        assert_eq!(e.account_id, ACCOUNT);
        assert_eq!(
            serde_json::to_value(&e).expect("json")["accountId"],
            json!(ACCOUNT)
        );
        assert_eq!(poller.store().get(R1).expect("stored").account_id, ACCOUNT);
    }

    #[tokio::test(start_paused = true)]
    async fn switching_account_or_leaving_connected_clears_polls_and_store() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        poller.observe_session(&connected(ACCOUNT));
        let api = OmniFake::new()
            .get(&path(R1), snap(R1, "succeeded", prefill()))
            .get(&path(R2), snap(R2, "running", thinking()));
        poller.track(R1, THREAD, ACCOUNT);
        drive(&poller, &api, 3).await;
        poller.track(R2, THREAD, ACCOUNT);
        assert!(poller.store().get(R1).is_some());

        // Same account again (e.g. an unrelated session event): nothing is dropped.
        poller.observe_session(&connected(ACCOUNT));
        assert_eq!(poller.active_ids(), vec![R2.to_string()]);

        poller.observe_session(&connected(22070));
        assert!(poller.active_ids().is_empty(), "active polls dropped");
        assert!(poller.store().is_empty(), "stored parts dropped");
        let before = events.lock().expect("lock").len();
        advance(Duration::from_secs(30)).await;
        poller.poll_due(&api).await.expect("ok");
        assert_eq!(
            events.lock().expect("lock").len(),
            before,
            "nothing emitted after"
        );

        for state in [
            SessionState::NoKey,
            SessionState::Locked,
            SessionState::Expired,
            SessionState::NeedsPassphrase,
        ] {
            poller.observe_session(&connected(ACCOUNT));
            poller.track(R1, THREAD, ACCOUNT);
            poller.store().insert(
                R1,
                StoredResponse {
                    account_id: ACCOUNT,
                    thread_id: THREAD.into(),
                    parts: vec![],
                },
            );
            poller.observe_session(&state);
            assert!(poller.active_ids().is_empty(), "{state:?}");
            assert!(poller.store().is_empty(), "{state:?}");
        }

        // A pasted key clears explicitly.
        poller.track(R1, THREAD, ACCOUNT);
        poller.clear();
        assert!(poller.active_ids().is_empty() && poller.store().is_empty());
    }

    /// A ClearStreet fake that clears the poller while a poll is in flight.
    struct ClearingApi {
        inner: OmniFake,
        poller: std::sync::OnceLock<Arc<OmniPoller>>,
    }

    #[async_trait::async_trait]
    impl ClearStreetApi for ClearingApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<crate::clearstreet::envelope::Envelope<Value>, AppError> {
            if let Some(p) = self.poller.get() {
                p.clear();
            }
            self.inner.get_json(path, query).await
        }

        async fn send_json(
            &self,
            method: reqwest::Method,
            path: &str,
            body: Option<Value>,
            guard: Option<&crate::safety::TradingGuard<'_>>,
            timeout: Duration,
        ) -> Result<crate::clearstreet::envelope::Envelope<Value>, AppError> {
            self.inner
                .send_json(method, path, body, guard, timeout)
                .await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn a_poll_in_flight_during_a_clear_is_discarded() {
        let (emit, events) = recorder();
        let poller = Arc::new(OmniPoller::new(emit));
        let api = ClearingApi {
            inner: OmniFake::new().get(&path(R1), snap(R1, "running", prefill())),
            poller: std::sync::OnceLock::new(),
        };
        assert!(api.poller.set(poller.clone()).is_ok());
        poller.track(R1, THREAD, ACCOUNT);
        advance(FIRST_DELAY).await;
        poller.poll_due(&api).await.expect("ok");
        assert!(events.lock().expect("lock").is_empty(), "nothing emitted");
        assert!(poller.store().is_empty(), "nothing stored");
        assert!(poller.active_ids().is_empty(), "not re-tracked");
    }

    /// Records what `tracked_account` answers while a poll is in flight.
    struct ProbingApi {
        inner: OmniFake,
        poller: std::sync::OnceLock<Arc<OmniPoller>>,
        seen: Mutex<Vec<(String, Option<i64>)>>,
    }

    #[async_trait::async_trait]
    impl ClearStreetApi for ProbingApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<crate::clearstreet::envelope::Envelope<Value>, AppError> {
            if let Some(p) = self.poller.get() {
                for id in [R1, R2] {
                    self.seen
                        .lock()
                        .expect("lock")
                        .push((format!("{path}:{id}"), p.tracked_account(id)));
                }
            }
            self.inner.get_json(path, query).await
        }

        async fn send_json(
            &self,
            method: reqwest::Method,
            path: &str,
            body: Option<Value>,
            guard: Option<&crate::safety::TradingGuard<'_>>,
            timeout: Duration,
        ) -> Result<crate::clearstreet::envelope::Envelope<Value>, AppError> {
            self.inner
                .send_json(method, path, body, guard, timeout)
                .await
        }
    }

    #[tokio::test(start_paused = true)]
    async fn tracked_account_sees_in_flight_continuations_and_finished_responses() {
        let poller = Arc::new(OmniPoller::new(recorder().0));
        let api = ProbingApi {
            inner: OmniFake::new()
                .get(
                    &path(R1),
                    json!({ "id": R1, "thread_id": THREAD, "status": "steered",
                            "continued_in_response_id": R2, "content": { "parts": [] } }),
                )
                .get(&path(R2), snap(R2, "succeeded", prefill())),
            poller: std::sync::OnceLock::new(),
            seen: Mutex::new(vec![]),
        };
        assert!(api.poller.set(poller.clone()).is_ok());
        poller.track(R1, THREAD, ACCOUNT);
        advance(FIRST_DELAY).await;
        poller.poll_due(&api).await.expect("ok");
        let seen = api.seen.lock().expect("lock").clone();
        // While R1's poll is in flight it is out of `active` but still known.
        assert_eq!(seen[0], (format!("{}:{R1}", path(R1)), Some(ACCOUNT)));
        // While R2's (the continuation's) poll is in flight it is known too.
        assert_eq!(seen[3], (format!("{}:{R2}", path(R2)), Some(ACCOUNT)));
        // Finished: known from the store.
        assert!(poller.active_ids().is_empty());
        assert_eq!(poller.tracked_account(R2), Some(ACCOUNT));
        assert_eq!(poller.tracked_account(R1), Some(ACCOUNT));
        poller.clear();
        assert_eq!(poller.tracked_account(R2), None);
    }

    #[tokio::test(start_paused = true)]
    async fn no_give_up_event_after_a_clear() {
        let (emit, events) = recorder();
        let poller = OmniPoller::new(emit);
        let api = OmniFake::new().get(&path(R1), snap(R1, "running", thinking()));
        poller.track(R1, THREAD, ACCOUNT);
        advance(FIRST_DELAY).await;
        poller.poll_due(&api).await.expect("ok");
        let before = events.lock().expect("lock").len();
        advance(MAX_LIFETIME).await;
        poller.clear();
        poller.poll_due(&api).await.expect("ok");
        assert_eq!(
            events.lock().expect("lock").len(),
            before,
            "no timeout event"
        );
    }

    #[test]
    fn a_track_for_the_new_account_survives_its_own_session_event() {
        let poller = OmniPoller::new(recorder().0);
        poller.observe_session(&connected(ACCOUNT));
        poller.track(R1, THREAD, ACCOUNT);
        poller.observe_session(&connected(22070));
        assert!(poller.active_ids().is_empty());
        poller.track(R2, THREAD, 22070);
        // Repeated events for the now-selected account never clear its polls.
        poller.observe_session(&connected(22070));
        assert_eq!(poller.active_ids(), vec![R2.to_string()]);
        assert_eq!(poller.tracked_account(R2), Some(22070));
    }
}
