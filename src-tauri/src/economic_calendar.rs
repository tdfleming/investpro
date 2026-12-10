//! Economic calendar for the Markets screen (task P8-01): `get_economic_events` →
//! `GET /v1/calendars/economic-events`. Read-only, through the shared client (rate
//! limiter, GET retries, error mapping). Nothing here touches orders.

use std::collections::BTreeMap;

use chrono::{DateTime, Duration, SecondsFormat, Utc};
use serde::Deserialize;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::EconomicEvent;
use crate::error::AppError;
use crate::pollers::orders::new_york_midnight_utc;

/// Days after today (New York) the calendar covers by default.
pub const DEFAULT_DAYS: u32 = 7;
/// Longest window the UI may ask for (the API covers about 90 days forward).
pub const MAX_DAYS: u32 = 30;
/// Country filter sent to the API (US events only; also the API's default).
pub const COUNTRY: &str = "US";
/// One page is plenty for a few weeks of US events; anything beyond is dropped.
pub const PAGE_SIZE: usize = 500;

/// `get_economic_events` params (camelCase from TS). All optional.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EconomicEventsParams {
    /// Days after today to include (1–30, default 7).
    #[serde(default)]
    pub days: Option<u32>,
}

fn invalid(field: &str, message: &str) -> AppError {
    let mut details = BTreeMap::new();
    details.insert(field.to_string(), message.to_string());
    AppError::validation(details)
}

