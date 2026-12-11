//! `coach_monthly_review`: a finished month of the user's journal, streamed and kept per month
//! (N6 decisions). Rust counts the habits itself and sends the counts as figures, so the
//! review can describe them ("3 of your 4 sells happened on down days") without inventing a
//! number. The model only describes them; it never grades (UI_SPEC §10.13).

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Datelike, Duration, NaiveDate, NaiveTime, Utc};
use rust_decimal::Decimal;
use serde_json::json;

use super::invalid;
use crate::clearstreet::models::PortfolioHistoryResponse;
use crate::coach::answer::{FigureFormat, Source};
use crate::coach::context::{
    CoachScreenContext, Evidence, RouteData, Scope, Screen, Untrusted, label,
};
use crate::coach::gate::MSG_BAD_MONTH;
use crate::coach::route::CoachRoute;
use crate::coach::run::{CachePolicy, Output, RunRequest};
use crate::coach::settings::RouteSettings;
use crate::coach::spend::is_month;
use crate::commands::accounts::new_york_date;
use crate::db::{self, JournalKind, JournalRow};
use crate::error::AppError;
use crate::guided::facts::{FactKind, FactLevel, PretradeFact};
use crate::guided::journal::{Outcome, TradeReason};
use crate::history::DailyCloseRow;
use crate::mode::Money;
use crate::orders::draft::parse_decimal;
use crate::paper::engine::new_york_to_utc;

pub const MSG_NOT_FINISHED: &str = "You can review a month once it has ended.";
pub const MSG_BEFORE_JOURNAL: &str = "There's nothing in your journal from that month.";
/// Entries of the month sent with their words; the counts cover all of them.
pub const MAX_ENTRIES: usize = 60;
/// A finished month doesn't change, but the plan, the model or a refresh can replace it.
const KEEP_DAYS: i64 = 365;
/// A recorded close older than this many calendar days before a trade's day says nothing
/// about that day's move (a long weekend plus a holiday is 4).
const CLOSE_MAX_AGE_DAYS: i64 = 5;

/// The reasons in the order the trade flow offers them.
const REASONS: [TradeReason; 8] = [
    TradeReason::CorePlan,
    TradeReason::LongTermBelief,
    TradeReason::Rebalancing,
    TradeReason::Recommended,
    TradeReason::GoingUpFast,
    TradeReason::NeedCash,
    TradeReason::ThesisChanged,
    TradeReason::Other,
];

/// A checked "YYYY-MM": a whole New York month that has ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Month {
    pub first: NaiveDate,
}

impl Month {
    /// `validation` `details.month` for a bad or unfinished month. `today` is New York's.
    pub fn parse(text: &str, today: NaiveDate) -> Result<Self, AppError> {
        let first = is_month(text)
            .then(|| NaiveDate::parse_from_str(&format!("{text}-01"), "%Y-%m-%d").ok())
            .flatten()
            .ok_or_else(|| invalid("month", MSG_BAD_MONTH))?;
        let this_month = today.with_day(1).unwrap_or(today);
        if first >= this_month {
            return Err(invalid("month", MSG_NOT_FINISHED));
        }
        Ok(Self { first })
    }

    pub fn next(self) -> NaiveDate {
        // The first of a month plus 31 days is always in the next one.
        let later = self.first + Duration::days(31);
        later.with_day(1).unwrap_or(later)
    }

    pub fn last(self) -> NaiveDate {
        self.next().pred_opt().unwrap_or(self.first)
    }

    /// New York midnight at its start and at the start of the next one (exclusive).
    pub fn bounds(self) -> (DateTime<Utc>, DateTime<Utc>) {
        (
            new_york_to_utc(self.first, NaiveTime::MIN),
            new_york_to_utc(self.next(), NaiveTime::MIN),
        )
    }

    pub fn key(self) -> String {
        self.first.format("%Y-%m").to_string()
    }

    /// "November 2026".
    pub fn name(self) -> String {
        self.first.format("%B %Y").to_string()
    }

    /// Days of local closes to read so the day before the month's first trade is there.
    pub fn close_days(self, today: NaiveDate) -> i64 {
        ((today - self.first).num_days() + 8).clamp(2, crate::history::MAX_DAYS)
    }
}

