//! Expiry-day reminders (TASKS.md P6-05).
//!
//! From 09:00 America/New_York on a day when a held (long) option contract expires, one
//! OS notification per such contract that is in the money or within 2 % of the money:
//! "{OSI} expires today ({ITM|near the money}). Review instructions." At most once per
//! New York day: the date is kept in `kv` `last_expiry_reminder_date` (and in memory).
//!
//! - Runs off the portfolio poller's positions, so only while connected (the pollers are
//!   paused otherwise) and only for the selected account.
//! - The underlying prices come from one fresh `GET /v1/market-data/snapshot` (through
//!   the shared rate limiter). If it fails, nothing is marked and the next poll retries.
//! - Respects the `notificationsExpiry` setting: while it is off nothing is checked or
//!   marked (turning it on later that day still reminds).
//! - Read-only: it never touches an order or an instruction.
//!
//! All money maths is `Decimal`. The OSI symbol is read by fixed position and shown as
//! is (never trimmed, CLAUDE.md rule 6).

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use rust_decimal::Decimal;

use crate::alerts::snapshot_price;
use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{Position, PositionType, SecurityType};
use crate::commands::accounts::new_york_local;
use crate::db::{self, Db};
use crate::pollers::quotes::fetch_snapshots;

/// `kv` key holding the New York date (YYYY-MM-DD) of the last reminder check.
pub const KV_LAST_DATE: &str = "last_expiry_reminder_date";
/// Title of the OS notification.
pub const NOTIFICATION_TITLE: &str = "InvestPro: option expiry";
/// Reminders start at this New York wall-clock time.
pub const REMIND_FROM: NaiveTime = match NaiveTime::from_hms_opt(9, 0, 0) {
    Some(t) => t,
    None => panic!("09:00 is a valid time"),
};

/// The fields of a 21-character OSI symbol (`"TSLA  270115C00250000"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OsiFields {
    pub expiry: NaiveDate,
    pub call: bool,
    pub strike: Decimal,
}

/// Reads an OSI symbol by position: 6-char padded root, `YYMMDD`, `C`/`P`, strike × 1000
/// in 8 digits. `None` if it isn't one. The symbol itself is not changed.
pub fn parse_osi(symbol: &str) -> Option<OsiFields> {
    let b = symbol.as_bytes();
    if b.len() != 21 || !symbol.is_ascii() {
        return None;
    }
    let digits = |r: std::ops::Range<usize>| -> Option<u32> {
        let s = &symbol[r];
        if s.bytes().all(|c| c.is_ascii_digit()) {
            s.parse().ok()
        } else {
            None
        }
    };
    let (yy, mm, dd) = (digits(6..8)?, digits(8..10)?, digits(10..12)?);
    let expiry = NaiveDate::from_ymd_opt(2000 + i32::try_from(yy).ok()?, mm, dd)?;
    let call = match b[12] {
        b'C' => true,
        b'P' => false,
        _ => return None,
    };
    let strike = Decimal::new(i64::from(digits(13..21)?), 3);
    Some(OsiFields {
        expiry,
        call,
        strike,
    })
}

/// Why a contract is worth a reminder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moneyness {
    /// Call: underlying > strike. Put: underlying < strike.
    Itm,
    /// Not ITM, but |underlying − strike| / strike ≤ 2 %.
    Near,
}

impl Moneyness {
    pub fn label(self) -> &'static str {
        match self {
            Moneyness::Itm => "ITM",
            Moneyness::Near => "near the money",
        }
    }
}

/// 2 % as a fraction.
const NEAR_FRACTION: Decimal = Decimal::from_parts(2, 0, 0, false, 2);

/// ITM, near the money, or `None` (far out of the money, or no usable strike).
pub fn moneyness(call: bool, strike: Decimal, underlying: Decimal) -> Option<Moneyness> {
    if strike <= Decimal::ZERO {
        return None;
    }
    let itm = if call {
        underlying > strike
    } else {
        underlying < strike
    };
    if itm {
        return Some(Moneyness::Itm);
    }
    // |u − k| ≤ 2 % × k  ⇔  |u − k| / k ≤ 2 % (k > 0); no division, so no rounding.
    if (underlying - strike).abs() <= strike * NEAR_FRACTION {
        Some(Moneyness::Near)
    } else {
        None
    }
}

