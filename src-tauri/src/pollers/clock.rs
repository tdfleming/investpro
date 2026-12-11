//! Market clock poller (docs/PLAN.md §11, docs/TASKS.md P1-02).
//!
//! Every 60 s polls `GET /v1/calendars/market-hours?market=us_equities`, emits the
//! `market-status` event, and updates `PollerHub::set_market_open` so all other pollers
//! adjust between open and closed intervals.

use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, Utc};
use serde::Serialize;

use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::calendar::{MarketHoursDetail, MarketSessionType, MarketType};
use crate::error::AppError;
use crate::pollers::{Intervals, PollFn, PollerHub, PollerKind};

/// Clock polling interval (open and closed are both 60 s per PLAN.md §11).
pub const CLOCK_INTERVAL: Duration = Duration::from_secs(60);

/// Payload of the `market-status` Tauri event (docs/IPC.md § Events).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarketStatusEvent {
    pub at: String,
    pub is_open: bool,
    pub session: Option<MarketSessionType>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next_change: Option<String>,
}

pub type MarketStatusEmitter = Arc<dyn Fn(&MarketStatusEvent) + Send + Sync>;

/// Fetches US equities market hours from `GET /v1/calendars/market-hours`.
pub async fn fetch_market_hours(api: &dyn ClearStreetApi) -> Result<MarketHoursDetail, AppError> {
    fetch_market_hours_on(api, None).await
}

/// Like [`fetch_market_hours`], for the New York `date` given (`date=YYYY-MM-DD`; the spec
/// defaults to today). Used by the daily closes recorder to skip weekends and holidays.
pub async fn fetch_market_hours_on(
    api: &dyn ClearStreetApi,
    date: Option<NaiveDate>,
) -> Result<MarketHoursDetail, AppError> {
    let mut query = vec![("market", "us_equities".to_string())];
    if let Some(d) = date {
        query.push(("date", d.format("%Y-%m-%d").to_string()));
    }
    let env = api.get_json("/v1/calendars/market-hours", &query).await?;
    market_hours_from_data(env.data.unwrap_or_default())
}

/// The US equities entry of a `GET /v1/calendars/market-hours` `data` (an object, or a
/// list of markets). Shared with the practice engine, which reads through `ReadOnlyApi`.
pub fn market_hours_from_data(raw: serde_json::Value) -> Result<MarketHoursDetail, AppError> {
    if raw.is_array() {
        let items: Vec<MarketHoursDetail> = serde_json::from_value(raw)?;
        let selected = items
            .iter()
            .find(|m| m.market == MarketType::UsEquities)
            .cloned()
            .or_else(|| items.into_iter().next())
            .ok_or_else(|| AppError::internal("Market hours response was empty."))?;
        Ok(selected)
    } else {
        Ok(serde_json::from_value(raw)?)
    }
}

/// Computes the next transition timestamp (close of current session, or next regular open).
fn next_change(detail: &MarketHoursDetail) -> Option<DateTime<Utc>> {
    let today = &detail.today_sessions;
    if detail.status.is_open {
        match detail.status.current_session {
            Some(MarketSessionType::Regular) => today.regular.as_ref().map(|s| s.close),
            Some(MarketSessionType::PreMarket) => today
                .pre_market
                .as_ref()
                .map(|s| s.close)
                .or_else(|| today.regular.as_ref().map(|s| s.open)),
            Some(MarketSessionType::AfterHours) => today.after_hours.as_ref().map(|s| s.close),
            Some(MarketSessionType::Overnight) => today
                .overnight
                .as_ref()
                .map(|s| s.close)
                .or_else(|| today.pre_market.as_ref().map(|s| s.open)),
            Some(MarketSessionType::Other) | None => None,
        }
    } else {
        if let Some(reg) = &today.regular
            && reg.open > detail.current_time
        {
            return Some(reg.open);
        }
        detail.next_sessions.regular.as_ref().map(|s| s.open)
    }
}

/// Converts a `MarketHoursDetail` into the compact `market-status` event payload.
pub fn to_status_event(detail: &MarketHoursDetail) -> MarketStatusEvent {
    let session = match detail.status.current_session {
        Some(MarketSessionType::Other) | None => None,
        other => other,
    };
    MarketStatusEvent {
        at: detail.current_time.to_rfc3339(),
        is_open: detail.status.is_open,
        session,
        next_change: next_change(detail).map(|t| t.to_rfc3339()),
    }
}