/// What the app counted in one month of the journal.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Habits {
    pub trades: usize,
    pub buys: usize,
    pub sells: usize,
    pub notes: usize,
    /// Trades whose order was never sent (the dialog was declined or the send failed).
    pub not_sent: usize,
    /// Sells for which the day's move is known, and those on a day the price was down.
    pub sells_day_known: usize,
    pub sells_on_down_days: usize,
    pub buys_day_known: usize,
    pub buys_on_up_days: usize,
    /// Trades the app's checks said were over a plan limit (`over_limit`, `core_over_target`).
    pub over_plan_limits: usize,
    /// Trades with any warning or block from the app's checks.
    pub with_warnings: usize,
    /// Trades without a note in the user's own words.
    pub without_own_words: usize,
    /// New York days with at least one trade, and the most trades on one day.
    pub trading_days: usize,
    pub busiest_day: usize,
    pub by_reason: Vec<(TradeReason, usize)>,
}

/// The reason of a row; an unknown one is "Other".
fn reason_of(row: &JournalRow) -> Option<TradeReason> {
    let reason = row.reason.as_deref()?;
    Some(serde_json::from_value(json!(reason)).unwrap_or(TradeReason::Other))
}

fn facts_of(row: &JournalRow) -> Vec<PretradeFact> {
    serde_json::from_str(&row.facts_json).unwrap_or_default()
}

/// Whether the price was below (`Less`) or above (`Greater`) the last close before the trade's
/// day. The app's own day-move checks come first; then the price at the time against the
/// recorded closes. `None` when neither says, or the last close is too old to tell.
fn day_move(
    row: &JournalRow,
    facts: &[PretradeFact],
    closes: &BTreeMap<String, Vec<DailyCloseRow>>,
) -> Option<Ordering> {
    if facts.iter().any(|f| f.kind == FactKind::PanicSell) {
        return Some(Ordering::Less);
    }
    if facts.iter().any(|f| f.kind == FactKind::Chasing) {
        return Some(Ordering::Greater);
    }
    let price = parse_decimal(row.price_at_time.as_deref()?)?;
    let day = new_york_date(row.created_at);
    let before = closes.get(row.instrument_id.as_deref()?)?;
    let last = before
        .iter()
        .filter(|c| c.date < day)
        .max_by_key(|c| c.date)?;
    let recent = day - last.date <= Duration::days(CLOSE_MAX_AGE_DAYS);
    (recent && last.close > Decimal::ZERO).then(|| price.cmp(&last.close))
}

/// Counts the habits of `rows` (one month, one kind of money).
pub fn habits(rows: &[JournalRow], closes: &BTreeMap<String, Vec<DailyCloseRow>>) -> Habits {
    let mut h = Habits::default();
    let mut per_day: BTreeMap<NaiveDate, usize> = BTreeMap::new();
    let mut reasons: BTreeMap<&'static str, usize> = BTreeMap::new();
    for row in rows {
        if row.kind == JournalKind::Note {
            h.notes += 1;
            continue;
        }
        h.trades += 1;
        *per_day.entry(new_york_date(row.created_at)).or_default() += 1;
        if row.outcome.map(Outcome::from) == Some(Outcome::NotSent) {
            h.not_sent += 1;
        }
        if let Some(reason) = reason_of(row) {
            *reasons.entry(reason.as_str()).or_default() += 1;
        }
        let words = [&row.reason_note, &row.note, &row.outcome_note];
        if !words
            .iter()
            .any(|w| w.as_deref().is_some_and(|w| !w.trim().is_empty()))
        {
            h.without_own_words += 1;
        }
        let facts = facts_of(row);
        let over = [FactKind::OverLimit, FactKind::CoreOverTarget];
        if facts.iter().any(|f| over.contains(&f.kind)) {
            h.over_plan_limits += 1;
        }
        if facts.iter().any(|f| f.level != FactLevel::Ok) {
            h.with_warnings += 1;
        }
        let moved = day_move(row, &facts, closes);
        match row.side.as_deref() {
            Some("BUY") => {
                h.buys += 1;
                h.buys_day_known += usize::from(moved.is_some());
                h.buys_on_up_days += usize::from(moved == Some(Ordering::Greater));
            }
            Some("SELL") => {
                h.sells += 1;
                h.sells_day_known += usize::from(moved.is_some());
                h.sells_on_down_days += usize::from(moved == Some(Ordering::Less));
            }
            _ => {}
        }
    }
    h.trading_days = per_day.len();
    h.busiest_day = per_day.values().copied().max().unwrap_or(0);
    h.by_reason = REASONS
        .iter()
        .filter_map(|r| Some((*r, *reasons.get(r.as_str())?)))
        .collect();
    h
}

