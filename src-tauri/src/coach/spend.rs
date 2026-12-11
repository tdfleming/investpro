//! What the coach costs (SAFETY.md C-10): the price table, the worst case reserved before a
//! request, the real cost after it, and the `coach_usage` rows both are kept in.
//!
//! A request's row is written **before** it is sent, with its worst-case cost and
//! `stop_reason` `reserved`, in the same transaction that checks the cap. So calls running
//! at the same time see each other's reservations and can't pass the cap together, and an
//! app that stops mid-request still counts it. [`super::gate`] is the only user.

use std::collections::BTreeMap;
use std::str::FromStr;

use chrono::{DateTime, FixedOffset, Utc};
use rusqlite::{Transaction, params};
use rust_decimal::{Decimal, RoundingStrategy};
use serde::Serialize;
use serde_json::Value;

use super::api::{CoachError, MessagesResponse, TokenCounts};
use super::route::CoachRoute;
use crate::checked;
use crate::db::{self, Db};
use crate::error::AppError;

/// `stop_reason` of a row whose request hasn't finished.
const RESERVED: &str = "reserved";
/// `stop_reason` of a row whose request was dropped, or cut short by the app stopping.
const UNSETTLED: &str = "unsettled";

/// Body sizes above this are counted by the API (free) instead of estimated (C-10).
pub const COUNT_TOKENS_ABOVE: usize = 20_000;

// ---------------------------------------------------------------------------------------
// Prices
// ---------------------------------------------------------------------------------------

/// Thousandths of a USD per 1M tokens (PLAN.md §3 price table).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Prices {
    input: i64,
    output: i64,
    cache_write: i64,
    cache_read: i64,
}

const fn prices(input: i64, output: i64, cache_write: i64, cache_read: i64) -> Prices {
    Prices {
        input,
        output,
        cache_write,
        cache_read,
    }
}

const OPUS_5_5: Prices = prices(4_000, 20_000, 5_000, 200);
const SONNET_5_5: Prices = prices(2_000, 10_000, 2_500, 100);
const HAIKU_5_5: Prices = prices(100, 500, 125, 10);
const HAIKU_5_5_LONG: Prices = prices(500, 2_500, 625, 50);
/// The models a refusal can fall back to; they can't be requested.
const OPUS_5_AND_4_8: Prices = prices(5_000, 25_000, 6_250, 500);
const SONNET_5: Prices = prices(2_000, 10_000, 2_500, 200);
/// The highest price in every column, for a model that isn't in the table.
const DEAREST: Prices = OPUS_5_AND_4_8;

/// Haiku 5.5 requests over this many input tokens, cache reads and writes included, pay
/// the higher prices for the whole request.
const HAIKU_LONG_PROMPT: u64 = 100_000;

fn prices_of(model: &str, input_tokens: u64) -> Prices {
    match model {
        "claude-opus-5-5" => OPUS_5_5,
        "claude-sonnet-5-5" => SONNET_5_5,
        "claude-haiku-5-5" if input_tokens > HAIKU_LONG_PROMPT => HAIKU_5_5_LONG,
        "claude-haiku-5-5" => HAIKU_5_5,
        "claude-opus-5" | "claude-opus-4-8" => OPUS_5_AND_4_8,
        "claude-sonnet-5" => SONNET_5,
        _ => {
            let model = super::api::short_code(&Value::from(model));
            tracing::warn!(?model, "no price for this model; using the highest");
            DEAREST
        }
    }
}

/// The USD cost of `(tokens, price)` pairs, rounded **up** to a millionth of a dollar.
fn cost(parts: &[(u64, i64)]) -> Result<Decimal, AppError> {
    let mut total = Decimal::ZERO;
    for (tokens, price) in parts {
        // `price` is per 1M tokens in thousandths: 9 decimals in all.
        let part = checked::mul(Decimal::from(*tokens), Decimal::new(*price, 9))?;
        total = checked::add(total, part)?;
    }
    Ok(total.round_dp_with_strategy(6, RoundingStrategy::AwayFromZero))
}

fn all_input(t: &TokenCounts) -> u64 {
    t.input_tokens
        .saturating_add(t.cache_creation_input_tokens)
        .saturating_add(t.cache_read_input_tokens)
}