/// Registers the 60 s market clock poller on `hub`.
pub fn register_clock_poller(
    hub: Arc<PollerHub>,
    api: Arc<dyn ClearStreetApi>,
    emit: MarketStatusEmitter,
) {
    let poll_hub = hub.clone();
    let run_once: PollFn = Arc::new(move || {
        let api = api.clone();
        let hub = poll_hub.clone();
        let emit = emit.clone();
        Box::pin(async move {
            let detail = fetch_market_hours(api.as_ref()).await?;
            hub.set_market_open(detail.status.is_open);
            let event = to_status_event(&detail);
            emit(&event);
            Ok(())
        })
    });
    hub.register(
        PollerKind::Clock,
        Intervals::fixed(CLOCK_INTERVAL),
        run_once,
    );
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use async_trait::async_trait;
    use reqwest::Method;
    use serde_json::Value;

    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::safety::TradingGuard;

    struct FakeCalendarApi {
        responses: Mutex<Vec<Value>>,
        calls: AtomicUsize,
    }

    impl FakeCalendarApi {
        fn new(responses: Vec<Value>) -> Self {
            Self {
                responses: Mutex::new(responses),
                calls: AtomicUsize::new(0),
            }
        }
    }

    #[async_trait]
    impl ClearStreetApi for FakeCalendarApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            assert_eq!(path, "/v1/calendars/market-hours");
            assert_eq!(query, &[("market", "us_equities".to_string())]);
            let idx = self.calls.fetch_add(1, Ordering::SeqCst);
            let list = self.responses.lock().expect("lock");
            let data = list[idx.min(list.len() - 1)].clone();
            Ok(Envelope {
                data: Some(data),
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
            _: Option<&TradingGuard<'_>>,
            _: Duration,
        ) -> Result<Envelope<Value>, AppError> {
            unreachable!()
        }
    }

    fn fixture(name: &str) -> Value {
        let all: Value =
            serde_json::from_str(include_str!("../../tests/fixtures/market_hours.json"))
                .expect("fixture json");
        all[name]["data"].clone()
    }

    #[test]
    fn maps_regular_early_close_and_weekend_fixtures() {
        let regular: Vec<MarketHoursDetail> =
            serde_json::from_value(fixture("RegularTradingDay")).expect("parse");
        let ev = to_status_event(&regular[0]);
        assert!(ev.is_open);
        assert_eq!(ev.session, Some(MarketSessionType::Regular));
        assert_eq!(ev.next_change.as_deref(), Some("2025-10-15T20:00:00+00:00"));

        let early: Vec<MarketHoursDetail> =
            serde_json::from_value(fixture("EarlyClose")).expect("parse");
        let ev_early = to_status_event(&early[0]);
        assert!(ev_early.is_open);
        assert_eq!(
            ev_early.next_change.as_deref(),
            Some("2025-11-28T18:00:00+00:00")
        );

        let weekend: Vec<MarketHoursDetail> =
            serde_json::from_value(fixture("Weekend")).expect("parse");
        let ev_wknd = to_status_event(&weekend[0]);
        assert!(!ev_wknd.is_open);
        assert_eq!(ev_wknd.session, None);
        assert_eq!(
            ev_wknd.next_change.as_deref(),
            Some("2025-10-20T13:30:00+00:00")
        );
    }

    #[test]
    fn event_serialises_camel_case_matching_ipc_md() {
        let v = serde_json::to_value(MarketStatusEvent {
            at: "2025-10-15T18:30:45+00:00".into(),
            is_open: true,
            session: Some(MarketSessionType::PreMarket),
            next_change: Some("2025-10-15T13:30:00+00:00".into()),
        })
        .expect("ser");
        assert_eq!(
            v,
            serde_json::json!({
                "at": "2025-10-15T18:30:45+00:00",
                "isOpen": true,
                "session": "pre_market",
                "nextChange": "2025-10-15T13:30:00+00:00"
            })
        );
    }

    #[tokio::test(start_paused = true)]
    async fn polls_every_60s_emits_status_and_updates_hub_market_open() {
        let hub = Arc::new(PollerHub::new(Arc::new(|_| {})));
        let quotes_runs = Arc::new(AtomicUsize::new(0));
        let q = quotes_runs.clone();
        hub.register(
            PollerKind::Quotes,
            Intervals::new(Duration::from_secs(5), Duration::from_secs(60)),
            Arc::new(move || {
                let q = q.clone();
                Box::pin(async move {
                    q.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                })
            }),
        );

        let api = Arc::new(FakeCalendarApi::new(vec![
            fixture("RegularTradingDay"),
            fixture("Weekend"),
        ]));
        let events = Arc::new(Mutex::new(Vec::<MarketStatusEvent>::new()));
        let seen = events.clone();
        register_clock_poller(
            hub.clone(),
            api.clone(),
            Arc::new(move |ev| seen.lock().expect("lock").push(ev.clone())),
        );

        // First tick runs immediately -> market_open becomes true.
        tokio::task::yield_now().await;
        assert_eq!(api.calls.load(Ordering::SeqCst), 1);
        assert_eq!(events.lock().expect("lock").len(), 1);
        assert!(events.lock().expect("lock")[0].is_open);

        // Quotes poller now runs on its 5 s open interval (step by 5 s so each timer fires).
        let before_quotes = quotes_runs.load(Ordering::SeqCst);
        tokio::time::advance(Duration::from_secs(5)).await;
        tokio::task::yield_now().await;
        tokio::time::advance(Duration::from_secs(5)).await;
        tokio::task::yield_now().await;
        assert_eq!(
            quotes_runs.load(Ordering::SeqCst),
            before_quotes + 2,
            "quotes switched to 5 s open cadence"
        );

        // Advance remaining 50 s -> second clock poll at 60 s returns Weekend (closed).
        tokio::time::advance(Duration::from_secs(50)).await;
        tokio::task::yield_now().await;
        assert_eq!(api.calls.load(Ordering::SeqCst), 2);
        let seen = events.lock().expect("lock");
        assert_eq!(seen.len(), 2);
        assert!(!seen[1].is_open);
    }
}
