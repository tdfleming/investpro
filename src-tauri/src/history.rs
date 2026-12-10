//! Local daily closes recorder (TASKS.md N1-06; NOVICE_REDESIGN §8; DB_SCHEMA.md 0003).
//!
//! The API has no per-instrument price history, so the app records one close per
//! instrument per New York trading day from `GET /v1/market-data/snapshot` (never the
//! deprecated `daily-summary`, which has no close).
//!
//! - **When.** Once per trading day, after [`RECORD_FROM`] (16:15 America/New_York). The
//!   day a run is for (its *target day*) is today once it is a trading day and past 16:15,
//!   otherwise the previous trading day. A run is due while `kv`
//!   [`KV_LAST_RUN`] is older than the target day, so a missed day (app closed, not
//!   connected) is caught up at the next start. Weekends are skipped locally; holidays via
//!   `GET /v1/calendars/market-hours?date=…` (`status.day_type`), cached per date.
//! - **What.** Holdings of the selected account (stocks and funds; options and cash are
//!   left out), every watchlist item, and the extra ids from [`ExtraInstruments`]: the
//!   broad-fund ("core fund") ids that resolved, read from the `BroadFunds` cache
//!   ([`broad_fund_extra_ids`], no lookups of its own) and, as built N2-02, the practice
//!   holdings (`PaperEngine::position_ids`, added in `lib.rs`).
//!   One chunked snapshot read (≤ 100 ids per request).
//! - **How a snapshot becomes rows** ([`closes_from_snapshots`]):
//!   - `last_trade.price` is written for `session.ohlv_date` (`source = 'last_trade'`) only
//!     when the run happens on that New York date at or after 16:15. A catch-up run on a
//!     later day never writes a `last_trade` row (the last trade then belongs to another
//!     session).
//!   - `session.previous_close` back-fills the trading day before `ohlv_date`
//!     (`source = 'previous_close'`). The official close wins: `db::upsert_daily_closes`
//!     lets a `previous_close` row replace that day's `last_trade` row (an after-hours
//!     print recorded after 16:15 is corrected), never the reverse (user decision
//!     2026-12-10).
//!   - A snapshot without `ohlv_date` (an index) or with a price ≤ 0 adds nothing.
//! - **Failures.** If the calendar, a watchlist or the snapshot read fails, nothing is
//!   marked done and the next portfolio poll retries, at most once every [`RETRY_AFTER`].
//! - **Read-only.** Only GET requests (`get_json`); it never sends, changes or cancels an
//!   order or an instruction. Money is `Decimal` throughout.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, TimeDelta, Utc, Weekday};
use rust_decimal::Decimal;
use serde::Serialize;

use crate::alerts::is_uuid;
use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::calendar::DayType;
use crate::clearstreet::models::{MarketDataSnapshot, Position, SecurityType, WatchlistDetail};
use crate::commands::accounts::new_york_local;
use crate::commands::watchlists::{fetch_watchlist, fetch_watchlists};
use crate::db::{self, CloseSource, DailyClose, Db};
use crate::error::AppError;
use crate::learn::BroadFunds;
use crate::pollers::clock::fetch_market_hours_on;
use crate::pollers::quotes::fetch_snapshots;

/// Closes are recorded from this New York wall-clock time on a trading day.
pub const RECORD_FROM: NaiveTime = match NaiveTime::from_hms_opt(16, 15, 0) {
    Some(t) => t,
    None => panic!("16:15 is a valid time"),
};
/// `kv` key: the New York target day (YYYY-MM-DD) of the last finished run.
pub const KV_LAST_RUN: &str = "daily_closes_last_run";
/// Shortest wait between a failed run and the next try.
pub const RETRY_AFTER: TimeDelta = TimeDelta::minutes(5);
/// How far back the calendar is searched for a trading day (the longest US market
/// closure since 1933 is 4 weekdays).
const MAX_LOOKBACK_DAYS: i64 = 10;
/// `get_daily_closes` default and bounds for `days` (IPC.md).
pub const DEFAULT_DAYS: i64 = 30;
pub const MAX_DAYS: i64 = 400;

pub type Clock = Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>;
/// Instrument ids to record besides holdings and watchlists (core funds, practice
/// holdings). Non-UUID entries are ignored.
pub type ExtraInstruments = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// Extra ids = the broad-fund ("core fund") instrument ids that resolved, from the
/// [`BroadFunds`] cache only ([`BroadFunds::resolved_ids`]): it never starts a lookup of
/// its own, so it adds no API calls. Empty until something (plan health, the broad-fund
/// command) has resolved the list this run. `lib.rs` adds the practice holdings (N2-02).
pub fn broad_fund_extra_ids(funds: Arc<BroadFunds>) -> ExtraInstruments {
    Arc::new(move || funds.resolved_ids())
}

// ---------------------------------------------------------------------------------------
// Trading calendar
// ---------------------------------------------------------------------------------------

/// Whether a New York date is a trading day, cached per date (a date's calendar doesn't
/// change). Weekends need no request.
#[derive(Default)]
pub struct TradingCalendar {
    days: Mutex<HashMap<NaiveDate, bool>>,
}

