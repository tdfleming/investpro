//! `OrderDraft`: what the ticket builds (docs/IPC.md § Shared types), and how a draft
//! becomes an API `NewOrderRequest`.
//!
//! Money and quantity fields stay **strings** in the draft. The UI sends whatever the user
//! typed; `validate_order` must never fail to deserialise bad input (IPC.md), so parsing
//! happens in `validate.rs` with [`parse_decimal`], which is mirrored exactly by
//! `src/features/orders/decimalInput.ts`.

use std::str::FromStr;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};

use crate::clearstreet::models::{
    NewOrderRequest, OrderStrategy, OrderType, PositionIntent, Side, TimeInForce,
    TrailingOffsetType,
};

/// Execution strategy as the ticket chooses it (IPC.md `Strategy`). The API wants an
/// object (`OrderStrategy`); [`OrderDraft::to_request`] builds it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StrategyKind {
    Sor,
    Vwap,
    Twap,
    Dma,
    /// Unknown value from the UI; validation rejects it.
    #[serde(other)]
    Other,
}

/// Where a draft came from (SAFETY.md §6: Omni drafts get a badge).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftSource {
    Ticket,
    Omni,
    #[serde(other)]
    Other,
}

/// IPC.md `OrderDraft`. Field names are camelCase on the wire; `fieldErrors` keys use the
/// same names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct OrderDraft {
    pub draft_id: String,
    /// Ticker or OSI symbol, exact. Never trimmed (CLAUDE.md rule 6).
    pub symbol: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instrument_id: Option<String>,
    pub side: Side,
    pub quantity: String,
    pub order_type: OrderType,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_price: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop_price: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailing_offset: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trailing_offset_type: Option<TrailingOffsetType>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_offset: Option<String>,
    pub time_in_force: TimeInForce,
    /// ISO 8601 UTC; only for `GOOD_TILL_DATE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<String>,
    pub strategy: StrategyKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dma_destination: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy_start_at: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub strategy_end_at: Option<String>,
    pub extended_hours: bool,
    pub source: DraftSource,
}

/// The value of an optional text field, or `None` when it is absent or blank. Forms send
/// `""` for an empty input; that counts as absent.
pub fn present(field: &Option<String>) -> Option<&str> {
    field.as_deref().filter(|s| !s.trim().is_empty())
}

/// Most significant digits a `Decimal` can hold.
const MAX_DIGITS: usize = 28;

/// Splits a decimal input into `(negative, integer digits, fraction digits)`.
///
/// Accepted grammar (after trimming surrounding whitespace): an optional `+`/`-`, then
/// `digits`, `digits.`, `digits.digits` or `.digits`. No exponents, no thousands
/// separators. Leading zeros of the integer part are dropped. Returns `None` for anything
/// else or for more than 28 digits. Mirrored by `splitDecimal` in
/// `src/features/orders/decimalInput.ts`.
fn split_decimal(input: &str) -> Option<(bool, &str, &str)> {
    let s = input.trim();
    let (negative, body) = match s.as_bytes().first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let (int_part, frac_part) = match body.split_once('.') {
        Some((i, f)) => (i, f),
        None => (body, ""),
    };
    let all_digits = |p: &str| p.bytes().all(|b| b.is_ascii_digit());
    if !all_digits(int_part) || !all_digits(frac_part) {
        return None;
    }
    if int_part.is_empty() && frac_part.is_empty() {
        return None;
    }
    let int_part = int_part.trim_start_matches('0');
    if int_part.len() + frac_part.len() > MAX_DIGITS {
        return None;
    }
    Some((negative, int_part, frac_part))
}

/// Parses user input as an exact decimal (see [`split_decimal`] for the grammar).
pub fn parse_decimal(input: &str) -> Option<Decimal> {
    let (negative, int_part, frac_part) = split_decimal(input)?;
    let int_part = if int_part.is_empty() { "0" } else { int_part };
    let text = if frac_part.is_empty() {
        format!("{}{int_part}", if negative { "-" } else { "" })
    } else {
        format!("{}{int_part}.{frac_part}", if negative { "-" } else { "" })
    };
    Decimal::from_str(&text).ok()
}

