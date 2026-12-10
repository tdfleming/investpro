//! The **only** code that sends order-changing requests (SAFETY.md S-1, CLAUDE.md rule 4).
//!
//! This module is private to `safety` (`mod trading;`), so nothing outside `safety` can
//! even name these functions, and it is the only creator of a [`TradingGuard`], without
//! which the HTTP client refuses order mutations. Callers here must already have passed
//! the gate (live trading on, valid token, native dialog confirmed).
//!
//! Nothing here retries (S-12): a timeout or dropped connection comes back as an error
//! and the caller treats the outcome as unknown (SAFETY.md §5).
//!
//! Every send here also holds an [`InFlight`] marker while its request is out, so the
//! updater (P7-01) can refuse to restart the app mid-request ([`in_flight`]). Counting
//! changes nothing about what is sent or when.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use reqwest::Method;
use serde_json::Value;

use super::{Precheck, TradingGuard};
use crate::clearstreet::{ClearStreetApi, Envelope};
use crate::error::AppError;

/// Order-changing requests currently being sent (from before the client's prechecks until
/// the response or error is back). Process-wide: the app has one HTTP client.
static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);

/// Counts one order-changing request as in flight until dropped (also when the send
/// errors or its future is cancelled).
struct InFlight;

impl InFlight {
    fn begin() -> Self {
        IN_FLIGHT.fetch_add(1, Ordering::SeqCst);
        InFlight
    }
}

