//! Expiry-day reminders (TASKS.md P6-05).
//!
//! From 09:00 America/New_York on a day when a held (long) option contract expires, one
//! OS notification per such contract that is in the money or within 2 % of the money:
//! "{OSI} expires today ({ITM|near the money}). Review instructions." At most once per
//! contract, account and New York day, kept per account in `kv` (and in memory):
//! `expiry_reminded:{account_id}` lists the contracts notified today, and
//! `last_expiry_reminder_date:{account_id}` marks the day done once every expiring
//! contract's underlying had a price (until then each poll checks again, notifying only
//! contracts not yet notified). Switching to another account the same day still reminds
//! for that account's contracts.
//!
//! - Runs off the portfolio poller's positions, so only while connected (the pollers are
//!   paused otherwise) and only for the selected account.
//! - The underlying prices come from one fresh `GET /v1/market-data/snapshot` (through
//!   the shared rate limiter). If it fails, or an underlying has neither a last trade nor
//!   a midpoint, the day isn't marked done and the next poll retries.
//! - Respects the `notificationsExpiry` setting: while it is off nothing is checked or
//!   marked (turning it on later that day still reminds).
//! - Read-only: it never touches an order or an instruction.
//!
//! The same OSI parser and moneyness rule also feed the Options screen's held positions and
//! upcoming expiries (`option_positions`, TASKS.md P8-02).
//!
//! All money maths is `Decimal`. The OSI symbol is read by fixed position and shown as
//! is (never trimmed, CLAUDE.md rule 6).

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, NaiveDate, NaiveTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::alerts::snapshot_price;
use crate::clearstreet::ClearStreetApi;
use crate::clearstreet::models::{Position, PositionType, SecurityType};
use crate::commands::accounts::{fetch_positions, new_york_local};
use crate::db::{self, Db};
use crate::error::AppError;
use crate::pollers::quotes::fetch_snapshots;

/// Prefix of the per-account `kv` key [`kv_done_key`]. Before accounts were keyed this key
/// was used alone; that legacy row is ignored.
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

/// Why a contract is worth a reminder. Serialised for the Options screen as `"ITM"` /
/// `"NEAR"` (`get_option_positions`, IPC.md).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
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
    reminders_for(expiring, prices)
        .into_iter()
        .map(|(_, m)| m)
        .collect()
}

/// [`reminders`] with each message's exact OSI symbol.
fn reminders_for(
    expiring: &[Expiring],
    prices: &HashMap<String, Decimal>,
) -> Vec<(String, String)> {
    expiring
        .iter()
        .filter_map(|e| {
            let price = prices.get(&e.underlying_id)?;
            let m = moneyness(e.fields.call, e.fields.strike, *price)?;
            Some((e.symbol.clone(), message(&e.symbol, m)))
        })
        .collect()
}

// ---- Options screen (TASKS.md P8-02): held option positions + upcoming expiries ----
//
// Read-only. Uses the same OSI parser and the same `moneyness` rule as the reminders above,
// so the UI never re-implements either.

/// An expiry this many days ahead (or fewer, today included) counts as "upcoming".
pub const UPCOMING_DAYS: i64 = 7;

/// Call or put, read from the OSI symbol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum OptionKind {
    Call,
    Put,
}

/// One held option position for the Options screen (`get_option_positions`, IPC.md).
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionPositionRow {
    /// The position exactly as ClearStreet returned it (OSI symbol untouched).
    pub position: Position,
    /// `None` when the symbol isn't a 21-character OSI symbol.
    pub expiry: Option<NaiveDate>,
    pub option_type: Option<OptionKind>,
    #[serde(with = "rust_decimal::serde::str_option")]
    pub strike: Option<Decimal>,
    /// New York calendar days from today to the expiry (negative once expired).
    pub days_to_expiry: Option<i64>,
    /// Expires today or within [`UPCOMING_DAYS`] days.
    pub upcoming: bool,
    /// The underlying's price used for `moneyness` (upcoming rows only).
    #[serde(with = "rust_decimal::serde::str_option")]
    pub underlying_price: Option<Decimal>,
    /// [`moneyness`] of an upcoming row with a priced underlying; `None` = far out of the
    /// money, not upcoming, or no price (see `unpriced`).
    pub moneyness: Option<Moneyness>,
    /// An upcoming row whose underlying couldn't be priced (no underlying id, no usable
    /// last/mid in the snapshot, missing from the response, or the request failed). Its
    /// `moneyness` is unknown, not "far out of the money". Always `false` when not upcoming.
    pub unpriced: bool,
}