fn rfc3339(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// The `[from, to)` window: from 00:00 New York today to 00:00 New York on the day after
/// `today + days` (so today and the next `days` calendar days, DST-safe).
pub fn window(now: DateTime<Utc>, days: u32) -> (DateTime<Utc>, DateTime<Utc>) {
    let from = new_york_midnight_utc(now);
    // Noon of the target day always falls on that New York date, whatever the DST offset.
    let target_noon = from + Duration::days(i64::from(days) + 1) + Duration::hours(12);
    (from, new_york_midnight_utc(target_noon))
}

/// `GET /v1/calendars/economic-events?country=US&timestamp.gte&timestamp.lt&page_size`,
/// sorted by time (stable, so same-time events keep the API's order), at most
/// [`PAGE_SIZE`] events.
pub async fn fetch_economic_events(
    api: &dyn ClearStreetApi,
    params: &EconomicEventsParams,
    now: DateTime<Utc>,
) -> Result<Vec<EconomicEvent>, AppError> {
    let days = params.days.unwrap_or(DEFAULT_DAYS);
    if !(1..=MAX_DAYS).contains(&days) {
        return Err(invalid("days", "Choose between 1 and 30 days."));
    }
    let (from, to) = window(now, days);
    let query = [
        ("country", COUNTRY.to_string()),
        ("timestamp.gte", rfc3339(from)),
        ("timestamp.lt", rfc3339(to)),
        ("page_size", PAGE_SIZE.to_string()),
    ];
    let env = api
        .get_json("/v1/calendars/economic-events", &query)
        .await?;
    let mut events: Vec<EconomicEvent> = match env.data {
        Some(data) if !data.is_null() => serde_json::from_value(data)?,
        _ => vec![],
    };
    events.sort_by_key(|e| e.timestamp);
    events.truncate(PAGE_SIZE);
    Ok(events)
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;
    use serde_json::{Value, json};

    use super::*;
    use crate::clearstreet::models::EconomicEventImpact;
    use crate::error::ErrorKind;
    use crate::testing::fake_api::FakeApi;

    fn at(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s)
            .expect("valid time")
            .with_timezone(&Utc)
    }

    fn event(ts: &str, name: &str) -> Value {
        json!({
            "timestamp": ts, "name": name, "country": "US", "currency": "USD",
            "impact": "MEDIUM", "unit": "K", "actual": null, "estimate": "215",
            "previous": "-7", "change": null, "change_percentage": null
        })
    }

    fn query(api: &FakeApi) -> Vec<(String, String)> {
        let calls = api.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].path, "/v1/calendars/economic-events");
        assert_eq!(calls[0].method, reqwest::Method::GET);
        calls[0].query.clone()
    }

    #[tokio::test]
    async fn default_window_is_today_plus_seven_days_in_new_york() {
        let api = FakeApi::new();
        // 2026-12-10 15:00 UTC = 10:00 EST.
        fetch_economic_events(
            &api,
            &EconomicEventsParams::default(),
            at("2026-12-10T15:00:00Z"),
        )
        .await
        .expect("ok");
        assert_eq!(
            query(&api),
            vec![
                ("country".into(), "US".into()),
                ("timestamp.gte".into(), "2026-12-10T05:00:00Z".into()),
                ("timestamp.lt".into(), "2026-12-18T05:00:00Z".into()),
                ("page_size".into(), "500".into()),
            ]
        );
    }

    #[test]
    fn window_handles_late_evening_and_dst_change() {
        // 23:30 EDT on Oct 31 is already Nov 1 in UTC; DST ends Nov 1 2026.
        let (from, to) = window(at("2026-11-01T03:30:00Z"), 7);
        assert_eq!(from, Utc.with_ymd_and_hms(2026, 10, 31, 4, 0, 0).unwrap());
        // Nov 8 00:00 EST.
        assert_eq!(to, Utc.with_ymd_and_hms(2026, 11, 8, 5, 0, 0).unwrap());
        let (from, to) = window(at("2026-12-10T15:00:00Z"), 1);
        assert_eq!(to - from, Duration::days(2));
    }

    #[tokio::test]
    async fn custom_days_and_bad_days() {
        let api = FakeApi::new();
        let p = EconomicEventsParams { days: Some(30) };
        fetch_economic_events(&api, &p, at("2026-12-10T15:00:00Z"))
            .await
            .expect("ok");
        assert!(query(&api).contains(&("timestamp.lt".into(), "2027-01-10T05:00:00Z".into())));

        for bad in [0, 31, 365] {
            let api = FakeApi::new();
            let p = EconomicEventsParams { days: Some(bad) };
            let err = fetch_economic_events(&api, &p, at("2026-12-10T15:00:00Z"))
                .await
                .expect_err("invalid");
            assert_eq!(err.kind, ErrorKind::Validation);
            assert!(err.details.expect("details").contains_key("days"));
            assert!(api.calls().is_empty(), "no API call for days={bad}");
        }
    }

    #[tokio::test]
    async fn sorts_by_time_and_keeps_figures_as_sent() {
        let api = FakeApi::new().with_economic_events(vec![
            event("2026-12-12T15:00:00Z", "Later"),
            event("2026-12-11T13:30:00.000000000Z", "Nonfarm Payrolls"),
            event("2026-12-12T15:00:00Z", "Later, same time"),
        ]);
        let events = fetch_economic_events(
            &api,
            &EconomicEventsParams::default(),
            at("2026-12-10T15:00:00Z"),
        )
        .await
        .expect("ok");
        let names: Vec<&str> = events.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Nonfarm Payrolls", "Later", "Later, same time"]);
        assert_eq!(events[0].estimate.as_deref(), Some("215"));
        assert_eq!(events[0].previous.as_deref(), Some("-7"));
        assert_eq!(events[0].impact, Some(EconomicEventImpact::Medium));
        let out = serde_json::to_value(&events[0]).expect("serialises");
        assert_eq!(out["estimate"], "215");
        assert_eq!(out["unit"], "K");
    }

    #[tokio::test]
    async fn no_events_is_an_empty_list() {
        let api = FakeApi::new();
        let events = fetch_economic_events(
            &api,
            &EconomicEventsParams::default(),
            at("2026-12-10T15:00:00Z"),
        )
        .await
        .expect("ok");
        assert!(events.is_empty());
    }

    #[tokio::test]
    async fn api_errors_propagate() {
        let api = FakeApi::new().economic_events_error(AppError::server());
        let err = fetch_economic_events(
            &api,
            &EconomicEventsParams::default(),
            at("2026-12-10T15:00:00Z"),
        )
        .await
        .expect_err("fails");
        assert_eq!(err.kind, ErrorKind::Server);
    }

    #[tokio::test]
    async fn never_sends_anything() {
        let api = FakeApi::new().with_economic_events(vec![event("2026-12-11T13:30:00Z", "CPI")]);
        fetch_economic_events(&api, &EconomicEventsParams::default(), Utc::now())
            .await
            .expect("ok");
        assert!(
            api.calls()
                .iter()
                .all(|c| c.method == reqwest::Method::GET && !c.guarded)
        );
    }
}