impl Drop for InFlight {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

/// How many order submits / replaces / cancels / instructions are being sent right now.
/// Read-only; used by the updater's install guard (`crate::updater`).
pub(super) fn in_flight() -> usize {
    IN_FLIGHT.load(Ordering::SeqCst)
}

/// SAFETY.md §4 step 6: `POST …/orders` timeout. Never retried.
pub const SUBMIT_TIMEOUT: Duration = Duration::from_secs(15);

/// `POST /v1/accounts/{account_id}/orders` with exactly `orders` (a JSON array built at
/// preview time, S-5). One attempt only. `precheck` runs in the client right before the
/// request leaves the app (live trading still on, same account); if it fails nothing is
/// sent.
pub(super) async fn submit_orders(
    api: &dyn ClearStreetApi,
    account_id: i64,
    orders: Value,
    precheck: &Precheck<'_>,
) -> Result<Envelope<Value>, AppError> {
    let _in_flight = InFlight::begin();
    let guard = TradingGuard::with_precheck(precheck);
    api.send_json(
        Method::POST,
        &format!("/v1/accounts/{account_id}/orders"),
        Some(orders),
        Some(&guard),
        SUBMIT_TIMEOUT,
    )
    .await
}

/// `PATCH …/orders/{id}` / `DELETE …/orders[/{id}]` timeout (SAFETY.md S-12). Never
/// retried: a timeout is an unknown outcome and the caller re-reads the order (§5).
pub const CANCEL_REPLACE_TIMEOUT: Duration = Duration::from_secs(15);

/// `PATCH /v1/accounts/{account_id}/orders/{order_id}` with exactly `body` (stored at
/// `preview_replace` time). One attempt only. `precheck` runs in the client right before
/// the request leaves the app (live trading still on, same account); if it fails nothing
/// is sent.
pub(super) async fn replace_order(
    api: &dyn ClearStreetApi,
    account_id: i64,
    order_id: &str,
    body: Value,
    precheck: &Precheck<'_>,
) -> Result<Envelope<Value>, AppError> {
    let _in_flight = InFlight::begin();
    let guard = TradingGuard::with_precheck(precheck);
    api.send_json(
        Method::PATCH,
        &format!("/v1/accounts/{account_id}/orders/{order_id}"),
        Some(body),
        Some(&guard),
        CANCEL_REPLACE_TIMEOUT,
    )
    .await
}

/// `DELETE /v1/accounts/{account_id}/orders/{order_id}`. One attempt only. `precheck`
/// (same account still selected; never live trading, S-2) runs right before sending.
pub(super) async fn cancel_order(
    api: &dyn ClearStreetApi,
    account_id: i64,
    order_id: &str,
    precheck: &Precheck<'_>,
) -> Result<Envelope<Value>, AppError> {
    let _in_flight = InFlight::begin();
    let guard = TradingGuard::with_precheck(precheck);
    api.send_json(
        Method::DELETE,
        &format!("/v1/accounts/{account_id}/orders/{order_id}"),
        None,
        Some(&guard),
        CANCEL_REPLACE_TIMEOUT,
    )
    .await
}

/// `DELETE /v1/accounts/{account_id}/orders` with no filters: every open order of the
/// account. One attempt only. `precheck` as for [`cancel_order`].
pub(super) async fn cancel_all_orders(
    api: &dyn ClearStreetApi,
    account_id: i64,
    precheck: &Precheck<'_>,
) -> Result<Envelope<Value>, AppError> {
    let _in_flight = InFlight::begin();
    let guard = TradingGuard::with_precheck(precheck);
    api.send_json(
        Method::DELETE,
        &format!("/v1/accounts/{account_id}/orders"),
        None,
        Some(&guard),
        CANCEL_REPLACE_TIMEOUT,
    )
    .await
}

/// `POST …/positions/instructions` timeout (SAFETY.md §5, S-12). Never retried: a timeout
/// is an unknown outcome and the caller looks the instruction up by its client ID.
pub const INSTRUCTION_TIMEOUT: Duration = Duration::from_secs(15);

/// `POST /v1/accounts/{account_id}/positions/instructions` with exactly `instructions` (a
/// JSON array, already stored in SQLite as `PENDING_SEND`). One attempt only. `precheck`
/// (live trading still on for the account, same account selected) runs in the client
/// right before the request leaves the app; if it fails nothing is sent. A 5xx whose body
/// carries the `data` rows comes back as `Ok` (see
/// [`ClearStreetApi::send_instruction_json`]).
pub(super) async fn submit_instructions(
    api: &dyn ClearStreetApi,
    account_id: i64,
    instructions: Value,
    precheck: &Precheck<'_>,
) -> Result<Envelope<Value>, AppError> {
    let _in_flight = InFlight::begin();
    let guard = TradingGuard::with_precheck(precheck);
    // The instruction-only send: a 5xx may carry our REJECTED row (spec), so its body is
    // read; order endpoints keep `send_json` (5xx → `Err`).
    api.send_instruction_json(
        &format!("/v1/accounts/{account_id}/positions/instructions"),
        Some(instructions),
        Some(&guard),
        INSTRUCTION_TIMEOUT,
    )
    .await
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use async_trait::async_trait;

    use super::*;

    /// Records [`in_flight`] as seen while the request is "on the wire", then fails it.
    #[derive(Default)]
    struct Recording {
        seen: Mutex<Vec<usize>>,
    }

    #[async_trait]
    impl ClearStreetApi for Recording {
        async fn get_json(
            &self,
            _path: &str,
            _query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            Err(AppError::internal("not used"))
        }

        async fn send_json(
            &self,
            _method: Method,
            _path: &str,
            _body: Option<Value>,
            _guard: Option<&TradingGuard<'_>>,
            _timeout: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            self.seen.lock().expect("lock").push(in_flight());
            Err(AppError::network("dropped"))
        }
    }

    #[tokio::test]
    async fn every_order_change_counts_as_in_flight_while_it_is_sent() {
        // The counter is process-wide and other tests may be sending at the same time, so
        // only "at least one, during the send" can be asserted here.
        let api = Recording::default();
        let ok: &Precheck<'_> = &|| Ok(());
        let _ = submit_orders(&api, 1, Value::Null, ok).await;
        let _ = replace_order(&api, 1, "o", Value::Null, ok).await;
        let _ = cancel_order(&api, 1, "o", ok).await;
        let _ = cancel_all_orders(&api, 1, ok).await;
        let _ = submit_instructions(&api, 1, Value::Null, ok).await;
        let seen = api.seen.lock().expect("lock").clone();
        assert_eq!(seen.len(), 5);
        assert!(seen.iter().all(|n| *n >= 1), "{seen:?}");
    }
}