/// Return type of `get_option_positions`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OptionPositions {
    /// New York date the rows were computed for.
    pub today: NaiveDate,
    /// Sorted by expiry (soonest first; unparsable symbols last), then symbol.
    pub positions: Vec<OptionPositionRow>,
    /// The underlyings couldn't be priced (snapshot request failed), so no upcoming row
    /// carries a moneyness flag.
    pub prices_unavailable: bool,
}

/// Option positions (non-zero quantity, long or short) with their OSI fields, before
/// pricing. A position counts as an option when ClearStreet types it `OPTION` **or** its
/// symbol parses as OSI, so a contract with an unrecognised (`Other`) type is never hidden.
/// Pure, for tests.
pub fn option_rows(positions: &[Position], today: NaiveDate) -> Vec<OptionPositionRow> {
    let mut rows: Vec<OptionPositionRow> = positions
        .iter()
        .filter(|p| {
            (p.instrument_type == SecurityType::Option || parse_osi(&p.symbol).is_some())
                && !p.quantity.is_zero()
        })
        .map(|p| {
            let fields = parse_osi(&p.symbol);
            let days = fields.map(|f| (f.expiry - today).num_days());
            let upcoming = matches!(days, Some(d) if (0..=UPCOMING_DAYS).contains(&d));
            OptionPositionRow {
                position: p.clone(),
                expiry: fields.map(|f| f.expiry),
                option_type: fields.map(|f| {
                    if f.call {
                        OptionKind::Call
                    } else {
                        OptionKind::Put
                    }
                }),
                strike: fields.map(|f| f.strike),
                days_to_expiry: days,
                upcoming,
                underlying_price: None,
                moneyness: None,
                // Until `flag_upcoming` finds a price.
                unpriced: upcoming,
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        let ka = (a.expiry.is_none(), a.expiry);
        let kb = (b.expiry.is_none(), b.expiry);
        ka.cmp(&kb)
            .then_with(|| a.position.symbol.cmp(&b.position.symbol))
    });
    rows
}

/// Fills `underlying_price` and `moneyness` on the upcoming rows from `prices` (by
/// underlying instrument id) and clears their `unpriced`. Rows without a price stay
/// unflagged and `unpriced`.
pub fn flag_upcoming(rows: &mut [OptionPositionRow], prices: &HashMap<String, Decimal>) {
    for row in rows.iter_mut().filter(|r| r.upcoming) {
        let (Some(kind), Some(strike)) = (row.option_type, row.strike) else {
            continue;
        };
        let Some(price) = row
            .position
            .underlying_instrument_id
            .as_ref()
            .and_then(|id| prices.get(id))
        else {
            continue;
        };
        row.underlying_price = Some(*price);
        row.moneyness = moneyness(kind == OptionKind::Call, strike, *price);
        row.unpriced = false;
    }
}

/// The Options screen's data for `account_id`: one `GET …/positions` (all pages) and, when
/// a held contract expires within [`UPCOMING_DAYS`], one `GET /v1/market-data/snapshot` for
/// those underlyings. A failed snapshot doesn't fail the call (`prices_unavailable`).
/// Read-only: never touches an order or an instruction.
pub async fn option_positions(
    api: &dyn ClearStreetApi,
    account_id: i64,
    now: DateTime<Utc>,
) -> Result<OptionPositions, AppError> {
    let positions = fetch_positions(api, account_id).await?;
    let today = new_york_local(now).date();
    let mut rows = option_rows(&positions, today);
    let ids: Vec<String> = rows
        .iter()
        .filter(|r| r.upcoming)
        .filter_map(|r| r.position.underlying_instrument_id.clone())
        .filter(|id| !id.is_empty())
        .collect();
    let mut prices_unavailable = false;
    if !ids.is_empty() {
        match fetch_snapshots(api, &ids).await {
            Ok(snapshots) => {
                let prices: HashMap<String, Decimal> = snapshots
                    .iter()
                    .filter_map(|s| snapshot_price(s).map(|p| (s.instrument_id.clone(), p)))
                    .collect();
                flag_upcoming(&mut rows, &prices);
            }
            Err(e) => {
                tracing::warn!(
                    error = %e.message,
                    request_id = e.request_id.as_deref().unwrap_or(""),
                    "couldn't price underlyings for the Options screen"
                );
                prices_unavailable = true;
            }
        }
    }
    Ok(OptionPositions {
        today,
        positions: rows,
        prices_unavailable,
    })
}

pub type Notify = Arc<dyn Fn(&str) + Send + Sync>;
pub type Enabled = Arc<dyn Fn() -> bool + Send + Sync>;

/// `kv` key holding the New York date (YYYY-MM-DD) of the last **complete** check for
/// `account_id` (every expiring contract was priced).
pub fn kv_done_key(account_id: i64) -> String {
    format!("{KV_LAST_DATE}:{account_id}")
}

/// `kv` key holding the contracts already notified today for `account_id`
/// (`{"date":"YYYY-MM-DD","symbols":["<exact OSI>", …]}`).
pub fn kv_notified_key(account_id: i64) -> String {
    format!("{KV_NOTIFIED}:{account_id}")
}

/// Prefix of [`kv_notified_key`].
pub const KV_NOTIFIED: &str = "expiry_reminded";

/// What was notified on one New York day (persisted, so a restart doesn't repeat it).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Notified {
    date: Option<NaiveDate>,
    symbols: BTreeSet<String>,
}

