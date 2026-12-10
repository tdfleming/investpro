//! `commands/accounts.rs` group (docs/IPC.md): accounts, balances, positions, portfolio
//! history and executions for the selected account. Every command is a thin wrapper over a
//! service function below that tests call with a fake `ClearStreetApi`.

use std::collections::BTreeMap;

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc, Weekday};
use serde::Serialize;
use tauri::State;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{
    Account, AccountBalances, Execution, PortfolioHistoryResponse, PortfolioHistorySegment,
    Position,
};
use crate::clearstreet::pagination::fetch_all;
use crate::error::AppError;
use crate::exposure::{self, Exposure};
use crate::state::AppState;

/// Largest page the spec allows for accounts, positions and executions.
pub const MAX_PAGE_SIZE: u32 = 1000;

/// Page size for one `get_executions` page (the UI pages through fills).
pub const EXECUTIONS_PAGE_SIZE: u32 = 100;

/// Return type of `get_executions` (docs/IPC.md).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionPage {
    pub items: Vec<Execution>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_page_token: Option<String>,
}

/// `range` argument of `get_portfolio_history`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HistoryRange {
    OneDay,
    OneWeek,
    OneMonth,
    YearToDate,
}

impl HistoryRange {
    /// Parses the IPC value (`'1D' | '1W' | '1M' | 'YTD'`); anything else is a
    /// `validation` error on the `range` field.
    pub fn parse(value: &str) -> Result<Self, AppError> {
        match value {
            "1D" => Ok(Self::OneDay),
            "1W" => Ok(Self::OneWeek),
            "1M" => Ok(Self::OneMonth),
            "YTD" => Ok(Self::YearToDate),
            _ => {
                let mut details = BTreeMap::new();
                details.insert("range".to_string(), "Choose 1D, 1W, 1M or YTD.".to_string());
                Err(AppError::validation(details))
            }
        }
    }

    /// First day of the range, given today's date in New York.
    pub fn start_date(self, today: NaiveDate) -> NaiveDate {
        match self {
            Self::OneDay => today,
            Self::OneWeek => today - Duration::days(7),
            Self::OneMonth => today
                .checked_sub_months(chrono::Months::new(1))
                .unwrap_or(today - Duration::days(30)),
            Self::YearToDate => NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today),
        }
    }
}

/// The `n`-th `weekday` of `month` (1-based), as a date.
fn nth_weekday(year: i32, month: u32, weekday: Weekday, n: u8) -> Option<NaiveDate> {
    NaiveDate::from_weekday_of_month_opt(year, month, weekday, n)
}

/// Today's date in America/New_York. Uses the US DST rule (second Sunday of March 2:00
/// local to first Sunday of November 2:00 local) so no time-zone database is needed.
pub fn new_york_date(now: DateTime<Utc>) -> NaiveDate {
    new_york_local(now).date()
}

/// Local wall-clock date and time in America/New_York, by the same US DST rule as
/// [`new_york_date`] (in force since 2007; no time-zone database needed).
pub fn new_york_local(now: DateTime<Utc>) -> NaiveDateTime {
    let year = now.year();
    // 2:00 EST = 07:00 UTC (DST start); 2:00 EDT = 06:00 UTC (DST end).
    let at_utc = |d: Option<NaiveDate>, hour: u32| -> Option<DateTime<Utc>> {
        d.and_then(|d| d.and_hms_opt(hour, 0, 0))
            .map(|dt: NaiveDateTime| Utc.from_utc_datetime(&dt))
    };
    let dst_start = at_utc(nth_weekday(year, 3, Weekday::Sun, 2), 7);
    let dst_end = at_utc(nth_weekday(year, 11, Weekday::Sun, 1), 6);
    let in_dst = matches!((dst_start, dst_end), (Some(s), Some(e)) if now >= s && now < e);
    let offset_hours = if in_dst { 4 } else { 5 };
    (now - Duration::hours(offset_hours)).naive_utc()
}

