//! Overflow-safe `Decimal` arithmetic.
//!
//! `Decimal`'s `+ - * /` operators **panic** on overflow (and `/` on a zero divisor). A
//! panic inside `spawn_blocking` while the `Db` mutex is held poisons the database lock for
//! the whole app (real-money audit writes included), and a panic in a command leaves its
//! state half-done. Arithmetic on values that come from the user or the API goes through
//! these helpers instead: an overflow becomes a `validation` error
//! ([`MSG_TOO_LARGE`]) the caller can return.

use rust_decimal::Decimal;

use crate::error::{AppError, ErrorKind};

/// The `validation` message when a sum, product or quotient doesn't fit a `Decimal`.
pub const MSG_TOO_LARGE: &str = "That amount is too large.";

/// `validation` [`MSG_TOO_LARGE`].
pub fn too_large() -> AppError {
    AppError::new(ErrorKind::Validation, MSG_TOO_LARGE)
}

/// `a + b`, or [`too_large`].
pub fn add(a: Decimal, b: Decimal) -> Result<Decimal, AppError> {
    a.checked_add(b).ok_or_else(too_large)
}

/// `a - b`, or [`too_large`].
pub fn sub(a: Decimal, b: Decimal) -> Result<Decimal, AppError> {
    a.checked_sub(b).ok_or_else(too_large)
}

/// `a × b`, or [`too_large`].
pub fn mul(a: Decimal, b: Decimal) -> Result<Decimal, AppError> {
    a.checked_mul(b).ok_or_else(too_large)
}

/// `a ÷ b`, or [`too_large`] (also for `b == 0`; callers check for zero first when zero
/// has a meaning of its own).
pub fn div(a: Decimal, b: Decimal) -> Result<Decimal, AppError> {
    a.checked_div(b).ok_or_else(too_large)
}

/// The sum of `values`, or [`too_large`].
pub fn sum(values: impl IntoIterator<Item = Decimal>) -> Result<Decimal, AppError> {
    values.into_iter().try_fold(Decimal::ZERO, add)
}

#[cfg(test)]
mod tests {
    use rust_decimal_macros::dec;

    use super::*;

    #[test]
    fn overflow_is_a_validation_error_not_a_panic() {
        let err = mul(Decimal::MAX, dec!(2)).expect_err("overflow");
        assert_eq!(err.kind, ErrorKind::Validation);
        assert_eq!(err.message, MSG_TOO_LARGE);
        assert_eq!(
            add(Decimal::MAX, dec!(1)).expect_err("add").message,
            MSG_TOO_LARGE
        );
        assert_eq!(
            sub(Decimal::MIN, dec!(1)).expect_err("sub").message,
            MSG_TOO_LARGE
        );
        assert_eq!(
            div(dec!(1), Decimal::ZERO).expect_err("div0").message,
            MSG_TOO_LARGE
        );
        assert_eq!(
            div(Decimal::MAX, dec!(0.1)).expect_err("div").message,
            MSG_TOO_LARGE
        );
        assert_eq!(
            sum([Decimal::MAX, Decimal::MAX]).expect_err("sum").message,
            MSG_TOO_LARGE
        );
    }

    #[test]
    fn ordinary_values_are_exact() {
        assert_eq!(mul(dec!(10), dec!(215.10)).expect("mul"), dec!(2151.00));
        assert_eq!(add(dec!(0.1), dec!(0.2)).expect("add"), dec!(0.3));
        assert_eq!(sub(dec!(1), dec!(3)).expect("sub"), dec!(-2));
        assert_eq!(div(dec!(1), dec!(4)).expect("div"), dec!(0.25));
        assert_eq!(sum([dec!(1), dec!(2), dec!(3)]).expect("sum"), dec!(6));
        assert_eq!(sum([]).expect("empty"), Decimal::ZERO);
    }
}