impl Notified {
    /// The symbols notified on `today` (an older day counts as none).
    fn on(&self, today: NaiveDate) -> BTreeSet<String> {
        if self.date == Some(today) {
            self.symbols.clone()
        } else {
            BTreeSet::new()
        }
    }
}

/// One account's reminder state.
#[derive(Debug, Clone, Default)]
struct AccountDay {
    /// The last New York day whose check finished with every contract priced.
    done: Option<NaiveDate>,
    notified: Notified,
}

#[derive(Default)]
struct State {
    /// Loaded from `kv` on first use, per account.
    accounts: HashMap<i64, AccountDay>,
    /// Accounts with a check in flight.
    running: HashSet<i64>,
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

    async fn kv_read(&self, key: String) -> Option<String> {
        let db = self.db.clone();
        match tokio::task::spawn_blocking(move || db::kv_get(&db, &key)).await {
            Ok(Ok(v)) => v,
            Ok(Err(e)) => {
                tracing::warn!(error = %e.message, "couldn't read expiry reminder state");
                None
            }
            Err(e) => {
                tracing::warn!(error = %e, "couldn't read expiry reminder state");
                None
            }
        }
    }

    async fn kv_write(&self, key: String, value: String) {
        let db = self.db.clone();
        match tokio::task::spawn_blocking(move || db::kv_set(&db, &key, &value)).await {
            Ok(Ok(())) => {}
            // Memory still holds the state, so this run doesn't remind twice.
            Ok(Err(e)) => {
                tracing::warn!(error = %e.message, "couldn't store expiry reminder state")
            }
            Err(e) => tracing::warn!(error = %e, "couldn't store expiry reminder state"),
        }
    }

    /// The account's state, read from `kv` the first time. The pre-account key
    /// [`KV_LAST_DATE`] (no suffix) is not read: it doesn't say which account it was for.
    async fn account_day(&self, account_id: i64) -> AccountDay {
        if let Some(day) = self.lock().accounts.get(&account_id) {
            return day.clone();
        }
        let done = self
            .kv_read(kv_done_key(account_id))
            .await
            .and_then(|s| NaiveDate::parse_from_str(&s, "%Y-%m-%d").ok());
        let notified = self
            .kv_read(kv_notified_key(account_id))
            .await
            .and_then(|s| serde_json::from_str::<Notified>(&s).ok())
            .unwrap_or_default();
        let day = AccountDay { done, notified };
        self.lock()
            .accounts
            .entry(account_id)
            .or_insert(day)
            .clone()
    }

    async fn record_notified(&self, account_id: i64, today: NaiveDate, symbols: &[String]) {
        let notified = {
            let mut st = self.lock();
            let day = st.accounts.entry(account_id).or_default();
            if day.notified.date != Some(today) {
                day.notified = Notified {
                    date: Some(today),
                    symbols: BTreeSet::new(),
                };
            }
            day.notified.symbols.extend(symbols.iter().cloned());
            day.notified.clone()
        };
        match serde_json::to_string(&notified) {
            Ok(json) => self.kv_write(kv_notified_key(account_id), json).await,
            Err(e) => tracing::warn!(error = %e, "couldn't encode expiry reminder state"),
        }
    }