fn selected_account(state: &AppState) -> Result<i64, AppError> {
    state
        .session
        .selected_account_id()
        .ok_or_else(AppError::not_connected)
}

/// `GET /v1/accounts`, all pages.
pub async fn fetch_accounts(api: &dyn ClearStreetApi) -> Result<Vec<Account>, AppError> {
    fetch_all(api, "/v1/accounts", &[], MAX_PAGE_SIZE).await
}

/// `GET /v1/accounts/{id}/balances`.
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

/// `GET /v1/accounts/{id}/positions`, all pages.
pub async fn fetch_positions(
    api: &dyn ClearStreetApi,
    account_id: i64,
) -> Result<Vec<Position>, AppError> {
    fetch_all(
        api,
        &format!("/v1/accounts/{account_id}/positions"),
        &[],
        MAX_PAGE_SIZE,
    )
    .await
}

/// `GET /v1/accounts/{id}/portfolio-history?start_date=…` (end date defaults to today in
/// New York on the server).
pub async fn fetch_portfolio_history(
    api: &dyn ClearStreetApi,
    account_id: i64,
    range: HistoryRange,
    today: NaiveDate,
) -> Result<Vec<PortfolioHistorySegment>, AppError> {
    let start = range.start_date(today);
    let query = [
        ("start_date", start.format("%Y-%m-%d").to_string()),
        ("end_date", today.format("%Y-%m-%d").to_string()),
    ];
    let env = api
        .get_json(
            &format!("/v1/accounts/{account_id}/portfolio-history"),
            &query,
        )
        .await?;
    let history: PortfolioHistoryResponse = serde_json::from_value(env.data.unwrap_or_default())?;
    Ok(history.segments)
}

/// One page of `GET /v1/accounts/{id}/executions`.
pub async fn fetch_executions(
    api: &dyn ClearStreetApi,
    account_id: i64,
    page_token: Option<String>,
) -> Result<ExecutionPage, AppError> {
    let query = match page_token.filter(|t| !t.is_empty()) {
        Some(t) => vec![("page_token", t)],
        None => vec![("page_size", EXECUTIONS_PAGE_SIZE.to_string())],
    };
    let env = api
        .get_json(&format!("/v1/accounts/{account_id}/executions"), &query)
        .await?;
    let items: Vec<Execution> = match env.data {
        Some(data) if !data.is_null() => serde_json::from_value(data)?,
        _ => vec![],
    };
    Ok(ExecutionPage {
        items,
        next_page_token: env.metadata.next_page_token.filter(|t| !t.is_empty()),
    })
}

#[tauri::command]
pub async fn list_accounts(state: State<'_, AppState>) -> Result<Vec<Account>, AppError> {
    selected_account(&state)?;
    fetch_accounts(state.api.as_ref()).await
}

#[tauri::command]
pub async fn get_balances(state: State<'_, AppState>) -> Result<AccountBalances, AppError> {
    let account_id = selected_account(&state)?;
    fetch_balances(state.api.as_ref(), account_id).await
}

#[tauri::command]
pub async fn get_positions(state: State<'_, AppState>) -> Result<Vec<Position>, AppError> {
    let account_id = selected_account(&state)?;
    fetch_positions(state.api.as_ref(), account_id).await
}

/// `compute_exposure` (P8-06): long / short / gross / net exposure of the positions the UI
/// already holds (from `get_positions` / `position-update`). No API call.
#[tauri::command]
pub async fn compute_exposure(positions: Vec<Position>) -> Result<Exposure, AppError> {
    Ok(exposure::compute(&positions))
}

#[tauri::command]
pub async fn get_portfolio_history(
    range: String,
    state: State<'_, AppState>,
) -> Result<Vec<PortfolioHistorySegment>, AppError> {
    let range = HistoryRange::parse(&range)?;
    let account_id = selected_account(&state)?;
    fetch_portfolio_history(
        state.api.as_ref(),
        account_id,
        range,
        new_york_date(Utc::now()),
    )
    .await
}

