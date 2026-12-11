//! Guided trade conversion (SAFETY.md §9.2 "Guided trade conversion", N3-03).
//!
//! The API has no dollar (notional) orders (NOVICE_REDESIGN §8), so a Guided amount in
//! dollars is turned into a share quantity here, in `Decimal`, never floats:
//!
//! - `price` = the ask (BUY) or bid (SELL) from a fresh snapshot ([`reference_price`]).
//! - The "protected" limit ([`protected_limit`]): BUY `ask + max(0.01, ask × 0.005)`, SELL
//!   `bid − max(0.01, bid × 0.005)` (never below 0.01), rounded **away from the market**
//!   to the tick: the instrument's `tick_rules` band when one covers the price, else 0.01
//!   at or above $1 and 0.0001 below.
//! - Quantity = dollars ÷ limit price, rounded **down** ([`quantity_for_dollars`]): whole
//!   shares, or 4 decimals when the instrument `is_fractionable` (OQ-5). Zero is
//!   `validation` "That amount is less than one share of {SYM}."
//!
//! Every operation on API or user amounts goes through [`crate::checked`]: an overflow is
//! `validation` "That amount is too large.", never a panic.

use std::collections::BTreeMap;

use rust_decimal::{Decimal, RoundingStrategy};
use rust_decimal_macros::dec;

use crate::checked;
use crate::clearstreet::models::{Side, SnapshotQuote, TickRule};
use crate::error::{AppError, ErrorKind};

/// The collar's floor: at least one cent away from the quote.
pub const MIN_COLLAR: Decimal = dec!(0.01);
/// The collar's rate: 0.5 % of the quote.
pub const COLLAR_RATE: Decimal = dec!(0.005);
/// A SELL's protected limit never goes below this.
pub const MIN_LIMIT: Decimal = dec!(0.01);
/// Default tick at or above $1.
pub const TICK_AT_OR_ABOVE_ONE: Decimal = dec!(0.01);
/// Default tick below $1.
pub const TICK_BELOW_ONE: Decimal = dec!(0.0001);
/// Decimal places of a fractional quantity (OQ-5).
pub const FRACTIONAL_DP: u32 = 4;

/// `blocked` when the snapshot has no usable ask/bid.
pub fn no_price_message(symbol: &str) -> String {
    format!("No live price for {symbol} right now.")
}

/// `validation` when the amount buys less than one share (or less than 0.0001 share).
pub fn below_one_share_message(symbol: &str) -> String {
    format!("That amount is less than one share of {symbol}.")
}

/// A `validation` error with `details[field] = message`.
pub fn field_error(field: &str, message: impl Into<String>) -> AppError {
    let message = message.into();
    let mut details = BTreeMap::new();
    details.insert(field.to_string(), message.clone());
    AppError::new(ErrorKind::Validation, message).with_details(details)
}

/// The ask (BUY) or bid (SELL) of `quote`, when it is present and above zero; else
/// `blocked` "No live price for {SYM} right now."
pub fn reference_price(
    side: Side,
    quote: Option<&SnapshotQuote>,
    symbol: &str,
) -> Result<Decimal, AppError> {
    let px = quote.and_then(|q| match side {
        Side::Buy => q.ask,
        Side::Sell => q.bid,
        Side::Other => None,
    });
    px.filter(|p| *p > Decimal::ZERO)
        .ok_or_else(|| AppError::blocked(no_price_message(symbol)))
}

/// The tick at `price`: the `tick_rules` band that covers it (start inclusive, end
/// exclusive, tick above zero), else 0.01 at or above $1 and 0.0001 below.
pub fn tick_size(price: Decimal, tick_rules: &[TickRule]) -> Decimal {
    tick_rules
        .iter()
        .find(|r| {
            price >= r.start_price
                && r.end_price.is_none_or(|end| price < end)
                && r.tick_size > Decimal::ZERO
        })
        .map(|r| r.tick_size)
        .unwrap_or(if price >= Decimal::ONE {
            TICK_AT_OR_ABOVE_ONE
        } else {
            TICK_BELOW_ONE
        })
}

/// `price` rounded to a multiple of `tick`: up (`ceil`) or down.
fn to_tick(price: Decimal, tick: Decimal, up: bool) -> Result<Decimal, AppError> {
    let steps = checked::div(price, tick)?;
    let steps = if up { steps.ceil() } else { steps.floor() };
    Ok(checked::mul(steps, tick)?.normalize())
}

