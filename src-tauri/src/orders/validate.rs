//! Field validation of one `OrderDraft` (SAFETY.md §2, rules V-1…V-18 except V-17, which
//! is the short check in `short.rs`).
//!
//! Mirrored by `src/features/orders/schema.ts` with identical messages; this Rust code is
//! authoritative. Never panics on bad input: everything ends up in [`FieldErrors`].

use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use rust_decimal::Decimal;

use super::draft::{
    OrderDraft, StrategyKind, parse_decimal, parse_timestamp, present, significant_decimals,
};
use crate::clearstreet::models::{
    Instrument, OrderType, SecurityType, Side, TickRule, TimeInForce, TrailingOffsetType,
};

/// Field name → message. Keys are `OrderDraft` field names (camelCase, IPC.md).
pub type FieldErrors = BTreeMap<String, String>;

pub const MSG_SYMBOL: &str = "Choose a tradable symbol.";
pub const MSG_QUANTITY: &str = "Enter a quantity greater than 0.";
pub const MSG_WHOLE_CONTRACTS: &str = "Options trade in whole contracts.";
pub const MSG_LIMIT_PRICE: &str = "Required for limit orders.";
pub const MSG_STOP_PRICE: &str = "Required for stop orders.";
pub const MSG_TRAILING_OFFSET: &str = "Required for trailing orders.";
pub const MSG_LIMIT_OFFSET: &str = "Required for trailing stop-limit orders.";
pub const MSG_EXPIRES_AT: &str = "Pick a future expiry date and time.";
pub const MSG_VWAP_TWAP_TYPE: &str = "VWAP and TWAP work with market or limit orders only.";
pub const MSG_DMA_TYPE: &str = "DMA works with limit orders only.";
pub const MSG_STRATEGY_DAY: &str = "This strategy needs a Day order.";
pub const MSG_STRATEGY_EXT_HOURS: &str = "This strategy can't trade outside regular hours.";
pub const MSG_OTC_SOR: &str = "OTC stocks only support smart routing (SOR).";
pub const MSG_DECIMALS: &str = "Too many decimal places.";
pub const MSG_DMA_DESTINATION: &str = "DMA needs a destination.";
// Not V-rules: guards against enum values the ticket never offers (they deserialise to
// `Other`). Kept so an unknown value can never reach the API.
pub const MSG_SIDE: &str = "Choose Buy or Sell.";
pub const MSG_ORDER_TYPE: &str = "Choose an order type.";
pub const MSG_TIF: &str = "Choose a time in force.";
pub const MSG_STRATEGY: &str = "Choose a strategy.";

/// V-4 message for a symbol.
pub fn msg_fractional(symbol: &str) -> String {
    format!("{symbol} can't be traded in fractional shares.")
}

/// Most decimals a price may have when the instrument has no tick rules (V-16).
pub const MAX_PRICE_DECIMALS: usize = 4;

/// Listing venues (MIC codes) treated as OTC for V-15. Anything starting with "OTC" also
/// counts. When unsure, the broker rejects the order and we show its error (SAFETY.md).
const OTC_VENUES: &[&str] = &[
    "OTCM", "OTCB", "OTCQ", "OTCN", "OOTC", "PINX", "PINC", "PINL", "PSGM", "EXPM", "XOTC",
];

/// True when `venue` is an OTC market (V-15).
pub fn is_otc_venue(venue: &str) -> bool {
    let v = venue.trim().to_ascii_uppercase();
    v.starts_with("OTC") || OTC_VENUES.contains(&v.as_str())
}

/// True for a padded OSI option symbol such as `"TSLA  250117C00190000"`: 21 chars, the
/// last 15 being `YYMMDD`, `C`/`P` and an 8-digit strike.
pub fn looks_like_osi(symbol: &str) -> bool {
    let b = symbol.as_bytes();
    if b.len() != 21 {
        return false;
    }
    let tail = &b[6..];
    tail[..6].iter().all(u8::is_ascii_digit)
        && matches!(tail[6], b'C' | b'P')
        && tail[7..].iter().all(u8::is_ascii_digit)
}

/// What validation needs besides the draft.
#[derive(Debug, Clone, Copy)]
pub struct ValidationContext<'a> {
    /// The instrument the symbol resolved to; `None` when it didn't resolve (V-1 fails).
    pub instrument: Option<&'a Instrument>,
    /// Current time, for V-10. Injected so tests are deterministic.
    pub now: DateTime<Utc>,
}

