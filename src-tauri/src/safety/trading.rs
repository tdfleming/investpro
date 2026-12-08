//! The **only** code that sends order-changing requests (SAFETY.md S-1, CLAUDE.md rule 4).
//!
//! This module is private to `safety` (`mod trading;`), so nothing outside `safety` can
//! even name these functions, and it is the only caller of [`TradingGuard::new`], without
//! which the HTTP client refuses order mutations. Callers here must already have passed
//! the gate (live trading on, valid token, native dialog confirmed).
//!
//! Nothing here retries (S-12): a timeout or dropped connection comes back as an error
//! and the caller treats the outcome as unknown (SAFETY.md §5).

use std::time::Duration;

use reqwest::Method;
use serde_json::Value;

use super::TradingGuard;
use crate::clearstreet::{ClearStreetApi, Envelope};
use crate::error::AppError;

/// SAFETY.md §4 step 6: `POST …/orders` timeout. Never retried.
pub const SUBMIT_TIMEOUT: Duration = Duration::from_secs(15);

/// `POST /v1/accounts/{account_id}/orders` with exactly `orders` (a JSON array built at
/// preview time, S-5). One attempt only.
pub(super) async fn submit_orders(
    api: &dyn ClearStreetApi,
    account_id: i64,
    orders: Value,
) -> Result<Envelope<Value>, AppError> {
    let guard = TradingGuard::new();
    api.send_json(
        Method::POST,
        &format!("/v1/accounts/{account_id}/orders"),
        Some(orders),
        Some(&guard),
        SUBMIT_TIMEOUT,
    )
    .await
}
