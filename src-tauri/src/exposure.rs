//! Portfolio exposure (task P8-06, docs/UI_SPEC.md §5.3): long, short, gross and net
//! exposure from the account's positions. Pure Decimal maths, no API calls.
//!
//! Each position counts with the absolute value of its `market_value`. ClearStreet's
//! `market_value` is already the position's full dollar value: for options it is
//! quantity × price × the contract multiplier (spec example: 10 contracts at 2.70 →
//! `"2700.00"`), so the multiplier is never applied a second time here. The side comes
//! from the sign of `quantity` (negative = short), not from the sign of `market_value`,
//! so it doesn't matter whether ClearStreet signs short market values. Cash positions are
//! not exposure and are left out.

use rust_decimal::Decimal;
use serde::Serialize;

use crate::checked;
use crate::clearstreet::models::{Position, SecurityType};
use crate::error::AppError;

/// Return type of `compute_exposure` (docs/IPC.md). Money as decimal strings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Exposure {
    /// Sum of long positions' market value (≥ 0).
    #[serde(with = "rust_decimal::serde::str")]
    pub long: Decimal,
    /// Sum of short positions' absolute market value (≥ 0; shown as a positive amount).
    #[serde(with = "rust_decimal::serde::str")]
    pub short: Decimal,
    /// long + short.
    #[serde(with = "rust_decimal::serde::str")]
    pub gross: Decimal,
    /// long − short (negative when net short).
    #[serde(with = "rust_decimal::serde::str")]
    pub net: Decimal,
}