fn attempt_cost(model: &str, t: &TokenCounts) -> Result<Decimal, AppError> {
    let p = prices_of(model, all_input(t));
    cost(&[
        (t.input_tokens, p.input),
        (t.output_tokens, p.output),
        (t.cache_creation_input_tokens, p.cache_write),
        (t.cache_read_input_tokens, p.cache_read),
    ])
}

/// What a finished response cost, and its tokens over all attempts. Each entry of
/// `usage.iterations` is priced by its own model; without entries, the top-level counts by
/// `response.model`. An attempt the API reports but doesn't bill (some refusals before any
/// output) is counted anyway. `None` when the response has no usage at all.
fn response_cost(response: &MessagesResponse) -> Result<Option<(Decimal, TokenCounts)>, AppError> {
    let usage = &response.usage;
    let attempts: Vec<(&str, &TokenCounts)> = if usage.iterations.is_empty() {
        vec![(&response.model, &usage.tokens)]
    } else {
        usage
            .iterations
            .iter()
            .map(|i| (i.model.as_deref().unwrap_or(&response.model), &i.tokens))
            .collect()
    };
    let mut total = Decimal::ZERO;
    let mut tokens = TokenCounts::default();
    for (model, t) in attempts {
        total = checked::add(total, attempt_cost(model, t)?)?;
        let sum = |a: &mut u64, b: u64| *a = a.saturating_add(b);
        sum(&mut tokens.input_tokens, t.input_tokens);
        sum(&mut tokens.output_tokens, t.output_tokens);
        sum(
            &mut tokens.cache_creation_input_tokens,
            t.cache_creation_input_tokens,
        );
        sum(
            &mut tokens.cache_read_input_tokens,
            t.cache_read_input_tokens,
        );
    }
    Ok((tokens != TokenCounts::default()).then_some((total, tokens)))
}

/// Input tokens of a small body: one per two bytes. Stricter than C-10's characters ÷ 3,
/// which dense JSON, numbers and non-English text can pass.
pub fn guess_input_tokens(body_bytes: usize) -> u64 {
    body_bytes.div_ceil(2) as u64
}

/// The API's own count plus 5 %: it is documented as an estimate.
pub fn pad_counted_tokens(counted: u64) -> u64 {
    counted.saturating_add(counted.div_ceil(20))
}

/// The most this request is expected to cost: every input token written to the cache, and
/// all of `max_tokens` used. With `fallbacks`, the input is paid twice (the model that
/// declines, then the fallback) and the output at the dearer model's price. Not covered:
/// output a model wrote before declining part-way (SAFETY.md §9.4 "As built (N4-02)").
pub fn worst_case(body: &Value, input_tokens: u64) -> Result<Decimal, AppError> {
    let (Some(model), Some(max_tokens)) = (body["model"].as_str(), body["max_tokens"].as_u64())
    else {
        return Err(AppError::bug("coach body without a model or max_tokens"));
    };
    let own = prices_of(model, input_tokens);
    if body.get("fallbacks").is_some() {
        cost(&[
            (input_tokens, own.cache_write),
            (input_tokens, DEAREST.cache_write),
            (max_tokens, DEAREST.output),
        ])
    } else {
        cost(&[(input_tokens, own.cache_write), (max_tokens, own.output)])
    }
}

// ---------------------------------------------------------------------------------------
// `coach_usage` rows
// ---------------------------------------------------------------------------------------

/// The local calendar month the cap applies to, "YYYY-MM".
pub fn month_of(now: DateTime<FixedOffset>) -> String {
    now.format("%Y-%m").to_string()
}

pub fn is_month(text: &str) -> bool {
    text.len() == 7 && chrono::NaiveDate::from_str(&format!("{text}-01")).is_ok()
}

/// "$10.00" in the message.
pub fn cap_reached_message(cap: Decimal) -> String {
    format!("You've reached this month's coach limit of ${cap:.2}. Change it in Settings.")
}

/// Every row of `month`: route, cost, stop reason.
fn month_rows(
    tx: &Transaction<'_>,
    month: &str,
) -> Result<Vec<(String, Decimal, String)>, AppError> {
    let mut stmt =
        tx.prepare("SELECT route, cost_usd, stop_reason FROM coach_usage WHERE month = ?1")?;
    let rows = stmt.query_map([month], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    })?;
    rows.map(|row| {
        let (route, cost, stop) = row?;
        let cost = Decimal::from_str(&cost)
            .ok()
            .filter(|c| *c >= Decimal::ZERO)
            .ok_or_else(|| AppError::bug("bad cost in coach_usage"))?;
        Ok((route, cost, stop))
    })
    .collect()
}