impl ValidationContext<'_> {
    fn is_option(&self, draft: &OrderDraft) -> bool {
        match self.instrument.and_then(|i| i.instrument_type) {
            Some(t) => t == SecurityType::Option,
            None => looks_like_osi(&draft.symbol),
        }
    }
}

fn add(errors: &mut FieldErrors, field: &str, message: impl Into<String>) {
    // First error for a field wins (rules run in SAFETY.md order).
    errors
        .entry(field.to_string())
        .or_insert_with(|| message.into());
}

/// A field's value parsed as a decimal strictly greater than zero.
fn positive(field: &Option<String>) -> Option<Decimal> {
    present(field)
        .and_then(parse_decimal)
        .filter(|d| *d > Decimal::ZERO)
}

/// V-16: is `price` allowed by the tick rules, or by the 4-decimal default when no band
/// covers it? `raw` is the text the user typed.
fn price_increment_ok(raw: &str, price: Decimal, tick_rules: &[TickRule]) -> bool {
    let band = tick_rules
        .iter()
        .find(|r| price >= r.start_price && r.end_price.is_none_or(|end| price < end));
    match band {
        Some(rule) if rule.tick_size > Decimal::ZERO => (price % rule.tick_size).is_zero(),
        _ => significant_decimals(raw).is_some_and(|n| n <= MAX_PRICE_DECIMALS),
    }
}

