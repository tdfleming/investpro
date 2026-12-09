//! The **only** code that sends order-changing requests (SAFETY.md S-1, CLAUDE.md rule 4).
//!
//! This module is private to `safety` (`mod trading;`), so nothing outside `safety` can
//! even name these functions, and it is the only creator of a [`TradingGuard`], without
//! which the HTTP client refuses order mutations. Callers here must already have passed
//! the gate (live trading on, valid token, native dialog confirmed).
//!
//! Nothing here retries (S-12): a timeout or dropped connection comes back as an error
//! and the caller treats the outcome as unknown (SAFETY.md §5).

use std::time::Duration;

use reqwest::Method;
use serde_json::Value;

use super::{Precheck, TradingGuard};
use crate::clearstreet::{ClearStreetApi, Envelope};
use crate::error::AppError;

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