/// Computes exposure for `positions`. An empty list gives all zeros. The positions come
/// from the UI, so the sums are checked: an overflow is `validation` "That amount is too
/// large." (never a panic).
pub fn compute(positions: &[Position]) -> Result<Exposure, AppError> {
    let mut long = Decimal::ZERO;
    let mut short = Decimal::ZERO;
    for p in positions {
        if p.instrument_type == SecurityType::Cash || p.quantity.is_zero() {
            continue;
        }
        let value = p.market_value.abs();
        if p.quantity.is_sign_negative() {
            short = checked::add(short, value)?;
        } else {
            long = checked::add(long, value)?;
        }
    }
    Ok(Exposure {
        long: long.normalize(),
        short: short.normalize(),
        gross: checked::add(long, short)?.normalize(),
        net: checked::sub(long, short)?.normalize(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use rust_decimal_macros::dec;
    use serde_json::json;

    fn pos(symbol: &str, kind: &str, quantity: &str, market_value: &str) -> Position {
        serde_json::from_value(json!({
            "account_id": 19816,
            "instrument_id": format!("id-{symbol}"),
            "instrument_type": kind,
            "symbol": symbol,
            "position_type": if quantity.starts_with('-') { "SHORT" } else { "LONG" },
            "quantity": quantity,
            "available_quantity": quantity.trim_start_matches('-'),
            "market_value": market_value,
        }))
        .expect("position")
    }

    #[test]
    fn empty_portfolio_is_all_zero() {
        let e = compute(&[]).expect("exposure");
        assert_eq!(e.long, Decimal::ZERO);
        assert_eq!(e.short, Decimal::ZERO);
        assert_eq!(e.gross, Decimal::ZERO);
        assert_eq!(e.net, Decimal::ZERO);
        let v = serde_json::to_value(e).expect("json");
        assert_eq!(
            v,
            json!({ "long": "0", "short": "0", "gross": "0", "net": "0" })
        );
    }

    #[test]
    fn longs_only() {
        let e = compute(&[
            pos("AAPL", "COMMON_STOCK", "100", "15050.00"),
            pos("SPY", "COMMON_STOCK", "0.5", "301.25"),
        ])
        .expect("exposure");
        assert_eq!(e.long, dec!(15351.25));
        assert_eq!(e.short, Decimal::ZERO);
        assert_eq!(e.gross, dec!(15351.25));
        assert_eq!(e.net, dec!(15351.25));
    }

    #[test]
    fn shorts_count_positive_in_short_and_gross_negative_in_net() {
        // Spec example: TSLA −50 with market value "-9000.00".
        let e = compute(&[
            pos("AAPL", "COMMON_STOCK", "100", "15050.00"),
            pos("TSLA", "COMMON_STOCK", "-50", "-9000.00"),
        ])
        .expect("exposure");
        assert_eq!(e.long, dec!(15050));
        assert_eq!(e.short, dec!(9000));
        assert_eq!(e.gross, dec!(24050));
        assert_eq!(e.net, dec!(6050));
    }

    #[test]
    fn short_side_comes_from_quantity_even_if_market_value_is_unsigned() {
        let e = compute(&[pos("XLE", "COMMON_STOCK", "-40", "3620.00")]).expect("exposure");
        assert_eq!(e.short, dec!(3620));
        assert_eq!(e.long, Decimal::ZERO);
        assert_eq!(e.net, dec!(-3620));
        let v = serde_json::to_value(e).expect("json");
        assert_eq!(v["net"], json!("-3620"));
        assert!(v["gross"].is_string(), "money as a string");
    }

    #[test]
    fn options_use_market_value_which_already_includes_the_multiplier() {
        // Spec example: 10 AAPL calls at 2.70 → 10 × 2.70 × 100 = "2700.00". Counted once,
        // not multiplied by 100 again.
        let call = pos("AAPL  250117C00190000", "OPTION", "10", "2700.00");
        // A short (written) put: −2 contracts at 1.25 → −250.00.
        let put = pos("TSLA  250117P00150000", "OPTION", "-2", "-250.00");
        let e = compute(&[call, put, pos("AAPL", "COMMON_STOCK", "100", "15050.00")])
            .expect("exposure");
        assert_eq!(e.long, dec!(17750));
        assert_eq!(e.short, dec!(250));
        assert_eq!(e.gross, dec!(18000));
        assert_eq!(e.net, dec!(17500));
    }

    #[test]
    fn net_short_portfolio_is_negative() {
        let e = compute(&[
            pos("AAPL", "COMMON_STOCK", "10", "1500.10"),
            pos("TSLA", "COMMON_STOCK", "-20", "-3600.05"),
        ])
        .expect("exposure");
        assert_eq!(e.net, dec!(-2099.95));
        assert_eq!(e.gross, dec!(5100.15));
    }

    #[test]
    fn cash_and_flat_positions_are_ignored() {
        let e = compute(&[
            pos("USD", "CASH", "5000", "5000.00"),
            pos("MSFT", "COMMON_STOCK", "0", "0.00"),
        ])
        .expect("exposure");
        assert_eq!(e.gross, Decimal::ZERO);
    }

    #[test]
    fn spec_example_positions() {
        // The spec's LongAndShortPositions example (fixture), end to end.
        let positions: Vec<Position> =
            crate::clearstreet::models::fixtures::data_of_all("positions")
                .into_iter()
                .next()
                .expect("example");
        let e = compute(&positions).expect("exposure");
        assert_eq!(e.long, dec!(17750));
        assert_eq!(e.short, dec!(9000));
        assert_eq!(e.gross, dec!(26750));
        assert_eq!(e.net, dec!(8750));
    }

    /// M1: positions come from the UI; sums too large for a `Decimal` are a validation
    /// error, not a panic.
    #[test]
    fn m1_overflowing_exposure_is_an_error_not_a_panic() {
        let huge = Decimal::MAX.to_string();
        let err = compute(&[
            pos("AAPL", "COMMON_STOCK", "1", &huge),
            pos("MSFT", "COMMON_STOCK", "1", &huge),
        ])
        .expect_err("long overflow");
        assert_eq!(err.message, checked::MSG_TOO_LARGE);
        let err = compute(&[
            pos("AAPL", "COMMON_STOCK", "1", &huge),
            pos("TSLA", "COMMON_STOCK", "-1", &huge),
        ])
        .expect_err("gross overflow");
        assert_eq!(err.kind, crate::error::ErrorKind::Validation);
    }
}