/// The instruments of the month's trades, for their recorded closes.
pub fn traded_instruments(rows: &[JournalRow]) -> BTreeSet<String> {
    rows.iter()
        .filter(|r| r.kind == JournalKind::Trade)
        .filter_map(|r| r.instrument_id.clone())
        .collect()
}

/// The month's entries (newest first, as read) and the counts. The portfolio history is added
/// later with [`add_history`], when the request runs.
pub fn request(
    settings: RouteSettings,
    month: Month,
    refresh: bool,
    scope: &Scope,
    rows: &[JournalRow],
    closes: &BTreeMap<String, Vec<DailyCloseRow>>,
    now: DateTime<Utc>,
) -> RunRequest {
    RunRequest {
        route: CoachRoute::MonthlyReview,
        model: settings.model,
        effort: settings.effort,
        question: None,
        history: vec![],
        screen: Some(CoachScreenContext {
            screen: Screen::Journal,
            instrument_id: None,
            guided_plan_id: None,
            term_id: None,
            lesson_id: None,
        }),
        data: data(month, scope, rows, closes, now),
        output: Output::Text,
        cache: Some(CachePolicy {
            input: json!({ "month": month.key() }),
            as_of_date: None,
            ttl: Duration::days(KEEP_DAYS),
            refresh,
        }),
    }
}

fn data(
    month: Month,
    scope: &Scope,
    rows: &[JournalRow],
    closes: &BTreeMap<String, Vec<DailyCloseRow>>,
    now: DateTime<Utc>,
) -> RouteData {
    let as_of = db::ts(now);
    let mut data = RouteData::default();
    let title = format!("Your journal in {}", month.name());
    data.add(scope, Source::Journal, &title, as_of.clone(), |e| {
        e.set("month", json!(month.key()));
        e.set("first_day", json!(month.first.to_string()));
        e.set("last_day", json!(month.last().to_string()));
        e.set("money", json!(scope.money));
        e.set("entries_in_month", json!(rows.len()));
        let mut entries = Vec::new();
        // Oldest first reads like the month went.
        let sent = rows.iter().take(MAX_ENTRIES).rev();
        for (i, row) in sent.enumerate() {
            entries.push(entry(e, i + 1, row));
        }
        e.set("entries", json!(entries));
        if rows.len() > MAX_ENTRIES {
            e.set("older_entries_left_out", json!(rows.len() - MAX_ENTRIES));
        }
        if scope.money == Money::Practice {
            e.set(
                "portfolio_history",
                json!("The app keeps no portfolio history for practice money."),
            );
        }
    });
    let h = habits(rows, closes);
    data.add(
        scope,
        Source::Journal,
        "Habits the app counted",
        as_of,
        |e| {
            write_habits(e, &h);
        },
    );
    data
}

/// One entry: date, what, reason, outcome, and the user's words in their wrapper.
fn entry(e: &mut Evidence<'_>, n: usize, row: &JournalRow) -> serde_json::Value {
    let day = new_york_date(row.created_at).to_string();
    let mut out = json!({ "entry": n, "date": day });
    if let Some(symbol) = &row.symbol {
        out["symbol"] = json!(label(symbol, 40));
    }
    out["kind"] = match (row.kind, row.side.as_deref()) {
        (JournalKind::Trade, Some("BUY")) => json!("buy"),
        (JournalKind::Trade, Some("SELL")) => json!("sell"),
        _ => json!("note"),
    };
    if let Some(reason) = reason_of(row) {
        out["reason"] = json!(reason.label());
    }
    if let Some(outcome) = row.outcome {
        out["outcome"] = json!(Outcome::from(outcome));
    }
    let words = [&row.reason_note, &row.note, &row.outcome_note];
    let words: Vec<&str> = words.into_iter().flatten().map(String::as_str).collect();
    if words.iter().any(|w| !w.trim().is_empty()) {
        let intro = format!("What the user wrote in entry {n}:");
        e.untrusted(&intro, Untrusted::Journal, &day, &words.join("\n"));
    }
    out
}

