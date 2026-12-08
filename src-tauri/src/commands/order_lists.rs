//! `list_orders` (docs/IPC.md § `commands/orders.rs`), the read-only order list command
//! of task P3-08. Kept apart from the order-changing commands (`validate_order`,
//! `preview_batch`, `submit_batch`, …) so this file never reaches `safety/`; it only reads.
//! The service lives in `pollers::orders` and is shared with the orders poller.
//!
//! TODO(P3-07): include local UNKNOWN rows from SQLite with `status: 'UNKNOWN'` once
//! reconciliation defines how they render as orders.

use chrono::Utc;
use serde::Deserialize;
use tauri::State;

use crate::error::AppError;
use crate::pollers::orders::{OrderListStatus, OrderPage, fetch_orders_page};
use crate::state::AppState;

/// `filter` argument of `list_orders` (IPC.md).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderListFilter {
    #[serde(default)]
    pub status: Option<String>,
    #[serde(default)]
    pub page_token: Option<String>,
}

#[tauri::command]
pub async fn list_orders(
    filter: Option<OrderListFilter>,
    state: State<'_, AppState>,
) -> Result<OrderPage, AppError> {
    let filter = filter.unwrap_or_default();
    let status = OrderListStatus::parse(filter.status.as_deref())?;
    let account_id = state
        .session
        .selected_account_id()
        .ok_or_else(AppError::not_connected)?;
    fetch_orders_page(
        state.api.as_ref(),
        account_id,
        status,
        filter.page_token,
        Utc::now(),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_deserialises_camel_case_and_defaults() {
        let f: OrderListFilter =
            serde_json::from_value(serde_json::json!({"status": "open", "pageToken": "abc"}))
                .expect("filter");
        assert_eq!(f.status.as_deref(), Some("open"));
        assert_eq!(f.page_token.as_deref(), Some("abc"));
        let empty: OrderListFilter = serde_json::from_value(serde_json::json!({})).expect("f");
        assert!(empty.status.is_none() && empty.page_token.is_none());
    }
}