    async fn mark_done(&self, account_id: i64, today: NaiveDate) {
        self.lock().accounts.entry(account_id).or_default().done = Some(today);
        self.kv_write(
            kv_done_key(account_id),
            today.format("%Y-%m-%d").to_string(),
        )
        .await;
    }

    /// One check of `account_id`'s `positions` at `now`. Returns the messages it notified
    /// (tests).
    ///
    /// Contracts already notified today (for this account) are never notified again. The
    /// day is marked done only when every expiring contract's underlying had a price;
    /// otherwise the next poll checks again (and notifies only the contracts still new).
    pub async fn check(
        &self,
        account_id: i64,
        positions: &[Position],
        now: DateTime<Utc>,
    ) -> Vec<String> {
        if !(self.enabled)() {
            return vec![];
        }
        let day = self.account_day(account_id).await;
        let Some(today) = due(now, day.done) else {
            return vec![];
        };
        let expiring = expiring_today(positions, today);
        if expiring.is_empty() {
            return vec![];
        }
        if !self.lock().running.insert(account_id) {
            return vec![];
        }
        let already = day.notified.on(today);
        let ids: Vec<String> = expiring.iter().map(|e| e.underlying_id.clone()).collect();
        let fetched = fetch_snapshots(self.api.as_ref(), &ids).await;
        let out = match fetched {
            Ok(snapshots) => {
                let prices: HashMap<String, Decimal> = snapshots
                    .iter()
                    .filter_map(|s| snapshot_price(s).map(|p| (s.instrument_id.clone(), p)))
                    .collect();
                let unpriced = expiring
                    .iter()
                    .filter(|e| !prices.contains_key(&e.underlying_id))
                    .count();
                let fresh: Vec<Expiring> = expiring
                    .iter()
                    .filter(|e| !already.contains(&e.symbol))
                    .cloned()
                    .collect();
                let to_send = reminders_for(&fresh, &prices);
                let symbols: Vec<String> = to_send.iter().map(|(sym, _)| sym.clone()).collect();
                if !symbols.is_empty() {
                    self.record_notified(account_id, today, &symbols).await;
                }
                if unpriced == 0 {
                    self.mark_done(account_id, today).await;
                }
                let messages: Vec<String> = to_send.into_iter().map(|(_, m)| m).collect();
                for m in &messages {
                    (self.notify)(m);
                }
                tracing::info!(
                    account_id,
                    expiring = expiring.len(),
                    unpriced,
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
        self.lock().running.remove(&account_id);
        out
    }

    /// Called with every portfolio poll of `account_id`; runs [`Self::check`] in the
    /// background.
    pub fn on_positions(self: &Arc<Self>, account_id: i64, positions: &[Position]) {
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
            this.check(account_id, &positions, Utc::now()).await;
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::fake_api::{AAPL_ID, ACCOUNT, FakeApi, XLE_ID, option_position};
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
        assert!(svc.check(ACCOUNT, &positions, at).await.is_empty());
        assert_eq!(db::kv_get(&db, &kv_done_key(ACCOUNT)).expect("kv"), None);

        enabled.store(true, Ordering::SeqCst);
        // Before 09:00 ET: nothing.
        assert!(
            svc.check(ACCOUNT, &positions, utc("2026-12-09T13:00:00Z"))
                .await
                .is_empty()
        );
        let first = svc.check(ACCOUNT, &positions, at).await;
        assert_eq!(first.len(), 1);
        assert_eq!(sent.lock().expect("lock").len(), 1);
        assert_eq!(
            db::kv_get(&db, &kv_done_key(ACCOUNT))
                .expect("kv")
                .as_deref(),
            Some("2026-12-09")
        );
        // Same day again → nothing.
        assert!(
            svc.check(ACCOUNT, &positions, utc("2026-12-09T18:00:00Z"))
                .await
                .is_empty()
        );

        // A restart (new service, same database) remembers the day.
        let (again, sent2) = service(api_with_aapl_at("210.00"), db.clone(), enabled);
        assert!(
            again
                .check(ACCOUNT, &positions, utc("2026-12-09T19:00:00Z"))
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
        assert!(svc.check(ACCOUNT, &positions, at).await.is_empty());
        assert_eq!(db::kv_get(&db, &kv_done_key(ACCOUNT)).expect("kv"), None);

        let (svc, sent) = service(api_with_aapl_at("200.00"), db.clone(), enabled);
        assert!(
            svc.check(ACCOUNT, &positions, at).await.is_empty(),
            "far OTM"
        );
        assert!(sent.lock().expect("lock").is_empty());
        assert_eq!(
            db::kv_get(&db, &kv_done_key(ACCOUNT))
                .expect("kv")
                .as_deref(),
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
            svc.check(ACCOUNT, &positions, utc("2026-12-09T15:00:00Z"))
                .await
                .is_empty()
        );
        assert_eq!(db::kv_get(&db, &kv_done_key(ACCOUNT)).expect("kv"), None);
    }

    fn snap(id: &str, symbol: &str, price: Option<&str>) -> serde_json::Value {
        let mut v = serde_json::json!({
            "instrument_id": id, "symbol": symbol,
            "session": { "ohlv_applicable": true },
            "short_sale_restricted": false
        });
        if let Some(p) = price {
            v["last_trade"] = serde_json::json!({ "price": p, "size": 100 });
        }
        v
    }

    #[tokio::test]
    async fn another_account_the_same_day_is_still_reminded() {
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let enabled = Arc::new(AtomicBool::new(true));
        let (svc, sent) = service(api_with_aapl_at("210.00"), db.clone(), enabled);
        let positions = vec![pos("AAPL  261209C00200000", "1", true)];
        let other = ACCOUNT + 1;
        let at = utc("2026-12-09T15:00:00Z");

        assert_eq!(svc.check(ACCOUNT, &positions, at).await.len(), 1);
        // Same contract held in the other account: reminded there too, once.
        assert_eq!(svc.check(other, &positions, at).await.len(), 1);
        assert!(svc.check(other, &positions, at).await.is_empty());
        assert!(svc.check(ACCOUNT, &positions, at).await.is_empty());
        assert_eq!(sent.lock().expect("lock").len(), 2);
        assert_eq!(
            db::kv_get(&db, &kv_done_key(other)).expect("kv").as_deref(),
            Some("2026-12-09")
        );
        // The legacy, account-less key is neither read nor written.
        assert_eq!(db::kv_get(&db, KV_LAST_DATE).expect("kv"), None);
        db::kv_set(&db, KV_LAST_DATE, "2026-12-10").expect("kv");
        let (svc, sent) = service(
            api_with_aapl_at("210.00"),
            db.clone(),
            Arc::new(AtomicBool::new(true)),
        );
        let next_day = vec![pos("AAPL  261210C00200000", "1", true)];
        assert_eq!(
            svc.check(ACCOUNT, &next_day, utc("2026-12-10T15:00:00Z"))
                .await
                .len(),
            1
        );
        assert_eq!(sent.lock().expect("lock").len(), 1);
    }

    #[tokio::test]
    async fn missing_price_leaves_the_day_open_without_renotifying() {
        let db = Arc::new(Db::open_in_memory().expect("db"));
        let enabled = Arc::new(AtomicBool::new(true));
        let mut xle_call = pos("XLE   261209C00090000", "1", true);
        xle_call.underlying_instrument_id = Some(XLE_ID.to_string());
        let positions = vec![pos("AAPL  261209C00200000", "1", true), xle_call];
        let at = utc("2026-12-09T15:00:00Z");

        // XLE has a snapshot but neither a last trade nor a midpoint.
        let api = FakeApi::new().with_snapshots(vec![
            snap(AAPL_ID, "AAPL", Some("210.00")),
            snap(XLE_ID, "XLE", None),
        ]);
        let (svc, sent) = service(api, db.clone(), enabled.clone());
        assert_eq!(
            svc.check(ACCOUNT, &positions, at).await,
            vec!["AAPL  261209C00200000 expires today (ITM). Review instructions.".to_string()]
        );
        assert_eq!(db::kv_get(&db, &kv_done_key(ACCOUNT)).expect("kv"), None);
        // The next poll checks again but doesn't repeat AAPL.
        assert!(svc.check(ACCOUNT, &positions, at).await.is_empty());
        assert_eq!(sent.lock().expect("lock").len(), 1);
        assert_eq!(db::kv_get(&db, &kv_done_key(ACCOUNT)).expect("kv"), None);

        // After a restart (state from kv), XLE now has a price: only XLE is notified and
        // the day is done.
        let api = FakeApi::new().with_snapshots(vec![
            snap(AAPL_ID, "AAPL", Some("210.00")),
            snap(XLE_ID, "XLE", Some("95.00")),
        ]);
        let (svc, sent) = service(api, db.clone(), enabled);
        assert_eq!(
            svc.check(ACCOUNT, &positions, utc("2026-12-09T15:05:00Z"))
                .await,
            vec!["XLE   261209C00090000 expires today (ITM). Review instructions.".to_string()]
        );
        assert_eq!(sent.lock().expect("lock").len(), 1);
        assert_eq!(
            db::kv_get(&db, &kv_done_key(ACCOUNT))
                .expect("kv")
                .as_deref(),
            Some("2026-12-09")
        );
        assert!(
            svc.check(ACCOUNT, &positions, utc("2026-12-09T16:00:00Z"))
                .await
                .is_empty()
        );
    }

    // ---- Options screen (P8-02) ----

    fn stock(symbol: &str) -> Position {
        serde_json::from_value(crate::testing::fake_api::position(
            symbol, AAPL_ID, "10", true,
        ))
        .expect("position")
    }

    #[test]
    fn option_rows_read_the_osi_fields_and_the_seven_day_window() {
        let today = date(2026, 12, 9);
        let positions = vec![
            pos("AAPL  261217C00200000", "1", true), // +8 days → not upcoming
            pos("AAPL  261216P00190000", "-2", false), // +7 days, short → upcoming
            pos("AAPL  261209C00200000", "3", true), // today → upcoming
            pos("AAPL  261208C00200000", "1", true), // expired yesterday → not upcoming
            pos("AAPL 261210C00200000", "1", true),  // not OSI (trimmed root)
            pos("AAPL  261210C00210000", "0", true), // zero quantity → dropped
            stock("AAPL"),                           // not an option → dropped
        ];
        let rows = option_rows(&positions, today);
        let symbols: Vec<&str> = rows.iter().map(|r| r.position.symbol.as_str()).collect();
        assert_eq!(
            symbols,
            vec![
                "AAPL  261208C00200000",
                "AAPL  261209C00200000",
                "AAPL  261216P00190000",
                "AAPL  261217C00200000",
                "AAPL 261210C00200000",
            ],
            "soonest expiry first, unparsable last; symbols untouched"
        );
        let upcoming: Vec<bool> = rows.iter().map(|r| r.upcoming).collect();
        assert_eq!(upcoming, vec![false, true, true, false, false]);
        assert_eq!(rows[0].days_to_expiry, Some(-1));
        assert_eq!(rows[1].days_to_expiry, Some(0));
        assert_eq!(rows[2].days_to_expiry, Some(7));
        assert_eq!(rows[2].option_type, Some(OptionKind::Put));
        assert_eq!(rows[2].strike, Some(dec!(190)));
        assert_eq!(rows[2].expiry, Some(date(2026, 12, 16)));
        assert_eq!(rows[4].expiry, None);
        assert_eq!(rows[4].option_type, None);
        assert!(rows.iter().all(|r| r.moneyness.is_none()), "not priced yet");
        let unpriced: Vec<bool> = rows.iter().map(|r| r.unpriced).collect();
        assert_eq!(unpriced, upcoming, "only upcoming rows wait for a price");
    }

    #[test]
    fn option_rows_keep_an_osi_symbol_with_an_unrecognised_type() {
        let today = date(2026, 12, 9);
        let mut other = pos("AAPL  261211C00200000", "1", true);
        other.instrument_type = SecurityType::Other;
        let mut not_osi = pos("AAPL 261211C00200000", "1", true);
        not_osi.instrument_type = SecurityType::Other;
        let rows = option_rows(&[other, not_osi, stock("AAPL")], today);
        assert_eq!(rows.len(), 1, "only the OSI-shaped symbol is an option");
        let r = &rows[0];
        assert_eq!(
            r.position.symbol, "AAPL  261211C00200000",
            "symbol untouched"
        );
        assert_eq!(r.position.instrument_type, SecurityType::Other);
        assert_eq!(r.expiry, Some(date(2026, 12, 11)));
        assert_eq!(r.option_type, Some(OptionKind::Call));
        assert!(r.upcoming && r.unpriced);
    }

    #[test]
    fn flag_upcoming_uses_the_reminder_rule_and_skips_unpriced_rows() {
        let today = date(2026, 12, 9);
        let positions = vec![
            pos("AAPL  261211C00200000", "1", true),   // u 210 → ITM call
            pos("AAPL  261211C00214200", "1", true),   // 1.96 % → near
            pos("AAPL  261211C00250000", "1", true),   // far OTM → none
            pos("AAPL  261211P00214200", "-1", false), // short ITM put → flagged too
            pos("AAPL  270115C00200000", "1", true),   // not upcoming → never flagged
        ];
        let mut rows = option_rows(&positions, today);
        flag_upcoming(&mut rows, &HashMap::new());
        assert!(
            rows.iter()
                .all(|r| r.moneyness.is_none() && r.underlying_price.is_none())
        );

        let prices = HashMap::from([(AAPL_ID.to_string(), dec!(210))]);
        flag_upcoming(&mut rows, &prices);
        let by_symbol = |s: &str| rows.iter().find(|r| r.position.symbol == s).expect("row");
        assert_eq!(
            by_symbol("AAPL  261211C00200000").moneyness,
            Some(Moneyness::Itm)
        );
        assert_eq!(
            by_symbol("AAPL  261211C00214200").moneyness,
            Some(Moneyness::Near)
        );
        assert_eq!(by_symbol("AAPL  261211C00250000").moneyness, None);
        assert_eq!(
            by_symbol("AAPL  261211C00250000").underlying_price,
            Some(dec!(210))
        );
        assert_eq!(
            by_symbol("AAPL  261211P00214200").moneyness,
            Some(Moneyness::Itm)
        );
        let later = by_symbol("AAPL  270115C00200000");
        assert_eq!((later.moneyness, later.underlying_price), (None, None));
        assert!(!later.unpriced, "not upcoming, so never \"unpriced\"");
        assert!(
            rows.iter().filter(|r| r.upcoming).all(|r| !r.unpriced),
            "every upcoming row priced, including the far-OTM one"
        );
    }

    #[test]
    fn flag_upcoming_marks_rows_it_cannot_price() {
        let today = date(2026, 12, 9);
        let mut no_id = pos("AAPL  261211C00200000", "1", true);
        no_id.underlying_instrument_id = None;
        let mut other = pos("XLE   261211C00090000", "1", true);
        other.underlying_instrument_id = Some(XLE_ID.to_string());
        let priced_far_otm = pos("AAPL  261211C00250000", "1", true);
        let mut rows = option_rows(&[no_id, other, priced_far_otm], today);
        // AAPL priced; XLE missing from the response; the first row has no underlying id.
        let prices = HashMap::from([(AAPL_ID.to_string(), dec!(210))]);
        flag_upcoming(&mut rows, &prices);
        let by_symbol = |s: &str| rows.iter().find(|r| r.position.symbol == s).expect("row");

        let far = by_symbol("AAPL  261211C00250000");
        assert_eq!(
            (far.moneyness, far.unpriced),
            (None, false),
            "priced, far OTM"
        );
        for s in ["AAPL  261211C00200000", "XLE   261211C00090000"] {
            let r = by_symbol(s);
            assert!(r.unpriced, "{s} has no price");
            assert_eq!((r.moneyness, r.underlying_price), (None, None));
        }
    }

    #[tokio::test]
    async fn option_positions_prices_upcoming_underlyings_once_and_serialises_strings() {
        let api = api_with_aapl_at("210.00").with_positions(vec![
            option_position(
                "AAPL  261211C00200000",
                "3f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a51",
                "2",
                true,
            ),
            option_position(
                "AAPL  261211P00205000",
                "3f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a52",
                "1",
                true,
            ),
            option_position(
                "AAPL  270115C00250000",
                "3f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a53",
                "1",
                true,
            ),
            crate::testing::fake_api::position("AAPL", AAPL_ID, "10", true),
        ]);
        let out = option_positions(&api, ACCOUNT, utc("2026-12-09T15:00:00Z"))
            .await
            .expect("ok");
        assert_eq!(out.today, date(2026, 12, 9));
        assert!(!out.prices_unavailable);
        assert_eq!(out.positions.len(), 3, "the stock is left out");
        assert_eq!(out.positions[0].moneyness, Some(Moneyness::Itm));
        assert_eq!(out.positions[1].moneyness, None, "2.4 % OTM put");
        assert!(!out.positions[2].upcoming);

        // Read-only: GETs only, and one snapshot request for the upcoming underlyings.
        let calls = api.calls();
        assert!(calls.iter().all(|c| c.method == reqwest::Method::GET));
        let snaps = api.calls_to(reqwest::Method::GET, "/market-data/snapshot");
        assert_eq!(snaps.len(), 1);
        assert!(
            snaps[0]
                .query
                .iter()
                .any(|(k, v)| k == "instrument_ids" && v == AAPL_ID),
            "AAPL asked for once: {:?}",
            snaps[0].query
        );

        let json = serde_json::to_value(&out).expect("json");
        assert_eq!(json["today"], "2026-12-09");
        assert_eq!(json["pricesUnavailable"], false);
        let first = &json["positions"][0];
        assert_eq!(first["position"]["symbol"], "AAPL  261211C00200000");
        assert_eq!(first["position"]["quantity"], "2");
        assert_eq!(first["expiry"], "2026-12-11");
        assert_eq!(first["optionType"], "CALL");
        assert_eq!(first["strike"], "200.000");
        assert_eq!(first["daysToExpiry"], 2);
        assert_eq!(first["upcoming"], true);
        assert_eq!(first["underlyingPrice"], "210.00");
        assert_eq!(first["moneyness"], "ITM");
        assert_eq!(first["unpriced"], false);
        assert_eq!(json["positions"][2]["moneyness"], serde_json::Value::Null);
        assert_eq!(json["positions"][2]["unpriced"], false);
    }

    #[tokio::test]
    async fn option_positions_marks_an_underlying_without_last_or_mid_unpriced() {
        let api = FakeApi::new()
            .with_snapshots(vec![snap(AAPL_ID, "AAPL", None)])
            .with_positions(vec![option_position(
                "AAPL  261211C00200000",
                "3f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a51",
                "1",
                true,
            )]);
        let out = option_positions(&api, ACCOUNT, utc("2026-12-09T15:00:00Z"))
            .await
            .expect("ok");
        assert!(!out.prices_unavailable, "the request itself worked");
        let row = &out.positions[0];
        assert!(row.upcoming && row.unpriced);
        assert_eq!((row.moneyness, row.underlying_price), (None, None));
    }

    #[tokio::test]
    async fn option_positions_without_upcoming_expiries_sends_no_snapshot_request() {
        let api = api_with_aapl_at("210.00").with_positions(vec![option_position(
            "AAPL  270115C00250000",
            "3f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a53",
            "1",
            true,
        )]);
        let out = option_positions(&api, ACCOUNT, utc("2026-12-09T15:00:00Z"))
            .await
            .expect("ok");
        assert_eq!(out.positions.len(), 1);
        assert!(!out.prices_unavailable);
        assert!(
            api.calls_to(reqwest::Method::GET, "/market-data/snapshot")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn option_positions_survives_a_failed_snapshot() {
        let api = FakeApi::new()
            .snapshot_error(crate::error::AppError::network("down"))
            .with_positions(vec![option_position(
                "AAPL  261209C00200000",
                "3f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a51",
                "1",
                true,
            )]);
        let out = option_positions(&api, ACCOUNT, utc("2026-12-09T15:00:00Z"))
            .await
            .expect("positions still shown");
        assert!(out.prices_unavailable);
        assert!(out.positions[0].upcoming);
        assert!(out.positions[0].unpriced);
        assert_eq!(out.positions[0].moneyness, None);
    }

    #[tokio::test]
    async fn option_positions_with_no_options_is_empty() {
        let api = FakeApi::new().with_positions(vec![crate::testing::fake_api::position(
            "AAPL", AAPL_ID, "10", true,
        )]);
        let out = option_positions(&api, ACCOUNT, utc("2026-12-09T15:00:00Z"))
            .await
            .expect("ok");
        assert!(out.positions.is_empty());
        assert!(
            api.calls_to(reqwest::Method::GET, "/market-data/snapshot")
                .is_empty()
        );
    }
}