/// Runs V-1…V-16 and V-18 on `draft` and returns every field error (empty = valid).
/// V-9 never errors: unused fields are ignored here and removed by
/// [`OrderDraft::stripped`] before sending.
pub fn validate_fields(draft: &OrderDraft, ctx: &ValidationContext<'_>) -> FieldErrors {
    let mut errors = FieldErrors::new();

    // Unknown enum values.
    if draft.side == Side::Other {
        add(&mut errors, "side", MSG_SIDE);
    }
    if draft.order_type == OrderType::Other {
        add(&mut errors, "orderType", MSG_ORDER_TYPE);
    }
    if draft.time_in_force == TimeInForce::Other {
        add(&mut errors, "timeInForce", MSG_TIF);
    }
    if draft.strategy == StrategyKind::Other {
        add(&mut errors, "strategy", MSG_STRATEGY);
    }

    // V-1: symbol non-empty and resolved to a tradable instrument.
    let tradable = ctx.instrument.is_some_and(|i| i.is_tradable);
    if draft.symbol.trim().is_empty() || !tradable {
        add(&mut errors, "symbol", MSG_SYMBOL);
    }

    // V-2: quantity is a decimal > 0.
    match parse_decimal(&draft.quantity).filter(|q| *q > Decimal::ZERO) {
        None => add(&mut errors, "quantity", MSG_QUANTITY),
        Some(qty) => {
            let whole = qty.fract().is_zero();
            if ctx.is_option(draft) {
                // V-3: options trade in whole contracts.
                if !whole {
                    add(&mut errors, "quantity", MSG_WHOLE_CONTRACTS);
                }
            } else if let Some(inst) = ctx.instrument {
                // V-4: fractional shares only if the instrument allows them.
                if !whole && !inst.is_fractionable {
                    add(&mut errors, "quantity", msg_fractional(&draft.symbol));
                }
            }
        }
    }

    // V-5: LIMIT / STOP_LIMIT need a limit price > 0.
    if draft.uses_limit_price() && positive(&draft.limit_price).is_none() {
        add(&mut errors, "limitPrice", MSG_LIMIT_PRICE);
    }
    // V-6: STOP / STOP_LIMIT need a stop price > 0.
    if draft.uses_stop_price() && positive(&draft.stop_price).is_none() {
        add(&mut errors, "stopPrice", MSG_STOP_PRICE);
    }
    // V-7: trailing types need an offset > 0 and its type.
    if draft.uses_trailing_offset() {
        let has_type = matches!(
            draft.trailing_offset_type,
            Some(TrailingOffsetType::Price | TrailingOffsetType::Bps)
        );
        if positive(&draft.trailing_offset).is_none() || !has_type {
            add(&mut errors, "trailingOffset", MSG_TRAILING_OFFSET);
        }
    }
    // V-8: TRAILING_STOP_LIMIT needs a signed, non-zero limit offset.
    if draft.uses_limit_offset() {
        let ok = present(&draft.limit_offset)
            .and_then(parse_decimal)
            .is_some_and(|d| !d.is_zero());
        if !ok {
            add(&mut errors, "limitOffset", MSG_LIMIT_OFFSET);
        }
    }

    // V-10: GOOD_TILL_DATE needs a future expiry.
    if draft.time_in_force == TimeInForce::GoodTillDate {
        let ok = present(&draft.expires_at)
            .and_then(parse_timestamp)
            .is_some_and(|t| t > ctx.now);
        if !ok {
            add(&mut errors, "expiresAt", MSG_EXPIRES_AT);
        }
    }

    let algo = matches!(
        draft.strategy,
        StrategyKind::Vwap | StrategyKind::Twap | StrategyKind::Dma
    );
    // V-11: VWAP / TWAP only with MARKET or LIMIT.
    if matches!(draft.strategy, StrategyKind::Vwap | StrategyKind::Twap)
        && !matches!(draft.order_type, OrderType::Market | OrderType::Limit)
    {
        add(&mut errors, "strategy", MSG_VWAP_TWAP_TYPE);
    }
    // V-12: DMA only with LIMIT.
    if draft.strategy == StrategyKind::Dma && draft.order_type != OrderType::Limit {
        add(&mut errors, "strategy", MSG_DMA_TYPE);
    }
    // V-13: VWAP / TWAP / DMA need DAY.
    if algo && draft.time_in_force != TimeInForce::Day {
        add(&mut errors, "timeInForce", MSG_STRATEGY_DAY);
    }
    // V-14: VWAP / TWAP / DMA can't use extended hours.
    if algo && draft.extended_hours {
        add(&mut errors, "extendedHours", MSG_STRATEGY_EXT_HOURS);
    }
    // V-15: OTC common stock only supports SOR.
    if let Some(inst) = ctx.instrument
        && inst.instrument_type == Some(SecurityType::CommonStock)
        && is_otc_venue(&inst.venue)
        && draft.strategy != StrategyKind::Sor
    {
        add(&mut errors, "strategy", MSG_OTC_SOR);
    }

    // V-16: price increments (only for prices that passed V-5 / V-6).
    let tick_rules: &[TickRule] = ctx.instrument.map_or(&[], |i| i.tick_rules.as_slice());
    for (field, value, used) in [
        ("limitPrice", &draft.limit_price, draft.uses_limit_price()),
        ("stopPrice", &draft.stop_price, draft.uses_stop_price()),
    ] {
        if !used {
            continue;
        }
        if let (Some(raw), Some(price)) = (present(value), positive(value))
            && !price_increment_ok(raw, price, tick_rules)
        {
            add(&mut errors, field, MSG_DECIMALS);
        }
    }

    // V-18: DMA needs a destination.
    if draft.strategy == StrategyKind::Dma && present(&draft.dma_destination).is_none() {
        add(&mut errors, "dmaDestination", MSG_DMA_DESTINATION);
    }

    errors
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orders::draft::tests::limit_buy;
    use chrono::TimeZone;
    use rust_decimal_macros::dec;

    fn now() -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, 7, 15, 0, 0)
            .single()
            .expect("valid date")
    }

    fn stock(symbol: &str) -> Instrument {
        Instrument {
            id: "11111111-1111-7111-8111-111111111111".into(),
            symbol: symbol.into(),
            name: None,
            instrument_type: Some(SecurityType::CommonStock),
            venue: "XNAS".into(),
            country_of_issue: "US".into(),
            currency: "USD".into(),
            is_tradable: true,
            is_fractionable: true,
            is_marginable: true,
            is_liquidation_only: false,
            is_new_issue: false,
            is_ptp: false,
            is_threshold_security: false,
            is_short_prohibited: false,
            easy_to_borrow: true,
            shortable_attribute: None,
            not_shortable_reasons: None,
            long_margin_rate: None,
            short_margin_rate: None,
            previous_close: None,
            cax_adjusted_previous_close: None,
            adv: None,
            notional_adv: None,
            tick_rules: vec![],
            options_expiry_dates: None,
            options_contract_expiry_dates: None,
        }
    }

    fn option() -> Instrument {
        Instrument {
            symbol: "TSLA  250117C00190000".into(),
            instrument_type: Some(SecurityType::Option),
            venue: "OPRA".into(),
            is_fractionable: false,
            ..stock("TSLA  250117C00190000")
        }
    }

    fn check(draft: &OrderDraft, inst: &Instrument) -> FieldErrors {
        validate_fields(
            draft,
            &ValidationContext {
                instrument: Some(inst),
                now: now(),
            },
        )
    }

    fn err<'a>(errors: &'a FieldErrors, field: &str) -> Option<&'a str> {
        errors.get(field).map(String::as_str)
    }

    #[test]
    fn valid_limit_buy_has_no_errors() {
        assert!(check(&limit_buy(), &stock("AAPL")).is_empty());
    }

    #[test]
    fn v1_symbol_pass() {
        let e = check(&limit_buy(), &stock("AAPL"));
        assert_eq!(err(&e, "symbol"), None);
    }

    #[test]
    fn v1_symbol_fail_empty_unresolved_or_untradable() {
        let mut d = limit_buy();
        d.symbol = "  ".into();
        assert_eq!(err(&check(&d, &stock("AAPL")), "symbol"), Some(MSG_SYMBOL));

        let unresolved = validate_fields(
            &limit_buy(),
            &ValidationContext {
                instrument: None,
                now: now(),
            },
        );
        assert_eq!(err(&unresolved, "symbol"), Some(MSG_SYMBOL));

        let halted = Instrument {
            is_tradable: false,
            ..stock("AAPL")
        };
        assert_eq!(
            err(&check(&limit_buy(), &halted), "symbol"),
            Some(MSG_SYMBOL)
        );
    }

    #[test]
    fn v2_quantity_pass() {
        let mut d = limit_buy();
        for q in ["1", "0.5", "1000", " 3 "] {
            d.quantity = q.into();
            assert_eq!(err(&check(&d, &stock("AAPL")), "quantity"), None, "{q}");
        }
    }

    #[test]
    fn v2_quantity_fail() {
        let mut d = limit_buy();
        for q in ["", "0", "-1", "abc", "1e3", "0.000"] {
            d.quantity = q.into();
            assert_eq!(
                err(&check(&d, &stock("AAPL")), "quantity"),
                Some(MSG_QUANTITY),
                "{q:?}"
            );
        }
    }

    #[test]
    fn v3_option_whole_contracts_pass() {
        let mut d = limit_buy();
        d.symbol = "TSLA  250117C00190000".into();
        d.quantity = "2".into();
        assert_eq!(err(&check(&d, &option()), "quantity"), None);
        d.quantity = "2.000".into();
        assert_eq!(err(&check(&d, &option()), "quantity"), None);
    }

    #[test]
    fn v3_option_whole_contracts_fail() {
        let mut d = limit_buy();
        d.symbol = "TSLA  250117C00190000".into();
        d.quantity = "1.5".into();
        assert_eq!(
            err(&check(&d, &option()), "quantity"),
            Some(MSG_WHOLE_CONTRACTS)
        );
    }

    #[test]
    fn v3_osi_symbol_counts_as_option_when_type_unknown() {
        let mut d = limit_buy();
        d.symbol = "TSLA  250117C00190000".into();
        d.quantity = "1.5".into();
        let untyped = Instrument {
            instrument_type: None,
            ..option()
        };
        assert_eq!(
            err(&check(&d, &untyped), "quantity"),
            Some(MSG_WHOLE_CONTRACTS)
        );
    }

    #[test]
    fn v4_fractional_pass_when_fractionable() {
        let mut d = limit_buy();
        d.quantity = "0.25".into();
        assert_eq!(err(&check(&d, &stock("AAPL")), "quantity"), None);
    }

    #[test]
    fn v4_fractional_fail_when_not_fractionable() {
        let mut d = limit_buy();
        d.symbol = "BRK.A".into();
        d.quantity = "0.25".into();
        let inst = Instrument {
            is_fractionable: false,
            ..stock("BRK.A")
        };
        assert_eq!(
            err(&check(&d, &inst), "quantity"),
            Some("BRK.A can't be traded in fractional shares.")
        );
        d.quantity = "3".into();
        assert_eq!(err(&check(&d, &inst), "quantity"), None);
    }

    #[test]
    fn v5_limit_price_pass() {
        let mut d = limit_buy();
        d.order_type = OrderType::StopLimit;
        d.stop_price = Some("99".into());
        assert_eq!(err(&check(&d, &stock("AAPL")), "limitPrice"), None);
    }

    #[test]
    fn v5_limit_price_fail() {
        for t in [OrderType::Limit, OrderType::StopLimit] {
            for p in [None, Some(""), Some("0"), Some("-1"), Some("x")] {
                let mut d = limit_buy();
                d.order_type = t;
                d.stop_price = Some("99".into());
                d.limit_price = p.map(Into::into);
                assert_eq!(
                    err(&check(&d, &stock("AAPL")), "limitPrice"),
                    Some(MSG_LIMIT_PRICE),
                    "{t:?} {p:?}"
                );
            }
        }
    }

    #[test]
    fn v6_stop_price_pass_and_fail() {
        let mut d = limit_buy();
        d.order_type = OrderType::Stop;
        d.stop_price = Some("95.10".into());
        assert_eq!(err(&check(&d, &stock("AAPL")), "stopPrice"), None);
        d.stop_price = None;
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "stopPrice"),
            Some(MSG_STOP_PRICE)
        );
        d.order_type = OrderType::StopLimit;
        d.stop_price = Some("0".into());
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "stopPrice"),
            Some(MSG_STOP_PRICE)
        );
    }

    #[test]
    fn v7_trailing_offset_pass() {
        let mut d = limit_buy();
        d.order_type = OrderType::TrailingStop;
        d.trailing_offset = Some("50".into());
        d.trailing_offset_type = Some(TrailingOffsetType::Bps);
        assert!(check(&d, &stock("AAPL")).is_empty());
    }

    #[test]
    fn v7_trailing_offset_fail_missing_value_or_type() {
        let mut d = limit_buy();
        d.order_type = OrderType::TrailingStop;
        d.trailing_offset = None;
        d.trailing_offset_type = Some(TrailingOffsetType::Price);
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "trailingOffset"),
            Some(MSG_TRAILING_OFFSET)
        );
        d.trailing_offset = Some("1".into());
        d.trailing_offset_type = None;
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "trailingOffset"),
            Some(MSG_TRAILING_OFFSET)
        );
        d.trailing_offset_type = Some(TrailingOffsetType::Other);
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "trailingOffset"),
            Some(MSG_TRAILING_OFFSET)
        );
    }

    #[test]
    fn v8_limit_offset_pass_signed() {
        let mut d = limit_buy();
        d.order_type = OrderType::TrailingStopLimit;
        d.trailing_offset = Some("2.00".into());
        d.trailing_offset_type = Some(TrailingOffsetType::Price);
        for lo in ["0.50", "-0.50"] {
            d.limit_offset = Some(lo.into());
            assert!(check(&d, &stock("AAPL")).is_empty(), "{lo}");
        }
    }

    #[test]
    fn v8_limit_offset_fail_missing_or_zero() {
        let mut d = limit_buy();
        d.order_type = OrderType::TrailingStopLimit;
        d.trailing_offset = Some("2.00".into());
        d.trailing_offset_type = Some(TrailingOffsetType::Price);
        for lo in [None, Some("0"), Some("-0.00"), Some("abc")] {
            d.limit_offset = lo.map(Into::into);
            assert_eq!(
                err(&check(&d, &stock("AAPL")), "limitOffset"),
                Some(MSG_LIMIT_OFFSET),
                "{lo:?}"
            );
        }
    }

    #[test]
    fn v9_unused_fields_are_not_errors() {
        let mut d = limit_buy();
        d.order_type = OrderType::Market;
        d.limit_price = Some("garbage".into());
        d.stop_price = Some("-5".into());
        d.trailing_offset = Some("x".into());
        d.limit_offset = Some("0".into());
        d.expires_at = Some("yesterday".into());
        assert!(check(&d, &stock("AAPL")).is_empty());
        // …and they are stripped before sending.
        let req = d
            .to_request(
                "ip-x",
                dec!(1),
                crate::clearstreet::models::PositionIntent::Open,
            )
            .expect("valid");
        assert_eq!(req.limit_price, None);
        assert_eq!(req.stop_price, None);
        assert_eq!(req.trailing_offset, None);
        assert_eq!(req.limit_offset, None);
        assert_eq!(req.expires_at, None);
    }

    #[test]
    fn v10_expires_at_pass() {
        let mut d = limit_buy();
        d.time_in_force = TimeInForce::GoodTillDate;
        d.expires_at = Some("2026-12-08T21:00:00Z".into());
        assert!(check(&d, &stock("AAPL")).is_empty());
        d.expires_at = Some("2026-12-07T10:00:01-05:00".into()); // 15:00:01Z
        assert!(check(&d, &stock("AAPL")).is_empty());
    }

    #[test]
    fn v10_expires_at_fail() {
        let mut d = limit_buy();
        d.time_in_force = TimeInForce::GoodTillDate;
        for e in [
            None,
            Some(""),
            Some("2026-12-07T15:00:00Z"), // == now, not future
            Some("2026-12-06T21:00:00Z"),
            Some("2026-12-08"),
            Some("not a date"),
        ] {
            d.expires_at = e.map(Into::into);
            assert_eq!(
                err(&check(&d, &stock("AAPL")), "expiresAt"),
                Some(MSG_EXPIRES_AT),
                "{e:?}"
            );
        }
    }

    #[test]
    fn v11_vwap_twap_pass_with_market_or_limit() {
        for s in [StrategyKind::Vwap, StrategyKind::Twap] {
            for t in [OrderType::Market, OrderType::Limit] {
                let mut d = limit_buy();
                d.strategy = s;
                d.order_type = t;
                assert!(check(&d, &stock("AAPL")).is_empty(), "{s:?} {t:?}");
            }
        }
    }

    #[test]
    fn v11_vwap_twap_fail_with_other_types() {
        let mut d = limit_buy();
        d.strategy = StrategyKind::Twap;
        d.order_type = OrderType::Stop;
        d.stop_price = Some("90".into());
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "strategy"),
            Some(MSG_VWAP_TWAP_TYPE)
        );
    }

    #[test]
    fn v12_dma_pass_with_limit() {
        let mut d = limit_buy();
        d.strategy = StrategyKind::Dma;
        d.dma_destination = Some("XNAS".into());
        assert!(check(&d, &stock("AAPL")).is_empty());
    }

    #[test]
    fn v12_dma_fail_with_market() {
        let mut d = limit_buy();
        d.strategy = StrategyKind::Dma;
        d.dma_destination = Some("XNAS".into());
        d.order_type = OrderType::Market;
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "strategy"),
            Some(MSG_DMA_TYPE)
        );
    }

    #[test]
    fn v13_strategy_needs_day() {
        let mut d = limit_buy();
        d.strategy = StrategyKind::Vwap;
        assert_eq!(err(&check(&d, &stock("AAPL")), "timeInForce"), None);
        d.time_in_force = TimeInForce::GoodTillCancel;
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "timeInForce"),
            Some(MSG_STRATEGY_DAY)
        );
        // SOR is fine with any TIF.
        d.strategy = StrategyKind::Sor;
        assert_eq!(err(&check(&d, &stock("AAPL")), "timeInForce"), None);
    }

    #[test]
    fn v14_strategy_no_extended_hours() {
        let mut d = limit_buy();
        d.strategy = StrategyKind::Dma;
        d.dma_destination = Some("XNAS".into());
        assert_eq!(err(&check(&d, &stock("AAPL")), "extendedHours"), None);
        d.extended_hours = true;
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "extendedHours"),
            Some(MSG_STRATEGY_EXT_HOURS)
        );
        d.strategy = StrategyKind::Sor;
        assert_eq!(err(&check(&d, &stock("AAPL")), "extendedHours"), None);
    }

    #[test]
    fn v15_otc_stock_sor_pass() {
        let otc = Instrument {
            venue: "OTCM".into(),
            ..stock("ABCDF")
        };
        assert!(check(&limit_buy(), &otc).is_empty());
    }

    #[test]
    fn v15_otc_stock_other_strategy_fail() {
        for venue in ["OTCM", "PINX", "ootc"] {
            let otc = Instrument {
                venue: venue.into(),
                ..stock("ABCDF")
            };
            let mut d = limit_buy();
            d.strategy = StrategyKind::Vwap;
            assert_eq!(
                err(&check(&d, &otc), "strategy"),
                Some(MSG_OTC_SOR),
                "{venue}"
            );
        }
        // A listed stock may use VWAP.
        let mut d = limit_buy();
        d.strategy = StrategyKind::Vwap;
        assert_eq!(err(&check(&d, &stock("AAPL")), "strategy"), None);
    }

    #[test]
    fn v16_decimals_pass() {
        let mut d = limit_buy();
        for p in ["100", "100.1234", "100.12340000"] {
            d.limit_price = Some(p.into());
            assert_eq!(err(&check(&d, &stock("AAPL")), "limitPrice"), None, "{p}");
        }
    }

    #[test]
    fn v16_decimals_fail() {
        let mut d = limit_buy();
        d.limit_price = Some("100.12345".into());
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "limitPrice"),
            Some(MSG_DECIMALS)
        );
        let mut d = limit_buy();
        d.order_type = OrderType::Stop;
        d.stop_price = Some("0.00001".into());
        assert_eq!(
            err(&check(&d, &stock("AAPL")), "stopPrice"),
            Some(MSG_DECIMALS)
        );
    }

    #[test]
    fn v16_tick_rules_take_precedence() {
        let inst = Instrument {
            tick_rules: vec![
                TickRule {
                    start_price: dec!(0),
                    end_price: Some(dec!(3.00)),
                    tick_size: dec!(0.05),
                },
                TickRule {
                    start_price: dec!(3.00),
                    end_price: None,
                    tick_size: dec!(0.10),
                },
            ],
            ..option()
        };
        let mut d = limit_buy();
        d.symbol = inst.symbol.clone();
        for (p, ok) in [
            ("2.95", true),
            ("2.97", false),
            ("3.00", true),
            ("3.05", false),
            ("12.30", true),
        ] {
            d.limit_price = Some(p.into());
            let e = check(&d, &inst);
            assert_eq!(err(&e, "limitPrice").is_none(), ok, "{p}");
        }
    }

    #[test]
    fn v18_dma_destination_pass_and_fail() {
        let mut d = limit_buy();
        d.strategy = StrategyKind::Dma;
        d.dma_destination = Some("XNAS".into());
        assert_eq!(err(&check(&d, &stock("AAPL")), "dmaDestination"), None);
        for dest in [None, Some(""), Some("   ")] {
            d.dma_destination = dest.map(Into::into);
            assert_eq!(
                err(&check(&d, &stock("AAPL")), "dmaDestination"),
                Some(MSG_DMA_DESTINATION)
            );
        }
    }

    #[test]
    fn collects_all_field_errors_at_once() {
        let mut d = limit_buy();
        d.symbol = String::new();
        d.quantity = "0".into();
        d.limit_price = None;
        d.strategy = StrategyKind::Dma;
        d.time_in_force = TimeInForce::GoodTillDate;
        d.extended_hours = true;
        let e = validate_fields(
            &d,
            &ValidationContext {
                instrument: None,
                now: now(),
            },
        );
        for field in [
            "symbol",
            "quantity",
            "limitPrice",
            "expiresAt",
            "timeInForce",
            "extendedHours",
            "dmaDestination",
        ] {
            assert!(e.contains_key(field), "missing {field}: {e:?}");
        }
    }

    #[test]
    fn unknown_enum_values_are_field_errors() {
        let mut d = limit_buy();
        d.side = Side::Other;
        d.order_type = OrderType::Other;
        d.time_in_force = TimeInForce::Other;
        d.strategy = StrategyKind::Other;
        let e = check(&d, &stock("AAPL"));
        assert_eq!(err(&e, "side"), Some(MSG_SIDE));
        assert_eq!(err(&e, "orderType"), Some(MSG_ORDER_TYPE));
        assert_eq!(err(&e, "timeInForce"), Some(MSG_TIF));
        assert_eq!(err(&e, "strategy"), Some(MSG_STRATEGY));
    }

    #[test]
    fn osi_detection() {
        assert!(looks_like_osi("TSLA  250117C00190000"));
        assert!(looks_like_osi("SPY   261218P00500000"));
        assert!(!looks_like_osi("TSLA 250117C00190000"));
        assert!(!looks_like_osi("AAPL"));
        assert!(!looks_like_osi("TSLA  250117X00190000"));
    }
}