#[tauri::command]
pub async fn get_executions(
    page_token: Option<String>,
    state: State<'_, AppState>,
) -> Result<ExecutionPage, AppError> {
    let account_id = selected_account(&state)?;
    fetch_executions(state.api.as_ref(), account_id, page_token).await
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;
    use std::time::Duration as StdDuration;

    use async_trait::async_trait;
    use reqwest::Method;
    use rust_decimal::Decimal;
    use serde_json::{Value, json};

    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::clearstreet::models::common::MarginType;
    use crate::error::ErrorKind;
    use crate::safety::TradingGuard;

    pub(crate) fn fixture(file: &str, example: &str) -> Value {
        let path = format!("{}/tests/fixtures/{file}.json", env!("CARGO_MANIFEST_DIR"));
        let text = std::fs::read_to_string(&path).expect("fixture file");
        let all: Value = serde_json::from_str(&text).expect("fixture json");
        all[example]["data"].clone()
    }

    type Call = (String, Vec<(String, String)>);

    /// Answers GETs by path from a fixed table; records every (path, query) call.
    pub(crate) struct RoutedApi {
        pub routes: Vec<(String, Value, Option<String>)>,
        pub calls: Mutex<Vec<Call>>,
    }

    impl RoutedApi {
        pub fn new(routes: Vec<(&str, Value)>) -> Self {
            Self {
                routes: routes
                    .into_iter()
                    .map(|(p, v)| (p.to_string(), v, None))
                    .collect(),
                calls: Mutex::new(vec![]),
            }
        }
    }

    #[async_trait]
    impl ClearStreetApi for RoutedApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            self.calls.lock().expect("lock").push((
                path.to_string(),
                query
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.clone()))
                    .collect(),
            ));
            let (_, data, next) = self
                .routes
                .iter()
                .find(|(p, _, _)| p == path)
                .unwrap_or_else(|| panic!("unexpected GET {path}"));
            Ok(Envelope {
                data: Some(data.clone()),
                error: None,
                metadata: ResponseMetadata {
                    next_page_token: next.clone(),
                    ..Default::default()
                },
                http_status: 200,
            })
        }

        async fn send_json(
            &self,
            _: Method,
            _: &str,
            _: Option<Value>,
            _: Option<&TradingGuard<'_>>,
            _: StdDuration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!("accounts commands never send")
        }
    }

    #[tokio::test]
    async fn fetch_balances_requests_selected_account_and_parses() {
        let api = RoutedApi::new(vec![(
            "/v1/accounts/19816/balances",
            fixture("balances", "MarginAccountBalances"),
        )]);
        let balances = fetch_balances(&api, 19816).await.expect("balances");
        assert_eq!(balances.account_id, 19816);
        assert_eq!(balances.margin_type, MarginType::RegT);
        assert_eq!(balances.equity, Decimal::new(10000000, 2));
        assert!(api.calls.lock().expect("lock")[0].1.is_empty());
    }

    #[tokio::test]
    async fn fetch_accounts_and_positions_use_full_page_size() {
        let accounts = fixture("accounts", "ActiveAndInactiveAccounts");
        let positions = fixture("positions", "LongAndShortPositions");
        let api = RoutedApi::new(vec![
            ("/v1/accounts", accounts),
            ("/v1/accounts/19816/positions", positions),
        ]);
        let accounts = fetch_accounts(&api).await.expect("accounts");
        assert!(!accounts.is_empty());
        let positions = fetch_positions(&api, 19816).await.expect("positions");
        assert!(!positions.is_empty());
        let calls = api.calls.lock().expect("lock");
        assert!(
            calls
                .iter()
                .all(|(_, q)| q.contains(&("page_size".into(), "1000".into())))
        );
    }

    #[tokio::test]
    async fn portfolio_history_sends_range_dates() {
        let api = RoutedApi::new(vec![(
            "/v1/accounts/19816/portfolio-history",
            fixture("portfolio_history", "PortfolioHistoryWithItems"),
        )]);
        let today = NaiveDate::from_ymd_opt(2026, 4, 15).expect("date");
        let segments = fetch_portfolio_history(&api, 19816, HistoryRange::OneWeek, today)
            .await
            .expect("history");
        assert_eq!(segments.len(), 1);
        assert_eq!(segments[0].sod_equity, Decimal::new(10000000, 2));
        let calls = api.calls.lock().expect("lock");
        assert_eq!(
            calls[0].1,
            vec![
                ("start_date".to_string(), "2026-04-08".to_string()),
                ("end_date".to_string(), "2026-04-15".to_string()),
            ]
        );
    }

    #[test]
    fn history_range_parses_and_computes_start_dates() {
        let today = NaiveDate::from_ymd_opt(2026, 3, 31).expect("date");
        let d = |s: &str| HistoryRange::parse(s).expect("valid").start_date(today);
        assert_eq!(d("1D"), today);
        assert_eq!(d("1W"), NaiveDate::from_ymd_opt(2026, 3, 24).expect("date"));
        // Month subtraction clamps to the last day of February.
        assert_eq!(d("1M"), NaiveDate::from_ymd_opt(2026, 2, 28).expect("date"));
        assert_eq!(d("YTD"), NaiveDate::from_ymd_opt(2026, 1, 1).expect("date"));

        let err = HistoryRange::parse("5Y").expect_err("invalid");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert!(err.details.expect("details").contains_key("range"));
    }

    #[test]
    fn new_york_date_handles_dst_and_midnight() {
        let utc = |s: &str| {
            DateTime::parse_from_rfc3339(s)
                .expect("ts")
                .with_timezone(&Utc)
        };
        let date = |y, m, d| NaiveDate::from_ymd_opt(y, m, d).expect("date");
        // Winter (EST, UTC-5): 03:00 UTC is still the previous evening in New York.
        assert_eq!(new_york_date(utc("2026-01-10T03:00:00Z")), date(2026, 1, 9));
        assert_eq!(
            new_york_date(utc("2026-01-10T05:00:00Z")),
            date(2026, 1, 10)
        );
        // Summer (EDT, UTC-4): 04:30 UTC is 00:30 in New York.
        assert_eq!(
            new_york_date(utc("2026-07-01T03:59:00Z")),
            date(2026, 6, 30)
        );
        assert_eq!(new_york_date(utc("2026-07-01T04:30:00Z")), date(2026, 7, 1));
        // DST starts 2026-03-08 07:00 UTC; ends 2026-11-01 06:00 UTC.
        assert_eq!(new_york_date(utc("2026-03-09T04:30:00Z")), date(2026, 3, 9));
        assert_eq!(
            new_york_date(utc("2026-11-02T04:30:00Z")),
            date(2026, 11, 1)
        );
    }

    #[tokio::test]
    async fn executions_page_passes_token_and_returns_next() {
        let mut api = RoutedApi::new(vec![(
            "/v1/accounts/19816/executions",
            fixture("executions", "ListOfExecutions"),
        )]);
        api.routes[0].2 = Some("next-1".into());

        let first = fetch_executions(&api, 19816, None).await.expect("page");
        assert_eq!(first.items.len(), 1);
        assert_eq!(first.next_page_token.as_deref(), Some("next-1"));

        let _ = fetch_executions(&api, 19816, Some("next-1".into()))
            .await
            .expect("page 2");
        let calls = api.calls.lock().expect("lock");
        assert_eq!(calls[0].1, vec![("page_size".into(), "100".into())]);
        assert_eq!(calls[1].1, vec![("page_token".into(), "next-1".into())]);

        let v = serde_json::to_value(&first).expect("ser");
        assert_eq!(v["nextPageToken"], json!("next-1"));
        assert_eq!(
            v["items"][0]["order_id"],
            json!("01928b4d-c000-7000-8000-000000000001")
        );
    }
}