/// `blocked` when the month's total, reservations included, leaves less than `least`: a
/// request that costs at least that can't pass [`reserve`], so nothing has to be sent to find
/// out its exact size.
pub fn check_room(
    db: &Db,
    now: DateTime<FixedOffset>,
    least: Decimal,
    cap: Decimal,
) -> Result<(), AppError> {
    let rows = db.with_transaction(|tx| month_rows(tx, &month_of(now)))?;
    let total = checked::sum(rows.into_iter().map(|r| r.1))?;
    if total >= cap || checked::add(total, least)? > cap {
        return Err(AppError::blocked(cap_reached_message(cap)));
    }
    Ok(())
}

/// Reserves `estimate` for a request and returns its row, or `blocked` when the month's
/// total, other reservations included, would pass `cap`. One transaction.
pub fn reserve(
    db: &Db,
    now: DateTime<FixedOffset>,
    route: CoachRoute,
    model: &str,
    estimate: Decimal,
    cap: Decimal,
) -> Result<i64, AppError> {
    let month = month_of(now);
    db.with_transaction(|tx| {
        // Written first: that takes the write lock, so another process using this
        // database can't reserve between our sum and our row. Undone if over the cap.
        tx.execute(
            "INSERT INTO coach_usage (at, month, route, model, input_tokens, output_tokens,
               cost_usd, stop_reason)
             VALUES (?1, ?2, ?3, ?4, 0, 0, ?5, ?6)",
            params![
                db::ts(now.with_timezone(&Utc)),
                month,
                route.as_str(),
                model,
                estimate.to_string(),
                RESERVED
            ],
        )?;
        let id = tx.last_insert_rowid();
        let total = checked::sum(month_rows(tx, &month)?.into_iter().map(|r| r.1))?;
        if total > cap {
            return Err(AppError::blocked(cap_reached_message(cap)));
        }
        Ok(id)
    })
}

/// How a reservation ends.
#[derive(Debug, Clone, PartialEq)]
pub enum Settlement {
    /// The API reported what it used.
    Known {
        model: String,
        cost: Decimal,
        tokens: TokenCounts,
        stop: String,
        fallback: bool,
    },
    /// It may have been billed, but we don't know how much: the reserved amount stays.
    Estimate { stop: &'static str },
    /// It wasn't billed (nothing was sent, or the API refused it): the row goes away.
    Release,
}

impl Settlement {
    pub fn of(result: &Result<MessagesResponse, CoachError>) -> Self {
        let err = match result {
            Ok(response) => return Self::of_response(response),
            Err(err) => err,
        };
        let stop = match err {
            // Never sent, or answered with a non-2xx status, which isn't billed.
            CoachError::NoKey
            | CoachError::KeyRejected
            | CoachError::KeyNeedsWorkspace
            | CoachError::InvalidBody(_)
            | CoachError::Status { .. }
            | CoachError::Network => return Self::Release,
            CoachError::Dropped | CoachError::AfterDropped(_) => "connection_lost",
            CoachError::Timeout => "timeout",
            CoachError::Interrupted => "interrupted",
            CoachError::Stream { .. } => "stream_error",
            CoachError::Cancelled => "cancelled",
            CoachError::BadResponse(_) => "bad_response",
            CoachError::TooLarge => "too_large",
            // Made by `MessagesResponse::finish`, so never in `result`.
            CoachError::CutOff | CoachError::Refused { .. } | CoachError::UnexpectedStop(_) => {
                UNSETTLED
            }
        };
        Self::Estimate { stop }
    }

