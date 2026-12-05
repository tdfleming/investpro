//! `commands/accounts.rs` group (docs/IPC.md). `get_balances` lands in P0-12 for the
//! initial Portfolio screen; the remaining account/portfolio commands arrive in P1-03.

use tauri::State;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::AccountBalances;
use crate::error::AppError;
use crate::state::AppState;

/// Service function behind `get_balances`, callable from tests with a fake API.
pub async fn fetch_balances(
    api: &dyn ClearStreetApi,
    account_id: i64,
) -> Result<AccountBalances, AppError> {
    let env = api
        .get_json(&format!("/v1/accounts/{account_id}/balances"), &[])
        .await?;
    let balances: AccountBalances = serde_json::from_value(env.data.unwrap_or_default())?;
    Ok(balances)
}

#[tauri::command]
pub async fn get_balances(state: State<'_, AppState>) -> Result<AccountBalances, AppError> {
    let account_id = state
        .session
        .selected_account_id()
        .ok_or_else(AppError::not_connected)?;
    fetch_balances(state.api.as_ref(), account_id).await
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use async_trait::async_trait;
    use reqwest::Method;
    use rust_decimal::Decimal;
    use serde_json::Value;

    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::clearstreet::models::common::MarginType;
    use crate::safety::TradingGuard;

    struct FakeBalancesApi {
        expected_path: &'static str,
        payload: Value,
    }

    #[async_trait]
    impl ClearStreetApi for FakeBalancesApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            assert_eq!(path, self.expected_path);
            assert!(query.is_empty());
            Ok(Envelope {
                data: Some(self.payload.clone()),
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
            _: Option<&TradingGuard>,
            _: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn fetch_balances_requests_selected_account_and_parses() {
        let fixtures: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/balances.json"))
                .expect("fixture json");
        let api = FakeBalancesApi {
            expected_path: "/v1/accounts/19816/balances",
            payload: fixtures["MarginAccountBalances"]["data"].clone(),
        };
        let balances = fetch_balances(&api, 19816).await.expect("balances");
        assert_eq!(balances.account_id, 19816);
        assert_eq!(balances.margin_type, MarginType::RegT);
        assert_eq!(balances.equity, Decimal::new(10000000, 2));
    }
}