/// Number of decimal places that matter: `"1.50"` → 1, `"2"` → 0, `"0.0001"` → 4.
/// `None` when the input isn't a decimal.
pub fn significant_decimals(input: &str) -> Option<usize> {
    let (_, _, frac_part) = split_decimal(input)?;
    Some(frac_part.trim_end_matches('0').len())
}

/// Parses an ISO 8601 / RFC 3339 timestamp with an offset (`2026-12-08T15:00:00Z`).
pub fn parse_timestamp(input: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(input.trim())
        .ok()
        .map(|d| d.with_timezone(&Utc))
}

impl OrderDraft {
    /// The order type needs a limit price.
    pub fn uses_limit_price(&self) -> bool {
        matches!(self.order_type, OrderType::Limit | OrderType::StopLimit)
    }

    /// The order type needs a stop price.
    pub fn uses_stop_price(&self) -> bool {
        matches!(self.order_type, OrderType::Stop | OrderType::StopLimit)
    }

    /// The order type needs a trailing offset and its type.
    pub fn uses_trailing_offset(&self) -> bool {
        matches!(
            self.order_type,
            OrderType::TrailingStop | OrderType::TrailingStopLimit
        )
    }

    /// The order type needs a limit offset.
    pub fn uses_limit_offset(&self) -> bool {
        self.order_type == OrderType::TrailingStopLimit
    }

    /// V-9: a copy with every field the order type, time in force and strategy don't use
    /// removed. Never an error; unused values are simply not sent.
    pub fn stripped(&self) -> OrderDraft {
        let mut d = self.clone();
        if !d.uses_limit_price() {
            d.limit_price = None;
        }
        if !d.uses_stop_price() {
            d.stop_price = None;
        }
        if !d.uses_trailing_offset() {
            d.trailing_offset = None;
            d.trailing_offset_type = None;
        }
        if !d.uses_limit_offset() {
            d.limit_offset = None;
        }
        if d.time_in_force != TimeInForce::GoodTillDate {
            d.expires_at = None;
        }
        if d.strategy != StrategyKind::Dma {
            d.dma_destination = None;
        }
        if !matches!(d.strategy, StrategyKind::Vwap | StrategyKind::Twap) {
            d.strategy_start_at = None;
            d.strategy_end_at = None;
        }
        // Blank strings count as absent everywhere.
        for field in [
            &mut d.instrument_id,
            &mut d.limit_price,
            &mut d.stop_price,
            &mut d.trailing_offset,
            &mut d.limit_offset,
            &mut d.expires_at,
            &mut d.dma_destination,
            &mut d.strategy_start_at,
            &mut d.strategy_end_at,
        ] {
            if present(field).is_none() {
                *field = None;
            }
        }
        d
    }