impl TradingCalendar {
    fn lock(&self) -> MutexGuard<'_, HashMap<NaiveDate, bool>> {
        self.days.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Saturday and Sunday: no. Otherwise `GET /v1/calendars/market-hours?date=…`:
    /// `TRADING_DAY` and `EARLY_CLOSE` are, `HOLIDAY` and `WEEKEND` aren't; an unknown day
    /// type counts as a trading day when the date has a regular session.
    pub async fn is_trading_day(
        &self,
        api: &dyn ClearStreetApi,
        date: NaiveDate,
    ) -> Result<bool, AppError> {
        if matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            return Ok(false);
        }
        if let Some(known) = self.lock().get(&date) {
            return Ok(*known);
        }
        let detail = fetch_market_hours_on(api, Some(date)).await?;
        let trading = match detail.status.day_type {
            DayType::TradingDay | DayType::EarlyClose => true,
            DayType::Holiday | DayType::Weekend => false,
            DayType::Other => detail.today_sessions.regular.is_some(),
        };
        self.lock().insert(date, trading);
        Ok(trading)
    }

    /// The last trading day before `date`.
    pub async fn previous_trading_day(
        &self,
        api: &dyn ClearStreetApi,
        date: NaiveDate,
    ) -> Result<NaiveDate, AppError> {
        for back in 1..=MAX_LOOKBACK_DAYS {
            let d = date - Duration::days(back);
            if self.is_trading_day(api, d).await? {
                return Ok(d);
            }
        }
        Err(AppError::api(format!(
            "No trading day found in the {MAX_LOOKBACK_DAYS} days before {date}."
        )))
    }
}

/// The latest day a run at `now` can be for: today from 16:15 New York time, else
/// yesterday. Lets a poll skip the calendar when that day is already done.
pub fn latest_possible_day(now: DateTime<Utc>) -> NaiveDate {
    let local = new_york_local(now);
    if local.time() >= RECORD_FROM {
        local.date()
    } else {
        local.date() - Duration::days(1)
    }
}

/// The trading day a run at `now` records: today if it is a trading day and it is 16:15
/// or later in New York, else the previous trading day.
pub async fn target_day(
    api: &dyn ClearStreetApi,
    calendar: &TradingCalendar,
    now: DateTime<Utc>,
) -> Result<NaiveDate, AppError> {
    let local = new_york_local(now);
    let today = local.date();
    if local.time() >= RECORD_FROM && calendar.is_trading_day(api, today).await? {
        Ok(today)
    } else {
        calendar.previous_trading_day(api, today).await
    }
}

// ---------------------------------------------------------------------------------------
// Instruments and rows
// ---------------------------------------------------------------------------------------

/// Stocks and funds only: options expire, cash and index levels have no close to keep.
fn wanted_type(t: SecurityType) -> bool {
    matches!(t, SecurityType::CommonStock | SecurityType::Other)
}

/// The ids to record, de-duplicated and sorted: held stocks/funds (non-zero quantity),
/// watchlist items, then `extra`. Only UUIDs (the snapshot endpoint's id form).
pub fn instrument_ids(
    positions: &[Position],
    watchlists: &[WatchlistDetail],
    extra: &[String],
) -> Vec<String> {
    let held = positions
        .iter()
        .filter(|p| !p.quantity.is_zero() && wanted_type(p.instrument_type))
        .map(|p| p.instrument_id.as_str());
    let watched = watchlists
        .iter()
        .flat_map(|w| w.items.iter())
        .filter_map(|item| item.instrument.as_ref())
        .filter(|i| i.instrument_type.is_none_or(wanted_type))
        .map(|i| i.id.as_str());
    held.chain(watched)
        .chain(extra.iter().map(String::as_str))
        .filter(|id| is_uuid(id))
        .map(str::to_string)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// The rows a set of snapshots gives at `now` (rules in the module docs). The trading day
/// before each distinct `ohlv_date` comes from `calendar`.
pub async fn closes_from_snapshots(
    api: &dyn ClearStreetApi,
    calendar: &TradingCalendar,
    snapshots: &[MarketDataSnapshot],
    now: DateTime<Utc>,
) -> Result<Vec<DailyClose>, AppError> {
    let local = new_york_local(now);
    let after_close = local.time() >= RECORD_FROM;
    let mut previous: BTreeMap<NaiveDate, NaiveDate> = BTreeMap::new();
    let mut rows = Vec::new();
    for s in snapshots {
        let Some(ohlv_date) = s.session.ohlv_date else {
            continue;
        };
        if !is_uuid(&s.instrument_id) {
            continue;
        }
        let row = |date: NaiveDate, close: Decimal, source: CloseSource| DailyClose {
            instrument_id: s.instrument_id.clone(),
            date,
            close,
            source,
            recorded_at: now,
        };
        if after_close
            && local.date() == ohlv_date
            && let Some(trade) = &s.last_trade
            && trade.price > Decimal::ZERO
        {
            rows.push(row(ohlv_date, trade.price, CloseSource::LastTrade));
        }
        if let Some(prev) = s.session.previous_close.filter(|p| *p > Decimal::ZERO) {
            let day = match previous.get(&ohlv_date) {
                Some(d) => *d,
                None => {
                    let d = calendar.previous_trading_day(api, ohlv_date).await?;
                    previous.insert(ohlv_date, d);
                    d
                }
            };
            rows.push(row(day, prev, CloseSource::PreviousClose));
        }
    }
    Ok(rows)
}

/// What one run did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    /// The target day now marked done.
    pub day: NaiveDate,
    pub instruments: usize,
    /// Rows inserted or replaced.
    pub written: usize,
}