fn write_habits(e: &mut Evidence<'_>, h: &Habits) {
    let counts = [
        ("trades", h.trades, "trades in the month"),
        ("buys", h.buys, "buys in the month"),
        ("sells", h.sells, "sells in the month"),
        ("notes", h.notes, "notes without a trade"),
        ("not_sent", h.not_sent, "trades never sent"),
        (
            "sells_day_known",
            h.sells_day_known,
            "sells with the day's move known",
        ),
        (
            "sells_on_down_days",
            h.sells_on_down_days,
            "sells on a down day",
        ),
        (
            "buys_day_known",
            h.buys_day_known,
            "buys with the day's move known",
        ),
        ("buys_on_up_days", h.buys_on_up_days, "buys on an up day"),
        (
            "over_plan_limits",
            h.over_plan_limits,
            "trades over a plan limit",
        ),
        (
            "with_warnings",
            h.with_warnings,
            "trades the app's checks warned about",
        ),
        (
            "without_own_words",
            h.without_own_words,
            "trades without a note",
        ),
        ("trading_days", h.trading_days, "days with a trade"),
        ("busiest_day", h.busiest_day, "most trades on one day"),
    ];
    for (key, n, name) in counts {
        let figure = count(e, &format!("habit:{key}"), n, name);
        e.set(key, figure);
    }
    let reasons: Vec<_> = h
        .by_reason
        .iter()
        .map(|(reason, n)| {
            let id = format!("habit:reason:{}", reason.as_str());
            let name = format!("trades with the reason \"{}\"", reason.label());
            json!({ "reason": reason.label(), "trades": count(e, &id, *n, &name) })
        })
        .collect();
    e.set("trades_by_reason", json!(reasons));
    e.set(
        "how_counted",
        json!(
            "A down or up day compares the price when the trade was prepared with the last \
               recorded close before that day, or uses the app's own check of the day's move. \
               Days the app had no price for are not counted either way."
        ),
    );
}

fn count(e: &mut Evidence<'_>, id: &str, n: usize, name: &str) -> serde_json::Value {
    e.figure(id, n.to_string(), FigureFormat::Text, name)
}