/// A held long contract that expires today.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expiring {
    /// Exact OSI symbol.
    pub symbol: String,
    pub underlying_id: String,
    pub fields: OsiFields,
}

/// Long option positions (quantity > 0) whose OSI expiry is `today` and whose underlying
/// is known. Short positions can't be instructed, so they get no reminder.
pub fn expiring_today(positions: &[Position], today: NaiveDate) -> Vec<Expiring> {
    let mut out: Vec<Expiring> = Vec::new();
    for p in positions {
        if p.instrument_type != SecurityType::Option
            || p.position_type != PositionType::Long
            || p.quantity <= Decimal::ZERO
        {
            continue;
        }
        let Some(fields) = parse_osi(&p.symbol) else {
            continue;
        };
        if fields.expiry != today || out.iter().any(|e| e.symbol == p.symbol) {
            continue;
        }
        match &p.underlying_instrument_id {
            Some(id) if !id.is_empty() => out.push(Expiring {
                symbol: p.symbol.clone(),
                underlying_id: id.clone(),
                fields,
            }),
            _ => tracing::warn!("expiring contract without an underlying id; no reminder"),
        }
    }
    out
}

/// The New York date a check is due for, or `None`: before 09:00 New York time, or
/// already checked today.
pub fn due(now: DateTime<Utc>, last: Option<NaiveDate>) -> Option<NaiveDate> {
    let local = new_york_local(now);
    let today = local.date();
    if local.time() < REMIND_FROM || last == Some(today) {
        None
    } else {
        Some(today)
    }
}

/// The notification text for one contract.
pub fn message(symbol: &str, m: Moneyness) -> String {
    format!(
        "{symbol} expires today ({}). Review instructions.",
        m.label()
    )
}

/// One message per expiring contract that is ITM or near the money, given the
/// underlyings' prices (by instrument id). A contract without a price is skipped.
pub fn reminders(expiring: &[Expiring], prices: &HashMap<String, Decimal>) -> Vec<String> {
    expiring
        .iter()
        .filter_map(|e| {
            let price = prices.get(&e.underlying_id)?;
            let m = moneyness(e.fields.call, e.fields.strike, *price)?;
            Some(message(&e.symbol, m))
        })
        .collect()
}

pub type Notify = Arc<dyn Fn(&str) + Send + Sync>;
pub type Enabled = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Default)]
struct State {
    /// `None` until read from `kv`.
    last: Option<Option<NaiveDate>>,
    running: bool,
}

/// The reminder service (one per app), fed by the portfolio poller.
pub struct ExpiryReminders {
    api: Arc<dyn ClearStreetApi>,
    db: Arc<Db>,
    enabled: Enabled,
    notify: Notify,
    state: Mutex<State>,
}