async fn blocking<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, AppError> + Send + 'static,
) -> Result<T, AppError> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| AppError::internal_with_cause("A local database task stopped.", e))?
}

// ---------------------------------------------------------------------------------------
// The recorder
// ---------------------------------------------------------------------------------------

#[derive(Default)]
struct State {
    /// `None` until read from `kv`; then the last finished target day, if any.
    last_run: Option<Option<NaiveDate>>,
    running: bool,
    last_failure: Option<DateTime<Utc>>,
}

/// One per app, fed by the portfolio poller (so it runs only while connected).
pub struct DailyCloseRecorder {
    api: Arc<dyn ClearStreetApi>,
    db: Arc<Db>,
    extra: ExtraInstruments,
    clock: Clock,
    calendar: TradingCalendar,
    state: Mutex<State>,
}

impl DailyCloseRecorder {
    pub fn new(
        api: Arc<dyn ClearStreetApi>,
        db: Arc<Db>,
        extra: ExtraInstruments,
        clock: Clock,
    ) -> Self {
        Self {
            api,
            db,
            extra,
            clock,
            calendar: TradingCalendar::default(),
            state: Mutex::new(State::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn last_run(&self) -> Result<Option<NaiveDate>, AppError> {
        if let Some(known) = self.lock().last_run {
            return Ok(known);
        }
        let db = self.db.clone();
        let raw = blocking(move || db::kv_get(&db, KV_LAST_RUN)).await?;
        let parsed = raw.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok());
        Ok(*self.lock().last_run.get_or_insert(parsed))
    }

    /// Runs if a run is due (module docs) and none is in flight. `Ok(None)`: nothing was
    /// due. On `Err` nothing is marked done.
    pub async fn run_if_due(&self, positions: &[Position]) -> Result<Option<RunReport>, AppError> {
        let now = (self.clock)();
        let last = self.last_run().await?;
        if last.is_some_and(|d| d >= latest_possible_day(now)) {
            return Ok(None);
        }
        {
            let mut st = self.lock();
            if st.running || st.last_failure.is_some_and(|t| now - t < RETRY_AFTER) {
                return Ok(None);
            }
            st.running = true;
        }
        let result = self.run(positions, last, now).await;
        let mut st = self.lock();
        st.running = false;
        match &result {
            Ok(Some(report)) => {
                st.last_run = Some(Some(report.day));
                st.last_failure = None;
            }
            Ok(None) => st.last_failure = None,
            Err(_) => st.last_failure = Some(now),
        }
        result
    }

    async fn run(
        &self,
        positions: &[Position],
        last: Option<NaiveDate>,
        now: DateTime<Utc>,
    ) -> Result<Option<RunReport>, AppError> {
        let api = self.api.as_ref();
        let day = target_day(api, &self.calendar, now).await?;
        if last.is_some_and(|d| d >= day) {
            return Ok(None);
        }
        let mut watchlists = Vec::new();
        for entry in fetch_watchlists(api).await? {
            watchlists.push(fetch_watchlist(api, &entry.id).await?);
        }
        let ids = instrument_ids(positions, &watchlists, &(self.extra)());
        let written = if ids.is_empty() {
            0
        } else {
            let snapshots = fetch_snapshots(api, &ids).await?;
            let rows = closes_from_snapshots(api, &self.calendar, &snapshots, now).await?;
            let db = self.db.clone();
            blocking(move || db::upsert_daily_closes(&db, &rows)).await?
        };
        let db = self.db.clone();
        let text = day.format("%Y-%m-%d").to_string();
        blocking(move || db::kv_set(&db, KV_LAST_RUN, &text)).await?;
        tracing::info!(%day, instruments = ids.len(), written, "recorded daily closes");
        Ok(Some(RunReport {
            day,
            instruments: ids.len(),
            written,
        }))
    }

    /// Called with every portfolio poll. Cheap when today's run is done (no request).
    pub fn on_positions(self: &Arc<Self>, positions: &[Position]) {
        if let Some(Some(last)) = self.lock().last_run
            && last >= latest_possible_day((self.clock)())
        {
            return;
        }
        let this = self.clone();
        let positions = positions.to_vec();
        tauri::async_runtime::spawn(async move {
            if let Err(e) = this.run_if_due(&positions).await {
                tracing::warn!(
                    error = %e.message,
                    request_id = e.request_id.as_deref().unwrap_or(""),
                    "couldn't record daily closes; will retry"
                );
            }
        });
    }
}

// ---------------------------------------------------------------------------------------
// get_daily_closes (IPC.md `commands/history.rs`)
// ---------------------------------------------------------------------------------------

/// One row of `get_daily_closes`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DailyCloseRow {
    /// New York trading date, `YYYY-MM-DD`.
    pub date: NaiveDate,
    #[serde(with = "rust_decimal::serde::str")]
    pub close: Decimal,
    /// `last_trade` | `previous_close`.
    pub source: &'static str,
}

/// Validated arguments of `get_daily_closes`: a UUID and `days` in 1–[`MAX_DAYS`]
/// (default [`DEFAULT_DAYS`]). Errors are `validation` with `details` keyed by argument.
pub fn validate_args(instrument_id: &str, days: Option<i64>) -> Result<i64, AppError> {
    let mut details = BTreeMap::new();
    if !is_uuid(instrument_id) {
        details.insert(
            "instrumentId".to_string(),
            "Choose an instrument.".to_string(),
        );
    }
    let days = days.unwrap_or(DEFAULT_DAYS);
    if !(1..=MAX_DAYS).contains(&days) {
        details.insert(
            "days".to_string(),
            format!("Choose between 1 and {MAX_DAYS} days."),
        );
    }
    if details.is_empty() {
        Ok(days)
    } else {
        Err(AppError::validation(details))
    }
}

/// The recorded closes for the last `days` New York calendar days, today included, oldest
/// first. Local only: no API call.
pub fn daily_closes(
    db: &Db,
    instrument_id: &str,
    days: Option<i64>,
    now: DateTime<Utc>,
) -> Result<Vec<DailyCloseRow>, AppError> {
    let days = validate_args(instrument_id, days)?;
    let today = new_york_local(now).date();
    let from = today - Duration::days(days - 1);
    Ok(db::get_daily_closes(db, instrument_id, from, today)?
        .into_iter()
        .map(|r| DailyCloseRow {
            date: r.date,
            close: r.close,
            source: r.source.as_str(),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration as StdDuration;

    use async_trait::async_trait;
    use reqwest::Method;
    use rust_decimal_macros::dec;
    use serde_json::{Value, json};

    use super::*;
    use crate::clearstreet::envelope::{Envelope, ResponseMetadata};
    use crate::error::ErrorKind;
    use crate::safety::TradingGuard;
    use crate::testing::fake_api::{instrument, position};

    const SPY: &str = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";
    const AAPL: &str = "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b";
    const VTI: &str = "2f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5c";
    const WL: &str = "9f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5e";

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s)
            .expect("time")
            .with_timezone(&Utc)
    }

    fn day(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("date")
    }

    /// A settable clock for the recorder.
    #[derive(Clone)]
    struct FakeClock(Arc<Mutex<DateTime<Utc>>>);

    impl FakeClock {
        fn at(s: &str) -> Self {
            Self(Arc::new(Mutex::new(utc(s))))
        }
        fn set(&self, s: &str) {
            *self.0.lock().expect("clock") = utc(s);
        }
        fn clock(&self) -> Clock {
            let me = self.clone();
            Arc::new(move || *me.0.lock().expect("clock"))
        }
    }

    #[derive(Clone)]
    struct Snap {
        ohlv_date: Option<NaiveDate>,
        last: Option<&'static str>,
        previous_close: Option<&'static str>,
    }

    /// Method, path, query.
    type Call = (Method, String, Vec<(String, String)>);

    /// A read-only ClearStreet: market hours per date (weekends and `holidays` closed),
    /// watchlists, snapshots. Records every call; `send_json` is recorded and refused.
    #[derive(Default)]
    struct HistoryApi {
        holidays: HashSet<NaiveDate>,
        watchlists: Vec<(String, Vec<String>)>,
        snapshots: Mutex<HashMap<String, Snap>>,
        fail_snapshots: AtomicBool,
        calls: Mutex<Vec<Call>>,
    }

    impl HistoryApi {
        fn snap(&self, id: &str, ohlv: NaiveDate, last: &'static str, prev: &'static str) {
            self.snapshots.lock().expect("lock").insert(
                id.to_string(),
                Snap {
                    ohlv_date: Some(ohlv),
                    last: Some(last),
                    previous_close: Some(prev),
                },
            );
        }
        fn calls(&self) -> Vec<Call> {
            self.calls.lock().expect("lock").clone()
        }
        fn calls_to(&self, path: &str) -> Vec<Vec<(String, String)>> {
            self.calls()
                .into_iter()
                .filter(|(_, p, _)| p == path)
                .map(|(_, _, q)| q)
                .collect()
        }
        fn snapshot_chunks(&self) -> Vec<usize> {
            self.calls_to("/v1/market-data/snapshot")
                .iter()
                .map(|q| q[0].1.split(',').count())
                .collect()
        }
        fn market_hours_dates(&self) -> Vec<String> {
            self.calls_to("/v1/calendars/market-hours")
                .iter()
                .filter_map(|q| q.iter().find(|(k, _)| k == "date").map(|(_, v)| v.clone()))
                .collect()
        }
    }

    fn env(data: Value) -> Envelope<Value> {
        Envelope {
            data: Some(data),
            error: None,
            metadata: ResponseMetadata::default(),
            http_status: 200,
        }
    }

    #[async_trait]
    impl ClearStreetApi for HistoryApi {
        async fn get_json(
            &self,
            path: &str,
            query: &[(&str, String)],
        ) -> Result<Envelope<Value>, AppError> {
            let q: Vec<(String, String)> = query
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect();
            self.calls
                .lock()
                .expect("lock")
                .push((Method::GET, path.to_string(), q.clone()));
            let get = |k: &str| q.iter().find(|(key, _)| key == k).map(|(_, v)| v.clone());
            match path {
                "/v1/calendars/market-hours" => {
                    let date = get("date").expect("the recorder always asks for a date");
                    let d = NaiveDate::parse_from_str(&date, "%Y-%m-%d").expect("date");
                    let day_type = if matches!(d.weekday(), Weekday::Sat | Weekday::Sun) {
                        "WEEKEND"
                    } else if self.holidays.contains(&d) {
                        "HOLIDAY"
                    } else {
                        "TRADING_DAY"
                    };
                    Ok(env(json!([{
                        "market": "us_equities", "market_name": "US Equities",
                        "date": date, "timezone": "America/New_York",
                        "current_time": "2026-11-01T12:00:00Z",
                        "status": { "is_open": false, "day_type": day_type },
                        "today_sessions": {}, "next_sessions": {}
                    }])))
                }
                "/v1/watchlists" => Ok(env(Value::Array(
                    self.watchlists
                        .iter()
                        .map(|(id, _)| {
                            json!({ "id": id, "name": id, "created_at": "2026-01-01T00:00:00Z" })
                        })
                        .collect(),
                ))),
                p if p.starts_with("/v1/watchlists/") => {
                    let id = &p["/v1/watchlists/".len()..];
                    let (_, items) = self
                        .watchlists
                        .iter()
                        .find(|(w, _)| w == id)
                        .expect("known watchlist");
                    Ok(env(json!({
                        "id": id, "name": id, "created_at": "2026-01-01T00:00:00Z",
                        "items": items.iter().map(|iid| json!({
                            "id": format!("item-{iid}"),
                            "added_at": "2026-01-01T00:00:00Z",
                            "instrument": instrument("X", iid),
                        })).collect::<Vec<_>>()
                    })))
                }
                "/v1/market-data/snapshot" => {
                    if self.fail_snapshots.load(Ordering::SeqCst) {
                        return Err(AppError::server());
                    }
                    let ids = get("instrument_ids").expect("ids");
                    let snaps = self.snapshots.lock().expect("lock");
                    let rows: Vec<Value> = ids
                        .split(',')
                        .filter_map(|id| {
                            let s = snaps.get(id)?;
                            Some(json!({
                                "instrument_id": id, "symbol": "X",
                                "short_sale_restricted": false,
                                "last_trade": s.last.map(|p| json!({ "price": p, "size": 1 })),
                                "session": {
                                    "ohlv_applicable": s.ohlv_date.is_some(),
                                    "ohlv_date": s.ohlv_date,
                                    "previous_close": s.previous_close,
                                }
                            }))
                        })
                        .collect();
                    Ok(env(Value::Array(rows)))
                }
                other => panic!("unexpected GET {other}"),
            }
        }

        async fn send_json(
            &self,
            method: Method,
            path: &str,
            _: Option<Value>,
            _: Option<&TradingGuard<'_>>,
            _: StdDuration,
        ) -> Result<Envelope<Value>, AppError> {
            self.calls
                .lock()
                .expect("lock")
                .push((method, path.to_string(), Vec::new()));
            Err(AppError::blocked("read-only test API"))
        }
    }

    fn pos(id: &str, qty: &str) -> Position {
        serde_json::from_value(position("X", id, qty, true)).expect("position")
    }

    struct Rig {
        api: Arc<HistoryApi>,
        db: Arc<Db>,
        clock: FakeClock,
        recorder: DailyCloseRecorder,
    }

    fn rig(api: HistoryApi, now: &str, extra: Vec<String>) -> Rig {
        let api = Arc::new(api);
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let clock = FakeClock::at(now);
        let recorder = DailyCloseRecorder::new(
            api.clone(),
            db.clone(),
            Arc::new(move || extra.clone()),
            clock.clock(),
        );
        Rig {
            api,
            db,
            clock,
            recorder,
        }
    }

    fn closes(db: &Db, id: &str) -> Vec<(NaiveDate, Decimal, CloseSource)> {
        db::get_daily_closes(db, id, day(2026, 1, 1), day(2026, 12, 31))
            .expect("read")
            .into_iter()
            .map(|r| (r.date, r.close, r.source))
            .collect()
    }

    fn assert_read_only(api: &HistoryApi) {
        assert!(
            api.calls().iter().all(|(m, _, _)| *m == Method::GET),
            "only GET requests: {:?}",
            api.calls()
        );
    }

    #[test]
    fn latest_possible_day_follows_new_york_time_across_dst() {
        // EDT (UTC−4): 16:15 ET = 20:15 UTC.
        assert_eq!(
            latest_possible_day(utc("2026-10-30T20:14:00Z")),
            day(2026, 10, 29)
        );
        assert_eq!(
            latest_possible_day(utc("2026-10-30T20:15:00Z")),
            day(2026, 10, 30)
        );
        // EST (UTC−5) after 1 Nov 2026: 16:15 ET = 21:15 UTC.
        assert_eq!(
            latest_possible_day(utc("2026-11-02T20:20:00Z")),
            day(2026, 11, 1)
        );
        assert_eq!(
            latest_possible_day(utc("2026-11-02T21:15:00Z")),
            day(2026, 11, 2)
        );
    }

    #[tokio::test]
    async fn records_last_trade_and_backfills_previous_close_after_1615() {
        let api = HistoryApi {
            watchlists: vec![(WL.into(), vec![VTI.into()])],
            ..HistoryApi::default()
        };
        api.snap(AAPL, day(2026, 12, 9), "210.12", "205.44");
        api.snap(VTI, day(2026, 12, 9), "300.10", "299.00");
        // Wed 9 Dec 2026, 16:20 EST.
        let r = rig(api, "2026-12-09T21:20:00Z", vec![]);
        let report = r
            .recorder
            .run_if_due(&[pos(AAPL, "10")])
            .await
            .expect("run")
            .expect("due");
        assert_eq!(report.day, day(2026, 12, 9));
        assert_eq!(report.instruments, 2);
        assert_eq!(report.written, 4);
        assert_eq!(
            closes(&r.db, AAPL),
            vec![
                (day(2026, 12, 8), dec!(205.44), CloseSource::PreviousClose),
                (day(2026, 12, 9), dec!(210.12), CloseSource::LastTrade),
            ]
        );
        assert_eq!(closes(&r.db, VTI).len(), 2);
        assert_eq!(
            db::kv_get(&r.db, KV_LAST_RUN).expect("kv").as_deref(),
            Some("2026-12-09")
        );
        assert_eq!(r.api.snapshot_chunks(), vec![2]);
        // Done for the day: a second poll makes no request at all.
        let before = r.api.calls().len();
        r.clock.set("2026-12-09T23:00:00Z");
        assert_eq!(
            r.recorder
                .run_if_due(&[pos(AAPL, "10")])
                .await
                .expect("run"),
            None
        );
        assert_eq!(r.api.calls().len(), before);
        assert_read_only(&r.api);
    }

    #[tokio::test]
    async fn nothing_before_1615_across_the_dst_change() {
        let api = HistoryApi::default();
        api.snap(AAPL, day(2026, 10, 30), "100", "99");
        // Fri 30 Oct 2026 (EDT), 16:20 ET = 20:20 UTC: Friday is recorded.
        let r = rig(api, "2026-10-30T20:20:00Z", vec![]);
        let rep = r.recorder.run_if_due(&[pos(AAPL, "1")]).await.expect("run");
        assert_eq!(rep.map(|x| x.day), Some(day(2026, 10, 30)));

        // Mon 2 Nov 2026 (EST now), 20:20 UTC = 15:20 ET: still before 16:15, and the
        // weekend is skipped, so Friday is the target and it is done.
        r.api.snap(AAPL, day(2026, 11, 2), "101", "100");
        r.clock.set("2026-11-02T20:20:00Z");
        assert_eq!(
            r.recorder.run_if_due(&[pos(AAPL, "1")]).await.expect("run"),
            None
        );
        // 21:20 UTC = 16:20 EST: Monday is recorded, Friday's close comes from Monday's
        // previous_close (the official close wins over Friday's last trade).
        r.clock.set("2026-11-02T21:20:00Z");
        let rep = r.recorder.run_if_due(&[pos(AAPL, "1")]).await.expect("run");
        assert_eq!(rep.map(|x| x.day), Some(day(2026, 11, 2)));
        assert_eq!(
            closes(&r.db, AAPL),
            vec![
                (day(2026, 10, 29), dec!(99), CloseSource::PreviousClose),
                (day(2026, 10, 30), dec!(100), CloseSource::PreviousClose),
                (day(2026, 11, 2), dec!(101), CloseSource::LastTrade),
            ]
        );
        // Weekend dates are never asked about.
        let asked = r.api.market_hours_dates();
        assert!(!asked.iter().any(|d| d == "2026-10-31" || d == "2026-11-01"));
        assert_read_only(&r.api);
    }

    #[tokio::test]
    async fn holiday_is_skipped_for_the_run_and_the_backfill() {
        // Thanksgiving: Thu 26 Nov 2026. Fri 27 Nov is an early close (a trading day).
        let api = HistoryApi {
            holidays: HashSet::from([day(2026, 11, 26)]),
            ..HistoryApi::default()
        };
        api.snap(SPY, day(2026, 11, 25), "580", "579");
        let r = rig(api, "2026-11-25T21:30:00Z", vec![SPY.into()]);
        assert!(r.recorder.run_if_due(&[]).await.expect("run").is_some());

        // Thanksgiving evening: no run (the target is still Wednesday, done).
        r.clock.set("2026-11-26T22:00:00Z");
        assert_eq!(r.recorder.run_if_due(&[]).await.expect("run"), None);
        assert!(
            r.api
                .market_hours_dates()
                .contains(&"2026-11-26".to_string())
        );

        // Friday after 16:15: previous_close belongs to Wednesday, not the holiday, and
        // the official close replaces Wednesday's (after-hours) last trade.
        r.api.snap(SPY, day(2026, 11, 27), "585", "580.50");
        r.clock.set("2026-11-27T21:30:00Z");
        let rep = r.recorder.run_if_due(&[]).await.expect("run").expect("due");
        assert_eq!(rep.day, day(2026, 11, 27));
        assert_eq!(
            closes(&r.db, SPY),
            vec![
                (day(2026, 11, 24), dec!(579), CloseSource::PreviousClose),
                (day(2026, 11, 25), dec!(580.50), CloseSource::PreviousClose),
                (day(2026, 11, 27), dec!(585), CloseSource::LastTrade),
            ]
        );
        assert_read_only(&r.api);
    }

    #[tokio::test]
    async fn missed_run_is_caught_up_at_the_next_start_without_a_stale_last_trade() {
        let api = HistoryApi::default();
        // Tue 24 Nov 2026, 09:00 EST, before the first trade: ohlv_date is still Monday's
        // session and the last trade is a pre-market print.
        api.snap(AAPL, day(2026, 11, 23), "999", "200.50");
        let r = rig(api, "2026-11-24T14:00:00Z", vec![]);
        db::kv_set(&r.db, KV_LAST_RUN, "2026-11-20").expect("kv");
        let rep = r.recorder.run_if_due(&[pos(AAPL, "3")]).await.expect("run");
        assert_eq!(rep.map(|x| x.day), Some(day(2026, 11, 23)));
        // Friday back-filled from previous_close; no last_trade row for Monday.
        assert_eq!(
            closes(&r.db, AAPL),
            vec![(day(2026, 11, 20), dec!(200.50), CloseSource::PreviousClose)]
        );
        assert_eq!(
            db::kv_get(&r.db, KV_LAST_RUN).expect("kv").as_deref(),
            Some("2026-11-23")
        );

        // Same evening, Monday's close arrives as Tuesday's previous_close.
        r.api.snap(AAPL, day(2026, 11, 24), "203", "201.75");
        r.clock.set("2026-11-24T21:00:00Z"); // 16:00 EST: not yet
        assert_eq!(
            r.recorder.run_if_due(&[pos(AAPL, "3")]).await.expect("run"),
            None
        );
        r.clock.set("2026-11-24T21:16:00Z");
        assert!(
            r.recorder
                .run_if_due(&[pos(AAPL, "3")])
                .await
                .expect("run")
                .is_some()
        );
        assert_eq!(
            closes(&r.db, AAPL),
            vec![
                (day(2026, 11, 20), dec!(200.50), CloseSource::PreviousClose),
                (day(2026, 11, 23), dec!(201.75), CloseSource::PreviousClose),
                (day(2026, 11, 24), dec!(203), CloseSource::LastTrade),
            ]
        );
        assert_read_only(&r.api);
    }

    #[tokio::test]
    async fn one_chunked_snapshot_read_for_holdings_watchlists_and_extra_ids() {
        let ids: Vec<String> = (0..250)
            .map(|i| format!("00000000-0000-4000-8000-{i:012}"))
            .collect();
        let api = HistoryApi {
            watchlists: vec![(WL.into(), ids[100..200].to_vec())],
            ..HistoryApi::default()
        };
        for id in &ids {
            api.snap(id, day(2026, 12, 9), "10", "9");
        }
        let positions: Vec<Position> = ids[..100].iter().map(|id| pos(id, "1")).collect();
        // Extra ids overlap the watchlist and hold a non-UUID, both ignored once.
        let mut extra = ids[150..250].to_vec();
        extra.push("SPY".into());
        let r = rig(api, "2026-12-09T21:20:00Z", extra);
        let rep = r
            .recorder
            .run_if_due(&positions)
            .await
            .expect("run")
            .expect("due");
        assert_eq!(rep.instruments, 250);
        assert_eq!(r.api.snapshot_chunks(), vec![100, 100, 50]);
        assert_eq!(rep.written, 500);
        assert_read_only(&r.api);
    }

    #[tokio::test]
    async fn broad_fund_extra_ids_are_the_resolved_core_funds_from_the_cache() {
        use crate::testing::fake_api::FakeApi;

        let shipped = crate::learn::broad_funds().expect("broad funds");
        assert!(shipped.len() >= 2);
        let fund_id = |i: usize| format!("10000000-0000-4000-8000-{i:012}");
        // Every fund resolves except the second (unknown at ClearStreet → null id).
        let mut lookups = FakeApi::new();
        for (i, f) in shipped.iter().enumerate() {
            if i != 1 {
                lookups = lookups.with_instrument(instrument(&f.symbol, &fund_id(i)));
            }
        }
        let funds = Arc::new(BroadFunds::new());
        let extra = broad_fund_extra_ids(funds.clone());
        assert!(extra().is_empty(), "nothing resolved yet: no forced lookup");
        assert!(lookups.calls().is_empty());
        funds.list(&lookups).await.expect("resolve");

        let api = Arc::new(HistoryApi::default());
        for i in 0..shipped.len() {
            api.snap(&fund_id(i), day(2026, 12, 9), "10", "9");
        }
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let clock = FakeClock::at("2026-12-09T21:20:00Z");
        let recorder = DailyCloseRecorder::new(api.clone(), db.clone(), extra, clock.clock());
        let rep = recorder.run_if_due(&[]).await.expect("run").expect("due");
        assert_eq!(rep.instruments, shipped.len() - 1, "null ids skipped");
        assert_eq!(closes(&db, &fund_id(0)).len(), 2, "last trade + back-fill");
        assert!(closes(&db, &fund_id(1)).is_empty());
        assert_read_only(&api);
    }

    #[tokio::test]
    async fn options_cash_and_zero_quantities_are_left_out() {
        let opt: Position = serde_json::from_value(crate::testing::fake_api::option_position(
            "AAPL  261218C00200000",
            VTI,
            "1",
            true,
        ))
        .expect("option");
        let ids = instrument_ids(&[pos(AAPL, "0"), pos(SPY, "2"), opt], &[], &[]);
        assert_eq!(ids, vec![SPY.to_string()]);
    }

    #[tokio::test]
    async fn a_failed_snapshot_marks_nothing_and_retries_after_the_gap() {
        let api = HistoryApi::default();
        api.snap(AAPL, day(2026, 12, 9), "210", "205");
        api.fail_snapshots.store(true, Ordering::SeqCst);
        let r = rig(api, "2026-12-09T21:20:00Z", vec![]);
        assert!(r.recorder.run_if_due(&[pos(AAPL, "1")]).await.is_err());
        assert_eq!(db::kv_get(&r.db, KV_LAST_RUN).expect("kv"), None);

        r.api.fail_snapshots.store(false, Ordering::SeqCst);
        r.clock.set("2026-12-09T21:22:00Z"); // within RETRY_AFTER
        assert_eq!(
            r.recorder.run_if_due(&[pos(AAPL, "1")]).await.expect("run"),
            None
        );
        r.clock.set("2026-12-09T21:26:00Z");
        assert!(
            r.recorder
                .run_if_due(&[pos(AAPL, "1")])
                .await
                .expect("run")
                .is_some()
        );
        assert_eq!(closes(&r.db, AAPL).len(), 2);
        assert_read_only(&r.api);
    }

    #[tokio::test]
    async fn index_without_ohlv_date_and_non_positive_prices_add_nothing() {
        let api = HistoryApi::default();
        api.snapshots.lock().expect("lock").insert(
            SPY.into(),
            Snap {
                ohlv_date: None,
                last: Some("6000"),
                previous_close: Some("5990"),
            },
        );
        api.snap(AAPL, day(2026, 12, 9), "0", "-1");
        let r = rig(api, "2026-12-09T21:20:00Z", vec![SPY.into(), AAPL.into()]);
        let rep = r.recorder.run_if_due(&[]).await.expect("run").expect("due");
        assert_eq!(rep.written, 0);
        assert_eq!(rep.day, day(2026, 12, 9));
    }

    #[test]
    fn recorder_source_never_sends() {
        let src = include_str!("history.rs");
        let code = &src[..src.find("#[cfg(test)]").expect("tests")];
        for banned in [
            "send_json",
            "send_instruction_json",
            "TradingGuard",
            "safety::",
        ] {
            assert!(!code.contains(banned), "{banned} in history.rs");
        }
    }

    #[test]
    fn get_daily_closes_validates_and_returns_the_window_oldest_first() {
        let db = Db::open_in_memory().expect("db");
        let row = |d: NaiveDate, c: Decimal, s: CloseSource| DailyClose {
            instrument_id: SPY.into(),
            date: d,
            close: c,
            source: s,
            recorded_at: utc("2026-12-09T21:20:00Z"),
        };
        db::upsert_daily_closes(
            &db,
            &[
                row(day(2026, 11, 9), dec!(1.00), CloseSource::LastTrade),
                row(day(2026, 11, 10), dec!(2.50), CloseSource::PreviousClose),
                row(day(2026, 12, 9), dec!(3.125), CloseSource::LastTrade),
            ],
        )
        .expect("write");
        let now = utc("2026-12-09T22:00:00Z");
        // Default 30 days: 10 Nov … 9 Dec.
        let rows = daily_closes(&db, SPY, None, now).expect("read");
        assert_eq!(
            serde_json::to_value(&rows).expect("ser"),
            json!([
                { "date": "2026-11-10", "close": "2.50", "source": "previous_close" },
                { "date": "2026-12-09", "close": "3.125", "source": "last_trade" },
            ])
        );
        assert_eq!(
            daily_closes(&db, SPY, Some(31), now).expect("read").len(),
            3
        );
        assert_eq!(daily_closes(&db, SPY, Some(1), now).expect("read").len(), 1);

        for (id, days, key) in [
            (SPY, Some(0), "days"),
            (SPY, Some(401), "days"),
            ("SPY", None, "instrumentId"),
        ] {
            let e = daily_closes(&db, id, days, now).expect_err("invalid");
            assert_eq!(e.kind, ErrorKind::Validation);
            assert!(
                e.details.as_ref().is_some_and(|d| d.contains_key(key)),
                "{key}"
            );
        }
        assert!(daily_closes(&db, SPY, Some(400), now).is_ok());
    }
}