/// The month's portfolio value at its start and end (real money). Nothing when ClearStreet has
/// no days for it.
pub fn add_history(
    data: &mut RouteData,
    scope: &Scope,
    month: Month,
    history: PortfolioHistoryResponse,
) {
    let mut days = history.segments;
    days.retain(|d| d.date >= month.first && d.date <= month.last());
    days.sort_by_key(|d| d.date);
    let (Some(first), Some(last)) = (days.first(), days.last()) else {
        return;
    };
    let title = format!("Your portfolio in {}", month.name());
    let (first, last) = (first.clone(), last.clone());
    data.add(
        scope,
        Source::PortfolioHistory,
        &title,
        last.date.to_string(),
        |e| {
            let start = e.money(
                "month_portfolio:start",
                first.sod_equity,
                &format!("Portfolio value at the start of {}", first.date),
            );
            e.set("value_at_start", start);
            let end = e.money(
                "month_portfolio:end",
                last.eod_equity,
                &format!("Portfolio value at the end of {}", last.date),
            );
            e.set("value_at_end", end);
            e.set(
                "note",
                json!("Deposits and withdrawals are included, so a change is not a gain or loss."),
            );
        },
    );
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone;

    use super::*;
    use crate::db::{JournalMoney, JournalOutcome};
    use crate::testing::fake_reads::{APPLE, journal_row};

    fn day(d: &str) -> NaiveDate {
        d.parse().expect("date")
    }

    #[test]
    fn only_a_finished_month_in_the_right_shape_is_taken() {
        let today = day("2026-12-11");
        let first = Month::parse("2026-11", today).expect("november");
        assert_eq!(
            (first.first, first.last()),
            (day("2026-11-01"), day("2026-11-30"))
        );
        assert_eq!(
            Month::parse("2025-12", today).expect("ok").next(),
            day("2026-01-01")
        );
        for (text, message) in [
            ("2026-12", MSG_NOT_FINISHED),
            ("2027-01", MSG_NOT_FINISHED),
            ("2026-13", MSG_BAD_MONTH),
            ("2026-1", MSG_BAD_MONTH),
            ("2026-11-01", MSG_BAD_MONTH),
            ("", MSG_BAD_MONTH),
        ] {
            let err = Month::parse(text, today).expect_err(text);
            assert_eq!(
                err.details.as_ref().map(|d| d["month"].as_str()),
                Some(message)
            );
        }
    }

    #[test]
    fn the_month_is_new_york_time() {
        let (from, to) = Month::parse("2026-11", day("2026-12-11"))
            .expect("ok")
            .bounds();
        let at = |y, m, d, h| Utc.with_ymd_and_hms(y, m, d, h, 0, 0).single().expect("t");
        // EDT until 1 November, EST after.
        assert_eq!((from, to), (at(2026, 11, 1, 4), at(2026, 12, 1, 5)));
    }

    fn trade(side: &str, reason: &str, at: &str, price: &str, facts: &str) -> JournalRow {
        JournalRow {
            side: Some(side.into()),
            reason: Some(reason.into()),
            reason_note: None,
            price_at_time: Some(price.into()),
            facts_json: facts.into(),
            created_at: at.parse().expect("time"),
            ..journal_row(JournalMoney::Real, "AAPL", APPLE, "")
        }
    }

    fn close(d: &str, c: i64) -> DailyCloseRow {
        DailyCloseRow {
            date: day(d),
            close: Decimal::from(c),
            source: "previous_close",
        }
    }

    #[test]
    fn habit_counts() {
        let panic = r#"[{"kind":"panic_sell","level":"warn","figures":{"pct":"6"}}]"#;
        let over = r#"[{"kind":"over_limit","level":"warn","figures":{}},
                       {"kind":"cash_after","level":"ok","figures":{}}]"#;
        let fine = r#"[{"kind":"fits_plan","level":"ok","figures":{}}]"#;
        let mut noted = trade("BUY", "core_plan", "2026-11-03T15:00:00Z", "105", fine);
        noted.reason_note = Some("For the long run.".into());
        let mut not_sent = trade("SELL", "need_cash", "2026-11-20T15:00:00Z", "1", "[]");
        not_sent.outcome = Some(JournalOutcome::NotSent);
        not_sent.instrument_id = Some("no-closes".into());
        let note = JournalRow {
            kind: JournalKind::Note,
            side: None,
            reason: None,
            ..journal_row(JournalMoney::Real, "AAPL", APPLE, "A thought.")
        };
        let rows = [
            noted,
            // Down from the close of the 2nd: a down day.
            trade("SELL", "need_cash", "2026-11-04T15:00:00Z", "99", "[]"),
            // The app's own check says down, whatever the closes say.
            trade(
                "SELL",
                "going_up_fast",
                "2026-11-04T16:00:00Z",
                "150",
                panic,
            ),
            // Up: not a down day.
            trade("SELL", "rebalancing", "2026-11-09T15:00:00Z", "130", "[]"),
            not_sent,
            trade("BUY", "going_up_fast", "2026-11-09T18:00:00Z", "131", over),
            trade("BUY", "mystery", "2026-11-09T19:00:00Z", "100", "not json"),
            note,
        ];
        let closes = BTreeMap::from([(
            APPLE.to_owned(),
            vec![close("2026-11-02", 100), close("2026-11-06", 120)],
        )]);
        let h = habits(&rows, &closes);
        assert_eq!(
            h,
            Habits {
                trades: 7,
                buys: 3,
                sells: 4,
                notes: 1,
                not_sent: 1,
                sells_day_known: 3,
                sells_on_down_days: 2,
                buys_day_known: 3,
                buys_on_up_days: 2,
                over_plan_limits: 1,
                with_warnings: 2,
                without_own_words: 6,
                trading_days: 4,
                busiest_day: 3,
                by_reason: vec![
                    (TradeReason::CorePlan, 1),
                    (TradeReason::Rebalancing, 1),
                    (TradeReason::GoingUpFast, 2),
                    (TradeReason::NeedCash, 2),
                    (TradeReason::Other, 1),
                ],
            }
        );
        assert_eq!(habits(&[], &closes), Habits::default());
        assert_eq!(traded_instruments(&rows).len(), 2);
    }

    #[test]
    fn a_close_more_than_5_days_old_leaves_the_days_move_unknown() {
        let closes = BTreeMap::from([(APPLE.to_owned(), vec![close("2026-11-02", 100)])]);
        let sell = |at: &str| trade("SELL", "need_cash", at, "90", "[]");
        let move_on = |at: &str| day_move(&sell(at), &[], &closes);
        // 5 days after the close: still known.
        assert_eq!(move_on("2026-11-07T15:00:00Z"), Some(Ordering::Less));
        // 6 days after: unknown, and not counted as a down day.
        assert_eq!(move_on("2026-11-08T15:00:00Z"), None);
        let h = habits(&[sell("2026-11-20T15:00:00Z")], &closes);
        assert_eq!(
            (h.sells, h.sells_day_known, h.sells_on_down_days),
            (1, 0, 0)
        );
        // The app's own check doesn't need a close.
        let panic = [PretradeFact {
            kind: FactKind::PanicSell,
            level: FactLevel::Warn,
            figures: BTreeMap::new(),
        }];
        assert_eq!(
            day_move(&sell("2026-11-20T15:00:00Z"), &panic, &closes),
            Some(Ordering::Less)
        );
    }
}