    /// A refused or cut-off answer is a response like any other here.
    fn of_response(response: &MessagesResponse) -> Self {
        match response_cost(response) {
            Ok(Some((cost, tokens))) => Self::Known {
                // The API's own text: only a short code is stored.
                model: super::api::short_code(&Value::from(response.model.as_str()))
                    .unwrap_or_else(|| "other".to_owned()),
                cost,
                tokens,
                stop: response.stop_code().unwrap_or_else(|| "none".to_owned()),
                fallback: response.served_by_fallback(),
            },
            Ok(None) => Self::Estimate { stop: "no_usage" },
            Err(e) => {
                tracing::error!(error = %e.message, "couldn't compute a coach cost");
                Self::Estimate { stop: "no_usage" }
            }
        }
    }
}

/// Ends the reservation `id`. A row settled once can't change again.
pub fn settle(db: &Db, id: i64, settlement: &Settlement) -> Result<(), AppError> {
    let int = |n: u64| i64::try_from(n).unwrap_or(i64::MAX);
    // `unsettled` too: another process may have started meanwhile (see `recover`).
    const OPEN: &str = "id = ?1 AND stop_reason IN ('reserved','unsettled')";
    db.with_transaction(|tx| {
        match settlement {
            Settlement::Known {
                model,
                cost,
                tokens,
                stop,
                fallback,
            } => tx.execute(
                &format!(
                    "UPDATE coach_usage SET model = ?2, cost_usd = ?3, input_tokens = ?4,
                       output_tokens = ?5, cache_creation_tokens = ?6, cache_read_tokens = ?7,
                       stop_reason = ?8, fallback = ?9
                     WHERE {OPEN}"
                ),
                params![
                    id,
                    model,
                    cost.to_string(),
                    int(tokens.input_tokens),
                    int(tokens.output_tokens),
                    int(tokens.cache_creation_input_tokens),
                    int(tokens.cache_read_input_tokens),
                    stop,
                    fallback
                ],
            )?,
            Settlement::Estimate { stop } => tx.execute(
                &format!("UPDATE coach_usage SET stop_reason = ?2 WHERE {OPEN}"),
                params![id, stop],
            )?,
            Settlement::Release => {
                tx.execute(&format!("DELETE FROM coach_usage WHERE {OPEN}"), [id])?
            }
        };
        Ok(())
    })
}

/// A request that was started and dropped without a result.
pub fn settle_dropped(db: &Db, id: i64) -> Result<(), AppError> {
    settle(db, id, &Settlement::Estimate { stop: UNSETTLED })
}

/// At startup: requests the last run never finished keep their reserved amount and show
/// in the meter.
pub fn recover(db: &Db) -> Result<usize, AppError> {
    db.with_transaction(|tx| {
        Ok(tx.execute(
            "UPDATE coach_usage SET stop_reason = ?1 WHERE stop_reason = ?2",
            [UNSETTLED, RESERVED],
        )?)
    })
}

/// IPC.md `coach_usage`. Amounts are rounded up to a cent, each on its own, so `by_route`
/// can add up to slightly more than `spent`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CoachUsage {
    pub month: String,
    pub spent: String,
    pub cap: String,
    pub requests: u32,
    pub by_route: Vec<RouteUsage>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RouteUsage {
    pub route: CoachRoute,
    pub requests: u32,
    pub spent: String,
}

/// USD rounded up to a cent, e.g. "3.42".
pub fn cents_up(value: Decimal) -> String {
    format!(
        "{:.2}",
        value.round_dp_with_strategy(2, RoundingStrategy::AwayFromZero)
    )
}

/// The month's finished requests: the exact total and the per-route breakdown. A request
/// still running isn't in the meter yet (its reservation counts towards the cap only).
pub fn usage(db: &Db, month: &str, cap: Decimal) -> Result<(Decimal, CoachUsage), AppError> {
    let mut rows = db.with_transaction(|tx| month_rows(tx, month))?;
    rows.retain(|(_, _, stop)| stop != RESERVED);
    let total = checked::sum(rows.iter().map(|r| r.1))?;
    let requests = rows.len() as u32;
    let mut routes: BTreeMap<CoachRoute, (u32, Decimal)> = BTreeMap::new();
    for (route, cost, _) in rows {
        if let Some(route) = CoachRoute::parse(&route) {
            let entry = routes.entry(route).or_default();
            *entry = (entry.0 + 1, checked::add(entry.1, cost)?);
        }
    }
    Ok((
        total,
        CoachUsage {
            month: month.to_owned(),
            spent: cents_up(total),
            cap: format!("{cap:.2}"),
            requests,
            by_route: routes
                .into_iter()
                .map(|(route, (requests, spent))| RouteUsage {
                    route,
                    requests,
                    spent: cents_up(spent),
                })
                .collect(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;
    use serde_json::json;

    fn response(model: &str, usage: Value) -> MessagesResponse {
        serde_json::from_value(json!({
            "id": "msg_1", "model": model, "content": [], "stop_reason": "end_turn",
            "usage": usage
        }))
        .expect("response")
    }

    fn cost_of(model: &str, usage: Value) -> Decimal {
        response_cost(&response(model, usage))
            .expect("cost")
            .expect("usage")
            .0
    }

    fn million_each() -> Value {
        json!({
            "input_tokens": 1_000_000, "output_tokens": 1_000_000,
            "cache_creation_input_tokens": 1_000_000, "cache_read_input_tokens": 1_000_000
        })
    }

    /// PLAN.md §3's table, every column, including cache reads at their own price.
    #[test]
    fn c10_cost_from_usage_including_cache_tokens() {
        for (model, expected) in [
            ("claude-opus-5-5", dec!(29.20)),   // 4 + 20 + 5 + 0.20
            ("claude-sonnet-5-5", dec!(14.60)), // 2 + 10 + 2.50 + 0.10
            ("claude-haiku-5-5", dec!(3.675)),  // over 100K: 0.50 + 2.50 + 0.625 + 0.05
            ("claude-opus-5", dec!(36.75)),     // 5 + 25 + 6.25 + 0.50
            ("claude-opus-4-8", dec!(36.75)),
            ("claude-sonnet-5", dec!(14.70)), // 2 + 10 + 2.50 + 0.20
        ] {
            assert_eq!(cost_of(model, million_each()), expected, "{model}");
        }
        let one = |field: &str| cost_of("claude-opus-5-5", json!({ field: 1_000_000 }));
        assert_eq!(one("cache_read_input_tokens"), dec!(0.20));
        assert_eq!(one("cache_creation_input_tokens"), dec!(5));
        assert_eq!(
            cost_of(
                "claude-haiku-5-5",
                json!({ "input_tokens": 10_000, "output_tokens": 1_000,
                        "cache_creation_input_tokens": 20_000, "cache_read_input_tokens": 30_000 })
            ),
            dec!(0.0043) // 0.001 + 0.0005 + 0.0025 + 0.0003
        );
    }

    /// The threshold counts cache reads and writes, and then the whole request pays more.
    #[test]
    fn haiku_over_100k_input_tokens_pays_the_higher_prices() {
        let haiku = |input: u64, write: u64, read: u64| {
            cost_of(
                "claude-haiku-5-5",
                json!({ "input_tokens": input, "output_tokens": 0,
                        "cache_creation_input_tokens": write, "cache_read_input_tokens": read }),
            )
        };
        assert_eq!(haiku(100_000, 0, 0), dec!(0.01));
        assert_eq!(haiku(100_001, 0, 0), dec!(0.050001)); // 0.0500005, rounded up
        assert_eq!(haiku(20_000, 30_000, 50_000), dec!(0.00625));
        assert_eq!(haiku(20_000, 30_000, 50_001), dec!(0.031251));
    }

    #[test]
    fn c10_cost_uses_iterations_when_present() {
        let declined_then_answered = json!({
            "input_tokens": 1000, "output_tokens": 200,
            "iterations": [
                { "type": "message", "model": "claude-opus-5-5",
                  "input_tokens": 1000, "output_tokens": 50 },
                { "type": "fallback_message", "model": "claude-opus-4-8",
                  "input_tokens": 1000, "output_tokens": 200 }
            ]
        });
        // 0.004 + 0.001 at Opus 5.5 prices, 0.005 + 0.005 at Opus 4.8 prices.
        assert_eq!(
            cost_of("claude-opus-4-8", declined_then_answered.clone()),
            dec!(0.015)
        );
        match Settlement::of(&Ok(response("claude-opus-4-8", declined_then_answered))) {
            Settlement::Known {
                tokens, fallback, ..
            } => {
                assert!(fallback);
                assert_eq!((tokens.input_tokens, tokens.output_tokens), (2000, 250));
            }
            other => panic!("{other:?}"),
        }
        // An entry without a model is priced as the response's model.
        assert_eq!(
            cost_of(
                "claude-sonnet-5-5",
                json!({ "input_tokens": 9, "iterations": [{ "input_tokens": 1_000_000 }] })
            ),
            dec!(2)
        );
    }

    #[test]
    fn an_unknown_model_costs_the_highest_price_and_costs_round_up() {
        assert_eq!(
            cost_of("claude-next-9", million_each()),
            cost_of("claude-opus-5", million_each())
        );
        for p in [OPUS_5_5, SONNET_5_5, HAIKU_5_5, HAIKU_5_5_LONG, SONNET_5] {
            assert!(
                p.input <= DEAREST.input
                    && p.output <= DEAREST.output
                    && p.cache_write <= DEAREST.cache_write
                    && p.cache_read <= DEAREST.cache_read
            );
        }
        // One Haiku cache-read token is $0.00000001.
        assert_eq!(
            cost_of("claude-haiku-5-5", json!({ "cache_read_input_tokens": 1 })),
            dec!(0.000001)
        );
        assert_eq!(cents_up(dec!(3.410001)), "3.42");
        assert_eq!(cents_up(dec!(3.42)), "3.42");
        assert_eq!(cents_up(Decimal::ZERO), "0.00");
        // Absurd counts don't panic.
        cost_of(
            "claude-opus-5-5",
            json!({ "input_tokens": u64::MAX, "output_tokens": u64::MAX }),
        );
    }

    #[test]
    fn worst_case_covers_cache_writes_full_output_and_a_fallback() {
        let body = |model: &str, fallbacks: bool| {
            let mut b = json!({ "model": model, "max_tokens": 16_000 });
            if fallbacks {
                b["fallbacks"] = json!("default");
            }
            b
        };
        let worst = |b: &Value, n| worst_case(b, n).expect("cost");
        // 10K × (5.00 + 6.25) + 16K × 25.00
        assert_eq!(worst(&body("claude-opus-5-5", true), 10_000), dec!(0.5125));
        // 10K × 0.125 + 16K × 0.50; over 100K both rise.
        assert_eq!(
            worst(&body("claude-haiku-5-5", false), 10_000),
            dec!(0.00925)
        );
        assert_eq!(
            worst(&body("claude-haiku-5-5", false), 200_000),
            dec!(0.165)
        );
        // The declined-then-answered response above stays inside it.
        assert!(worst(&body("claude-opus-5-5", true), 1000) > dec!(0.015));
        assert_eq!(guess_input_tokens(101), 51);
        assert_eq!(pad_counted_tokens(1001), 1052);
        worst_case(&json!({}), 1).expect_err("no model");
    }

    #[test]
    fn what_each_outcome_settles_to() {
        let estimate = |err| match Settlement::of(&Err(err)) {
            Settlement::Estimate { stop } => stop,
            other => panic!("{other:?}"),
        };
        assert_eq!(estimate(CoachError::Cancelled), "cancelled");
        assert_eq!(estimate(CoachError::Timeout), "timeout");
        assert_eq!(estimate(CoachError::Interrupted), "interrupted");
        assert_eq!(estimate(CoachError::Dropped), "connection_lost");
        assert_eq!(
            estimate(CoachError::Stream { error_type: None }),
            "stream_error"
        );
        assert_eq!(estimate(CoachError::BadResponse("x")), "bad_response");
        for free in [
            CoachError::NoKey,
            CoachError::KeyRejected,
            CoachError::KeyNeedsWorkspace,
            CoachError::Network,
            CoachError::InvalidBody("x".into()),
            CoachError::from_status(529, &Value::Null),
        ] {
            assert_eq!(Settlement::of(&Err(free)), Settlement::Release);
        }
        // A 200 without usage isn't free.
        assert_eq!(
            Settlement::of(&Ok(response("claude-opus-5-5", Value::Null))),
            Settlement::Estimate { stop: "no_usage" }
        );
    }

    #[test]
    fn months_are_local_calendar_months() {
        let at = |s: &str| DateTime::parse_from_rfc3339(s).expect("time");
        assert_eq!(month_of(at("2026-12-31T23:30:00-05:00")), "2026-12");
        assert_eq!(month_of(at("2027-01-01T00:10:00+01:00")), "2027-01");
        assert!(is_month("2026-12"));
        for bad in ["2026-13", "2026-1", "26-12", "2026-12-01", "", "2026/12"] {
            assert!(!is_month(bad), "{bad}");
        }
    }
}