    /// Builds the API request for one leg of this draft (after short detection decided
    /// `side`'s quantity and intent). Applies V-9 stripping. Call only on a draft that
    /// passed validation: an unparsable kept field is an internal error, not a panic.
    pub fn to_request(
        &self,
        client_order_id: &str,
        quantity: Decimal,
        position_intent: PositionIntent,
    ) -> Result<NewOrderRequest, crate::error::AppError> {
        let d = self.stripped();
        let bad = |field: &str| {
            crate::error::AppError::internal(format!(
                "Order field {field} wasn't validated. This is a bug; please report it."
            ))
        };
        let dec = |v: &Option<String>, field: &str| -> Result<Option<Decimal>, _> {
            match present(v) {
                None => Ok(None),
                Some(s) => parse_decimal(s).map(Some).ok_or_else(|| bad(field)),
            }
        };
        let ts = |v: &Option<String>, field: &str| -> Result<Option<DateTime<Utc>>, _> {
            match present(v) {
                None => Ok(None),
                Some(s) => parse_timestamp(s).map(Some).ok_or_else(|| bad(field)),
            }
        };
        let strategy = match d.strategy {
            StrategyKind::Sor => OrderStrategy::Sor,
            StrategyKind::Vwap => OrderStrategy::Vwap {
                start_at: ts(&d.strategy_start_at, "strategyStartAt")?,
                end_at: ts(&d.strategy_end_at, "strategyEndAt")?,
            },
            StrategyKind::Twap => OrderStrategy::Twap {
                start_at: ts(&d.strategy_start_at, "strategyStartAt")?,
                end_at: ts(&d.strategy_end_at, "strategyEndAt")?,
            },
            StrategyKind::Dma => OrderStrategy::Dma {
                destination: present(&d.dma_destination)
                    .ok_or_else(|| bad("dmaDestination"))?
                    .trim()
                    .to_string(),
            },
            StrategyKind::Other => return Err(bad("strategy")),
        };
        Ok(NewOrderRequest {
            id: Some(client_order_id.to_string()),
            // The symbol (exact) is what the user saw in the ticket and the dialog, so it
            // is the one identifier sent; the spec needs only one of the two.
            symbol: Some(d.symbol.clone()),
            instrument_id: None,
            side: d.side,
            quantity,
            order_type: d.order_type,
            time_in_force: d.time_in_force,
            limit_price: dec(&d.limit_price, "limitPrice")?,
            stop_price: dec(&d.stop_price, "stopPrice")?,
            trailing_offset: dec(&d.trailing_offset, "trailingOffset")?,
            trailing_offset_type: d.trailing_offset_type,
            limit_offset: dec(&d.limit_offset, "limitOffset")?,
            expires_at: ts(&d.expires_at, "expiresAt")?,
            extended_hours: Some(d.extended_hours),
            strategy: Some(strategy),
            position_intent: Some(position_intent),
        })
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use rust_decimal_macros::dec;
    use serde_json::json;

    /// A valid 1-share LIMIT BUY of AAPL, DAY, SOR.
    pub(crate) fn limit_buy() -> OrderDraft {
        OrderDraft {
            draft_id: "d1".into(),
            symbol: "AAPL".into(),
            instrument_id: None,
            side: Side::Buy,
            quantity: "1".into(),
            order_type: OrderType::Limit,
            limit_price: Some("100.50".into()),
            stop_price: None,
            trailing_offset: None,
            trailing_offset_type: None,
            limit_offset: None,
            time_in_force: TimeInForce::Day,
            expires_at: None,
            strategy: StrategyKind::Sor,
            dma_destination: None,
            strategy_start_at: None,
            strategy_end_at: None,
            extended_hours: false,
            source: DraftSource::Ticket,
        }
    }

    #[test]
    fn parse_decimal_accepts_plain_decimals() {
        assert_eq!(parse_decimal("10"), Some(dec!(10)));
        assert_eq!(parse_decimal(" 10.5 "), Some(dec!(10.5)));
        assert_eq!(parse_decimal(".5"), Some(dec!(0.5)));
        assert_eq!(parse_decimal("5."), Some(dec!(5)));
        assert_eq!(parse_decimal("-0.25"), Some(dec!(-0.25)));
        assert_eq!(parse_decimal("+3"), Some(dec!(3)));
        assert_eq!(parse_decimal("007.10"), Some(dec!(7.10)));
        assert_eq!(parse_decimal("0.000000001"), Some(dec!(0.000000001)));
    }

    #[test]
    fn parse_decimal_rejects_everything_else() {
        for bad in [
            "", " ", ".", "-", "+", "1e5", "1,000", "1.2.3", "abc", "--1", "1 000", "0x10", "NaN",
            "Infinity", "−1",
        ] {
            assert_eq!(parse_decimal(bad), None, "{bad:?}");
        }
        // 29 significant digits don't fit a Decimal.
        assert_eq!(parse_decimal(&"9".repeat(29)), None);
        assert!(parse_decimal(&"9".repeat(28)).is_some());
    }

    #[test]
    fn significant_decimals_ignores_trailing_zeros() {
        assert_eq!(significant_decimals("1.50"), Some(1));
        assert_eq!(significant_decimals("2"), Some(0));
        assert_eq!(significant_decimals("0.0001"), Some(4));
        assert_eq!(significant_decimals("0.00015"), Some(5));
        assert_eq!(significant_decimals("1.230000"), Some(2));
        assert_eq!(significant_decimals("x"), None);
    }

    #[test]
    fn draft_deserialises_from_ipc_shape_and_keeps_bad_input() {
        let d: OrderDraft = serde_json::from_value(json!({
            "draftId": "d1",
            "symbol": "TSLA  250117C00190000",
            "side": "SELL",
            "quantity": "abc",
            "orderType": "LIMIT",
            "limitPrice": "",
            "timeInForce": "DAY",
            "strategy": "SOR",
            "extendedHours": false,
            "source": "omni"
        }))
        .expect("bad input still deserialises");
        assert_eq!(d.symbol, "TSLA  250117C00190000");
        assert_eq!(d.quantity, "abc");
        assert_eq!(d.source, DraftSource::Omni);
        assert_eq!(present(&d.limit_price), None);
    }

    #[test]
    fn unknown_enum_values_map_to_other() {
        let d: OrderDraft = serde_json::from_value(json!({
            "draftId": "d1", "symbol": "AAPL", "side": "SHORT", "quantity": "1",
            "orderType": "ICEBERG", "timeInForce": "GTX", "strategy": "ALGO",
            "extendedHours": false, "source": "voice"
        }))
        .expect("parses");
        assert_eq!(d.side, Side::Other);
        assert_eq!(d.order_type, OrderType::Other);
        assert_eq!(d.time_in_force, TimeInForce::Other);
        assert_eq!(d.strategy, StrategyKind::Other);
        assert_eq!(d.source, DraftSource::Other);
    }

    #[test]
    fn v9_stripped_removes_fields_the_type_does_not_use() {
        let mut d = limit_buy();
        d.order_type = OrderType::Market;
        d.stop_price = Some("90".into());
        d.trailing_offset = Some("1".into());
        d.trailing_offset_type = Some(TrailingOffsetType::Price);
        d.limit_offset = Some("0.5".into());
        d.expires_at = Some("2030-01-01T00:00:00Z".into());
        d.dma_destination = Some("XNAS".into());
        d.strategy_start_at = Some("2030-01-01T00:00:00Z".into());
        let s = d.stripped();
        assert_eq!(s.limit_price, None);
        assert_eq!(s.stop_price, None);
        assert_eq!(s.trailing_offset, None);
        assert_eq!(s.trailing_offset_type, None);
        assert_eq!(s.limit_offset, None);
        assert_eq!(s.expires_at, None);
        assert_eq!(s.dma_destination, None);
        assert_eq!(s.strategy_start_at, None);
    }

    #[test]
    fn v9_stripped_keeps_fields_the_type_uses() {
        let mut d = limit_buy();
        d.order_type = OrderType::TrailingStopLimit;
        d.trailing_offset = Some("2.00".into());
        d.trailing_offset_type = Some(TrailingOffsetType::Price);
        d.limit_offset = Some("0.50".into());
        d.time_in_force = TimeInForce::GoodTillDate;
        d.expires_at = Some("2030-01-01T00:00:00Z".into());
        let s = d.stripped();
        assert_eq!(
            s.limit_price, None,
            "trailing stop-limit has no limit price"
        );
        assert_eq!(s.trailing_offset.as_deref(), Some("2.00"));
        assert_eq!(s.trailing_offset_type, Some(TrailingOffsetType::Price));
        assert_eq!(s.limit_offset.as_deref(), Some("0.50"));
        assert_eq!(s.expires_at.as_deref(), Some("2030-01-01T00:00:00Z"));
    }

    #[test]
    fn to_request_builds_api_shape_without_unused_fields() {
        let mut d = limit_buy();
        d.symbol = "TSLA  250117C00190000".into();
        d.stop_price = Some("99".into());
        d.strategy = StrategyKind::Dma;
        d.dma_destination = Some(" XNAS ".into());
        let req = d
            .to_request("ip-x", dec!(1), PositionIntent::Open)
            .expect("valid");
        assert_eq!(
            serde_json::to_value(&req).expect("ser"),
            json!({
                "id": "ip-x",
                "symbol": "TSLA  250117C00190000",
                "side": "BUY",
                "quantity": "1",
                "order_type": "LIMIT",
                "time_in_force": "DAY",
                "limit_price": "100.50",
                "extended_hours": false,
                "strategy": { "type": "DMA", "destination": "XNAS" },
                "position_intent": "OPEN"
            })
        );
    }

    #[test]
    fn to_request_on_unvalidated_draft_is_an_error_not_a_panic() {
        let mut d = limit_buy();
        d.limit_price = Some("abc".into());
        assert!(d.to_request("ip-x", dec!(1), PositionIntent::Open).is_err());
        let mut d = limit_buy();
        d.strategy = StrategyKind::Other;
        assert!(d.to_request("ip-x", dec!(1), PositionIntent::Open).is_err());
    }
}