impl ExpiryReminders {
    pub fn new(
        api: Arc<dyn ClearStreetApi>,
        db: Arc<Db>,
        enabled: Enabled,
        notify: Notify,
    ) -> Self {
        Self {
            api,
            db,
            enabled,
            notify,
            state: Mutex::new(State::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    async fn last_date(&self) -> Option<NaiveDate> {
        if let Some(last) = self.lock().last {
            return last;
        }
        let db = self.db.clone();
        let read = tokio::task::spawn_blocking(move || db::kv_get(&db, KV_LAST_DATE)).await;
        let last = match read {
            Ok(Ok(v)) => v.and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok()),
            Ok(Err(e)) => {
                tracing::warn!(error = %e.message, "couldn't read the last expiry reminder date");
                None
            }
            Err(e) => {
                tracing::warn!(error = %e, "couldn't read the last expiry reminder date");
                None
            }
        };
        self.lock().last = Some(last);
        last
    }

    async fn mark(&self, today: NaiveDate) {
        self.lock().last = Some(Some(today));
        let db = self.db.clone();
        let value = today.format("%Y-%m-%d").to_string();
        let res = tokio::task::spawn_blocking(move || db::kv_set(&db, KV_LAST_DATE, &value)).await;
        match res {
            Ok(Ok(())) => {}
            // Memory still holds the date, so this run doesn't remind twice.
            Ok(Err(e)) => {
                tracing::warn!(error = %e.message, "couldn't store the expiry reminder date")
            }
            Err(e) => tracing::warn!(error = %e, "couldn't store the expiry reminder date"),
        }
    }

    /// One check for `positions` at `now`. Returns the messages it notified (tests).
    pub async fn check(&self, positions: &[Position], now: DateTime<Utc>) -> Vec<String> {
        if !(self.enabled)() {
            return vec![];
        }
        let Some(today) = due(now, self.last_date().await) else {
            return vec![];
        };
        let expiring = expiring_today(positions, today);
        if expiring.is_empty() {
            return vec![];
        }
        {
            let mut st = self.lock();
            if st.running {
                return vec![];
            }
            st.running = true;
        }
        let ids: Vec<String> = expiring.iter().map(|e| e.underlying_id.clone()).collect();
        let fetched = fetch_snapshots(self.api.as_ref(), &ids).await;
        let out = match fetched {
            Ok(snapshots) => {
                let prices: HashMap<String, Decimal> = snapshots
                    .iter()
                    .filter_map(|s| snapshot_price(s).map(|p| (s.instrument_id.clone(), p)))
                    .collect();
                let messages = reminders(&expiring, &prices);
                self.mark(today).await;
                for m in &messages {
                    (self.notify)(m);
                }
                tracing::info!(
                    expiring = expiring.len(),
                    reminded = messages.len(),
                    "expiry-day check done"
                );
                messages
            }
            Err(e) => {
                tracing::warn!(error = %e.message, "couldn't price underlyings for expiry reminders; will retry");
                vec![]
            }
        };
        self.lock().running = false;
        out
    }

    /// Called with every portfolio poll; runs [`Self::check`] in the background.
    pub fn on_positions(self: &Arc<Self>, positions: &[Position]) {
        // Cheap pre-filter so a normal day costs nothing.
        if !(self.enabled)() {
            return;
        }
        let today = new_york_local(Utc::now()).date();
        if expiring_today(positions, today).is_empty() {
            return;
        }
        let this = self.clone();
        let positions = positions.to_vec();
        tauri::async_runtime::spawn(async move {
            this.check(&positions, Utc::now()).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::fake_api::{AAPL_ID, FakeApi, option_position};
    use rust_decimal_macros::dec;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn utc(s: &str) -> DateTime<Utc> {
        DateTime::parse_from_rfc3339(s)
            .expect("time")
            .with_timezone(&Utc)
    }

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).expect("date")
    }

    fn pos(symbol: &str, qty: &str, long: bool) -> Position {
        serde_json::from_value(option_position(
            symbol,
            "3f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5d",
            qty,
            long,
        ))
        .expect("position")
    }

    #[test]
    fn parses_osi_by_position_without_trimming() {
        let f = parse_osi("TSLA  261209C00250000").expect("osi");
        assert_eq!(f.expiry, date(2026, 12, 9));
        assert!(f.call);
        assert_eq!(f.strike, dec!(250));
        let p = parse_osi("SPXW  261209P05012500").expect("osi");
        assert!(!p.call);
        assert_eq!(p.strike, dec!(5012.5));
        assert_eq!(parse_osi("TSLA 261209C00250000"), None, "trimmed root");
        assert_eq!(parse_osi("TSLA  261309C00250000"), None, "month 13");
        assert_eq!(parse_osi("TSLA  261209X00250000"), None);
        assert_eq!(parse_osi("TSLA"), None);
    }

    #[test]
    fn itm_call_and_put() {
        assert_eq!(moneyness(true, dec!(100), dec!(120)), Some(Moneyness::Itm));
        assert_eq!(moneyness(false, dec!(100), dec!(80)), Some(Moneyness::Itm));
        // A call below the strike / a put above it is not ITM.
        assert_eq!(moneyness(true, dec!(100), dec!(80)), None);
        assert_eq!(moneyness(false, dec!(100), dec!(120)), None);
    }

    #[test]
    fn near_the_money_boundary_is_exactly_two_percent() {
        // |u − k| / k = 2 % exactly → near.
        assert_eq!(moneyness(true, dec!(100), dec!(98)), Some(Moneyness::Near));
        assert_eq!(
            moneyness(false, dec!(100), dec!(102)),
            Some(Moneyness::Near)
        );
        assert_eq!(moneyness(true, dec!(250), dec!(245)), Some(Moneyness::Near));
        // Just past 2 % → nothing.
        assert_eq!(moneyness(true, dec!(100), dec!(97.99)), None);
        assert_eq!(moneyness(false, dec!(100), dec!(102.01)), None);
        // At the money → near (not ITM).
        assert_eq!(moneyness(true, dec!(100), dec!(100)), Some(Moneyness::Near));
        // OTM far.
        assert_eq!(moneyness(true, dec!(250), dec!(200)), None);
        assert_eq!(moneyness(true, dec!(0), dec!(1)), None, "no strike");
    }

    #[test]
    fn only_long_contracts_expiring_today_count() {
        let today = date(2026, 12, 9);
        let positions = vec![
            pos("AAPL  261209C00200000", "2", true),
            pos("AAPL  261209C00200000", "1", true), // same contract twice → once
            pos("AAPL  261210C00200000", "2", true), // tomorrow
            pos("AAPL  261209P00200000", "-1", false), // short
        ];
        let e = expiring_today(&positions, today);
        assert_eq!(e.len(), 1);
        assert_eq!(e[0].symbol, "AAPL  261209C00200000");
        assert_eq!(e[0].underlying_id, AAPL_ID);
    }

    #[test]
    fn not_before_nine_new_york_time_and_once_per_day() {
        // Winter (EST, UTC−5): 09:00 ET = 14:00 UTC.
        assert_eq!(due(utc("2026-12-09T13:59:59Z"), None), None);
        assert_eq!(
            due(utc("2026-12-09T14:00:00Z"), None),
            Some(date(2026, 12, 9))
        );
        assert_eq!(
            due(utc("2026-12-09T14:00:00Z"), Some(date(2026, 12, 9))),
            None,
            "already reminded today"
        );
        assert_eq!(
            due(utc("2026-12-10T14:30:00Z"), Some(date(2026, 12, 9))),
            Some(date(2026, 12, 10))
        );
        // Late evening ET is still the same New York day (04:30 UTC next day).
        assert_eq!(
            due(utc("2026-12-10T04:30:00Z"), None),
            Some(date(2026, 12, 9))
        );
    }

    #[test]
    fn dst_dates_use_the_right_offset() {
        // Summer (EDT, UTC−4): 09:00 ET = 13:00 UTC.
        assert_eq!(due(utc("2026-07-17T12:59:00Z"), None), None);
        assert_eq!(
            due(utc("2026-07-17T13:00:00Z"), None),
            Some(date(2026, 7, 17))
        );
        // DST starts Sunday 2026-03-08; Monday 2026-03-09 is EDT.
        assert_eq!(due(utc("2026-03-09T12:59:00Z"), None), None);
        assert!(due(utc("2026-03-09T13:00:00Z"), None).is_some());
        // DST ends Sunday 2026-11-01; Monday 2026-11-02 is EST.
        assert_eq!(due(utc("2026-11-02T13:30:00Z"), None), None);
        assert!(due(utc("2026-11-02T14:00:00Z"), None).is_some());
    }

    #[test]
    fn reminder_text_and_selection() {
        let today = date(2026, 12, 9);
        let positions = vec![
            pos("AAPL  261209C00200000", "1", true), // u 210 → ITM call
            pos("AAPL  261209P00205000", "1", true), // u 210 vs 205: 2.4 % OTM → none
            pos("AAPL  261209P00214200", "1", true), // u 210 < 214.2 → ITM put
            pos("AAPL  261209C00214200", "1", true), // 4.2/214.2 = 1.96 % → near
        ];
        let e = expiring_today(&positions, today);
        let prices = HashMap::from([(AAPL_ID.to_string(), dec!(210))]);
        assert_eq!(
            reminders(&e, &prices),
            vec![
                "AAPL  261209C00200000 expires today (ITM). Review instructions.".to_string(),
                "AAPL  261209P00214200 expires today (ITM). Review instructions.".to_string(),
                "AAPL  261209C00214200 expires today (near the money). Review instructions."
                    .to_string(),
            ]
        );
        assert!(
            reminders(&e, &HashMap::new()).is_empty(),
            "no price, no reminder"
        );
    }

    fn service(
        api: FakeApi,
        db: Arc<Db>,
        enabled: Arc<AtomicBool>,
    ) -> (ExpiryReminders, Arc<Mutex<Vec<String>>>) {
        let sent = Arc::new(Mutex::new(vec![]));
        let s = sent.clone();
        let svc = ExpiryReminders::new(
            Arc::new(api),
            db,
            Arc::new(move || enabled.load(Ordering::SeqCst)),
            Arc::new(move |m: &str| s.lock().expect("lock").push(m.to_string())),
        );
        (svc, sent)
    }

    fn api_with_aapl_at(price: &str) -> FakeApi {
        let snap = serde_json::json!({
            "instrument_id": AAPL_ID, "symbol": "AAPL",
            "session": { "ohlv_applicable": true },
            "last_trade": { "price": price, "size": 100 },
            "short_sale_restricted": false
        });
        FakeApi::new().with_snapshots(vec![snap])
    }

    #[tokio::test]
    async fn service_notifies_once_per_day_and_respects_the_setting() {
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let enabled = Arc::new(AtomicBool::new(false));
        let (svc, sent) = service(api_with_aapl_at("210.00"), db.clone(), enabled.clone());
        let positions = vec![pos("AAPL  261209C00200000", "1", true)];
        let at = utc("2026-12-09T15:00:00Z");

        // Setting off: nothing checked, nothing marked.
        assert!(svc.check(&positions, at).await.is_empty());
        assert_eq!(db::kv_get(&db, KV_LAST_DATE).expect("kv"), None);

        enabled.store(true, Ordering::SeqCst);
        // Before 09:00 ET: nothing.
        assert!(
            svc.check(&positions, utc("2026-12-09T13:00:00Z"))
                .await
                .is_empty()
        );
        let first = svc.check(&positions, at).await;
        assert_eq!(first.len(), 1);
        assert_eq!(sent.lock().expect("lock").len(), 1);
        assert_eq!(
            db::kv_get(&db, KV_LAST_DATE).expect("kv").as_deref(),
            Some("2026-12-09")
        );
        // Same day again → nothing.
        assert!(
            svc.check(&positions, utc("2026-12-09T18:00:00Z"))
                .await
                .is_empty()
        );

        // A restart (new service, same database) remembers the day.
        let (again, sent2) = service(api_with_aapl_at("210.00"), db.clone(), enabled);
        assert!(
            again
                .check(&positions, utc("2026-12-09T19:00:00Z"))
                .await
                .is_empty()
        );
        assert!(sent2.lock().expect("lock").is_empty());
    }

    #[tokio::test]
    async fn service_far_otm_marks_but_does_not_notify_and_failed_price_retries() {
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let enabled = Arc::new(AtomicBool::new(true));
        let positions = vec![pos("AAPL  261209C00250000", "1", true)];
        let at = utc("2026-12-09T15:00:00Z");

        // Snapshot fetch fails: nothing marked, so a later poll retries.
        let failing = FakeApi::new().snapshot_error(crate::error::AppError::network("down"));
        let (svc, _) = service(failing, db.clone(), enabled.clone());
        assert!(svc.check(&positions, at).await.is_empty());
        assert_eq!(db::kv_get(&db, KV_LAST_DATE).expect("kv"), None);

        let (svc, sent) = service(api_with_aapl_at("200.00"), db.clone(), enabled);
        assert!(svc.check(&positions, at).await.is_empty(), "far OTM");
        assert!(sent.lock().expect("lock").is_empty());
        assert_eq!(
            db::kv_get(&db, KV_LAST_DATE).expect("kv").as_deref(),
            Some("2026-12-09")
        );
    }

    #[tokio::test]
    async fn no_contract_expiring_today_costs_nothing() {
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let api = api_with_aapl_at("210.00");
        let (svc, _) = service(api, db.clone(), Arc::new(AtomicBool::new(true)));
        let positions = vec![pos("AAPL  270115C00200000", "1", true)];
        assert!(
            svc.check(&positions, utc("2026-12-09T15:00:00Z"))
                .await
                .is_empty()
        );
        assert_eq!(db::kv_get(&db, KV_LAST_DATE).expect("kv"), None);
    }
}