/// The protected limit price for `side` from `price` (the ask for a BUY, the bid for a
/// SELL). See the module docs.
pub fn protected_limit(
    side: Side,
    price: Decimal,
    tick_rules: &[TickRule],
) -> Result<Decimal, AppError> {
    let collar = checked::mul(price, COLLAR_RATE)?.max(MIN_COLLAR);
    match side {
        Side::Buy => {
            let raw = checked::add(price, collar)?;
            to_tick(raw, tick_size(raw, tick_rules), true)
        }
        Side::Sell => {
            let raw = checked::sub(price, collar)?;
            let down = if raw > Decimal::ZERO {
                to_tick(raw, tick_size(raw, tick_rules), false)?
            } else {
                Decimal::ZERO
            };
            if down >= MIN_LIMIT {
                Ok(down)
            } else {
                // Never below 0.01; still on a tick of its band (rounded up, away from 0).
                to_tick(MIN_LIMIT, tick_size(MIN_LIMIT, tick_rules), true)
            }
        }
        Side::Other => Err(field_error("side", "Choose Buy or Sell.")),
    }
}

/// `dollars ÷ limit`, rounded **down** to whole shares, or to [`FRACTIONAL_DP`] places
/// when `fractionable`. Zero → `validation` [`below_one_share_message`].
pub fn quantity_for_dollars(
    dollars: Decimal,
    limit: Decimal,
    fractionable: bool,
    symbol: &str,
) -> Result<Decimal, AppError> {
    if limit <= Decimal::ZERO {
        return Err(AppError::blocked(no_price_message(symbol)));
    }
    let raw = checked::div(dollars, limit)?;
    let dp = if fractionable { FRACTIONAL_DP } else { 0 };
    let qty = raw
        .round_dp_with_strategy(dp, RoundingStrategy::ToZero)
        .normalize();
    if qty <= Decimal::ZERO {
        return Err(field_error("amount", below_one_share_message(symbol)));
    }
    Ok(qty)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quote(bid: Option<Decimal>, ask: Option<Decimal>) -> SnapshotQuote {
        SnapshotQuote {
            bid,
            bid_size: None,
            bid_timestamp: None,
            bid_venue: None,
            ask,
            ask_size: None,
            ask_timestamp: None,
            ask_venue: None,
            midpoint: None,
        }
    }

    fn rule(start: Decimal, end: Option<Decimal>, tick: Decimal) -> TickRule {
        TickRule {
            start_price: start,
            end_price: end,
            tick_size: tick,
        }
    }

    #[test]
    fn guided_dollars_to_whole_shares_rounds_down() {
        // $1,000 at a 190.96 limit = 5.2366… shares → 5 whole shares.
        let q = quantity_for_dollars(dec!(1000), dec!(190.96), false, "AAPL").expect("qty");
        assert_eq!(q, dec!(5));
        assert_eq!(q.to_string(), "5");
        // Exactly 3 shares stays 3; just under stays 2.
        assert_eq!(
            quantity_for_dollars(dec!(300), dec!(100), false, "X").expect("qty"),
            dec!(3)
        );
        assert_eq!(
            quantity_for_dollars(dec!(299.99), dec!(100), false, "X").expect("qty"),
            dec!(2)
        );
    }

    #[test]
    fn guided_dollars_to_fractional_four_places() {
        // 1000 / 190.96 = 5.23669… → 5.2366 (down, not 5.2367).
        let q = quantity_for_dollars(dec!(1000), dec!(190.96), true, "AAPL").expect("qty");
        assert_eq!(q.to_string(), "5.2366");
        // $10 of a $3,000 share → 0.0033.
        assert_eq!(
            quantity_for_dollars(dec!(10), dec!(3000), true, "X")
                .expect("qty")
                .to_string(),
            "0.0033"
        );
        // A whole result has no trailing zeros.
        assert_eq!(
            quantity_for_dollars(dec!(200), dec!(100), true, "X")
                .expect("qty")
                .to_string(),
            "2"
        );
    }

    #[test]
    fn guided_protected_limit_collar_and_tick() {
        // BUY at 190.00: 0.5 % = 0.95 → 190.95.
        assert_eq!(
            protected_limit(Side::Buy, dec!(190.00), &[]).expect("buy"),
            dec!(190.95)
        );
        // BUY at 190.01: 0.95005 → 190.96005 → rounded up (away from the market) to 190.97.
        assert_eq!(
            protected_limit(Side::Buy, dec!(190.01), &[]).expect("buy"),
            dec!(190.97)
        );
        // BUY at 1.00: 0.5 % = 0.005 < 0.01 floor → 1.01.
        assert_eq!(
            protected_limit(Side::Buy, dec!(1.00), &[]).expect("buy"),
            dec!(1.01)
        );
        // SELL at 190.01: 190.01 − 0.95005 = 189.05995 → rounded down to 189.05.
        assert_eq!(
            protected_limit(Side::Sell, dec!(190.01), &[]).expect("sell"),
            dec!(189.05)
        );
        // Below $1 the default tick is 0.0001: BUY 0.5 → 0.51; SELL 0.5123 → 0.5023.
        assert_eq!(
            protected_limit(Side::Buy, dec!(0.5), &[]).expect("buy"),
            dec!(0.51)
        );
        assert_eq!(
            protected_limit(Side::Sell, dec!(0.5123), &[]).expect("sell"),
            dec!(0.5023)
        );
        // SELL never goes below 0.01.
        assert_eq!(
            protected_limit(Side::Sell, dec!(0.015), &[]).expect("sell"),
            dec!(0.01)
        );
        assert_eq!(
            protected_limit(Side::Sell, dec!(0.0001), &[]).expect("sell"),
            dec!(0.01)
        );
        // Tick rules win: 0.05 band → BUY 100 + 0.5 = 100.50 (aligned); BUY 100.02 →
        // 100.5201 → 100.55; SELL 100.02 → 99.5199 → 99.50.
        let rules = [
            rule(dec!(0), Some(dec!(1)), dec!(0.0001)),
            rule(dec!(1), None, dec!(0.05)),
        ];
        assert_eq!(
            protected_limit(Side::Buy, dec!(100), &rules).expect("buy"),
            dec!(100.5)
        );
        assert_eq!(
            protected_limit(Side::Buy, dec!(100.02), &rules).expect("buy"),
            dec!(100.55)
        );
        assert_eq!(
            protected_limit(Side::Sell, dec!(100.02), &rules).expect("sell"),
            dec!(99.5)
        );
        // A zero tick in a band is ignored (default tick).
        assert_eq!(
            tick_size(dec!(5), &[rule(dec!(0), None, dec!(0))]),
            dec!(0.01)
        );
        assert_eq!(tick_size(dec!(0.99), &[]), dec!(0.0001));
        assert_eq!(tick_size(dec!(1), &[]), dec!(0.01));
    }

    #[test]
    fn guided_amount_below_one_share_is_validation() {
        let err = quantity_for_dollars(dec!(50), dec!(190.96), false, "AAPL").expect_err("0");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(err.message, "That amount is less than one share of AAPL.");
        assert_eq!(
            err.details
                .as_ref()
                .and_then(|d| d.get("amount"))
                .map(String::as_str),
            Some("That amount is less than one share of AAPL.")
        );
        // Fractional: less than 0.0001 share is also zero.
        let err = quantity_for_dollars(dec!(0.01), dec!(1000), true, "AAPL").expect_err("frac 0");
        assert_eq!(err.kind, ErrorKind::Validation);
    }

    #[test]
    fn guided_reference_price_needs_a_live_quote() {
        let q = quote(Some(dec!(189.99)), Some(dec!(190.01)));
        assert_eq!(
            reference_price(Side::Buy, Some(&q), "AAPL").expect("ask"),
            dec!(190.01)
        );
        assert_eq!(
            reference_price(Side::Sell, Some(&q), "AAPL").expect("bid"),
            dec!(189.99)
        );
        for (side, q) in [
            (Side::Buy, quote(Some(dec!(1)), None)),
            (Side::Buy, quote(Some(dec!(1)), Some(dec!(0)))),
            (Side::Sell, quote(None, Some(dec!(1)))),
        ] {
            let err = reference_price(side, Some(&q), "AAPL").expect_err("no price");
            assert_eq!(err.kind, ErrorKind::Blocked);
            assert_eq!(err.message, "No live price for AAPL right now.");
        }
        assert_eq!(
            reference_price(Side::Buy, None, "AAPL")
                .expect_err("no quote")
                .kind,
            ErrorKind::Blocked
        );
    }

    #[test]
    fn guided_conversion_overflow_is_an_error_not_a_panic() {
        assert_eq!(
            protected_limit(Side::Buy, Decimal::MAX, &[])
                .expect_err("overflow")
                .message,
            checked::MSG_TOO_LARGE
        );
        assert_eq!(
            quantity_for_dollars(Decimal::MAX, dec!(0.0001), true, "X")
                .expect_err("overflow")
                .message,
            checked::MSG_TOO_LARGE
        );
    }
}
