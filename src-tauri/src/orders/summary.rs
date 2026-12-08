//! One-line order descriptions built from the exact `NewOrderRequest` that will be sent,
//! for the batch preview rows (IPC.md `PlannedOrder.summary`, e.g.
//! `"SELL 40 XLE LMT 89.40 DAY · CLOSE"`) and the native submit dialog (UI_SPEC §6.3).
//!
//! Built from the request, not the draft, so what the user confirms is what goes out
//! (SAFETY.md S-5). Display formatting only: values are never parsed back.

use rust_decimal::{Decimal, RoundingStrategy};

use crate::clearstreet::models::{
    NewOrderRequest, Order, OrderStrategy, OrderType, PositionIntent, Side, TimeInForce,
    TrailingOffsetType,
};
use crate::orders::DraftSource;

/// Where the line is shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineStyle {
    /// Batch rows and audit: `… DAY · CLOSE`.
    Summary,
    /// Native dialog (UI_SPEC §6.3): `… DAY CLOSE`.
    Dialog,
}

/// UI_SPEC §2 `fmtPrice`: at least 2 decimals; more only when they are non-zero (all of
/// them are kept, so nothing that is sent is hidden).
pub fn fmt_price(value: Decimal) -> String {
    let mut v = value.normalize();
    if v.scale() < 2 {
        v.rescale(2);
    }
    v.to_string()
}

/// Quantity without trailing zeros (`"10"`, `"0.5"`).
pub fn fmt_qty(value: Decimal) -> String {
    value.normalize().to_string()
}

/// UI_SPEC §2 `fmtMoney`: `$148,203.17`, negative `−$3,564.80` (U+2212).
pub fn fmt_money(value: Decimal) -> String {
    let rounded = value.round_dp_with_strategy(2, RoundingStrategy::MidpointAwayFromZero);
    let mut abs = rounded.abs();
    abs.rescale(2);
    let text = abs.to_string();
    let (int_part, frac_part) = text.split_once('.').unwrap_or((text.as_str(), "00"));
    let mut grouped = String::with_capacity(int_part.len() + int_part.len() / 3);
    for (i, ch) in int_part.chars().enumerate() {
        if i > 0 && (int_part.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    let sign = if rounded.is_sign_negative() && !rounded.is_zero() {
        "\u{2212}"
    } else {
        ""
    };
    format!("{sign}${grouped}.{frac_part}")
}

fn side_text(side: Side) -> &'static str {
    match side {
        Side::Buy => "BUY",
        Side::Sell => "SELL",
        Side::Other => "?",
    }
}

fn offset_text(offset: Option<Decimal>, kind: Option<TrailingOffsetType>) -> String {
    match (offset, kind) {
        (Some(o), Some(TrailingOffsetType::Bps)) => format!("{}bps", fmt_qty(o)),
        (Some(o), _) => fmt_price(o),
        (None, _) => "?".to_string(),
    }
}

fn price_text(p: Option<Decimal>) -> String {
    p.map_or_else(|| "?".to_string(), fmt_price)
}

fn type_text(req: &NewOrderRequest) -> String {
    match req.order_type {
        OrderType::Market => "MKT".to_string(),
        OrderType::Limit => format!("LMT {}", price_text(req.limit_price)),
        OrderType::Stop => format!("STP {}", price_text(req.stop_price)),
        OrderType::StopLimit => format!(
            "STP {} LMT {}",
            price_text(req.stop_price),
            price_text(req.limit_price)
        ),
        OrderType::TrailingStop => format!(
            "TRAIL {}",
            offset_text(req.trailing_offset, req.trailing_offset_type)
        ),
        OrderType::TrailingStopLimit => format!(
            "TRAIL {} LMT OFS {}",
            offset_text(req.trailing_offset, req.trailing_offset_type),
            req.limit_offset.map_or_else(|| "?".to_string(), fmt_qty)
        ),
        OrderType::Other => "?".to_string(),
    }
}

fn tif_text(req: &NewOrderRequest) -> String {
    match req.time_in_force {
        TimeInForce::Day => "DAY".to_string(),
        TimeInForce::GoodTillCancel => "GTC".to_string(),
        TimeInForce::ImmediateOrCancel => "IOC".to_string(),
        TimeInForce::FillOrKill => "FOK".to_string(),
        TimeInForce::GoodTillDate => match req.expires_at {
            Some(t) => format!("GTD {}", t.format("%Y-%m-%d %H:%M UTC")),
            None => "GTD".to_string(),
        },
        TimeInForce::AtOpen => "OPG".to_string(),
        TimeInForce::AtClose => "CLS".to_string(),
        TimeInForce::Other => "?".to_string(),
    }
}

fn strategy_text(req: &NewOrderRequest) -> Option<String> {
    match req.strategy.as_ref()? {
        OrderStrategy::Sor => None,
        OrderStrategy::Vwap { .. } => Some("VWAP".to_string()),
        OrderStrategy::Twap { .. } => Some("TWAP".to_string()),
        OrderStrategy::Dma { destination } => Some(format!("DMA {destination}")),
        OrderStrategy::Other => Some("?".to_string()),
    }
}

fn intent_text(req: &NewOrderRequest) -> &'static str {
    match (req.position_intent, req.side) {
        (Some(PositionIntent::Close), _) => "CLOSE",
        (Some(PositionIntent::Open), Side::Sell) => "OPEN (short)",
        (Some(PositionIntent::Open), _) => "OPEN",
        (None, _) => "?",
    }
}

/// `{SIDE} {QTY} {SYMBOL} {TYPE} {PRICE} {TIF} [{STRATEGY}] [EXT]`.
fn base_line(req: &NewOrderRequest) -> String {
    let mut parts = vec![
        side_text(req.side).to_string(),
        fmt_qty(req.quantity),
        req.symbol
            .clone()
            .or_else(|| req.instrument_id.clone())
            .unwrap_or_else(|| "?".to_string()),
        type_text(req),
        tif_text(req),
    ];
    if let Some(s) = strategy_text(req) {
        parts.push(s);
    }
    if req.extended_hours == Some(true) {
        parts.push("EXT".to_string());
    }
    parts.join(" ")
}

/// `{SIDE} {QTY} {SYMBOL} {TYPE} {PRICE} {TIF} [{STRATEGY}] [EXT] {CLOSE|OPEN (short)}`.
/// The symbol is exact (OSI spaces kept). Omni drafts end in ` · from Omni`.
pub fn order_line(req: &NewOrderRequest, source: DraftSource, style: LineStyle) -> String {
    let mut line = base_line(req);
    match style {
        LineStyle::Summary => line.push_str(" \u{b7} "),
        LineStyle::Dialog => line.push(' '),
    }
    line.push_str(intent_text(req));
    if source == DraftSource::Omni {
        line.push_str(" \u{b7} from Omni");
    }
    line
}

/// The fields of an existing order that the one-line description uses, as a request
/// (no intent: orders don't report it).
pub fn order_as_request(order: &Order) -> NewOrderRequest {
    NewOrderRequest {
        id: Some(order.client_order_id.clone()),
        symbol: order.symbol.clone(),
        instrument_id: order.instrument_id.clone(),
        side: order.side,
        quantity: order.quantity,
        order_type: order.order_type,
        time_in_force: order.time_in_force,
        limit_price: order.limit_price,
        stop_price: order.stop_price,
        trailing_offset: order.trailing_offset,
        trailing_offset_type: order.trailing_offset_type,
        limit_offset: order.limit_offset,
        expires_at: order.expires_at,
        extended_hours: order.extended_hours,
        strategy: order.strategy.clone(),
        position_intent: None,
    }
}

/// One line for an order ClearStreet already holds (cancel / replace dialogs, UI_SPEC
/// §6.3): `BUY 10 TSLA LMT 48.00 DAY`, plus ` · 5 filled` when partly filled.
pub fn existing_order_line(order: &Order) -> String {
    let mut line = base_line(&order_as_request(order));
    if order.filled_quantity > Decimal::ZERO {
        line.push_str(&format!(
            " \u{b7} {} filled",
            fmt_qty(order.filled_quantity)
        ));
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::orders::draft::tests::limit_buy;
    use rust_decimal_macros::dec;

    fn req(
        draft: &crate::orders::OrderDraft,
        qty: Decimal,
        intent: PositionIntent,
    ) -> NewOrderRequest {
        draft.to_request("ip-x", qty, intent).expect("request")
    }

    #[test]
    fn price_qty_and_money_formats() {
        assert_eq!(fmt_price(dec!(89.4)), "89.40");
        assert_eq!(fmt_price(dec!(212.4800)), "212.48");
        assert_eq!(fmt_price(dec!(0.0525)), "0.0525");
        assert_eq!(fmt_price(dec!(150)), "150.00");
        assert_eq!(fmt_qty(dec!(10.500)), "10.5");
        assert_eq!(fmt_qty(dec!(40)), "40");
        assert_eq!(fmt_money(dec!(148203.17)), "$148,203.17");
        assert_eq!(fmt_money(dec!(-3564.8)), "\u{2212}$3,564.80");
        assert_eq!(fmt_money(dec!(0)), "$0.00");
        assert_eq!(fmt_money(dec!(999.995)), "$1,000.00");
        assert_eq!(fmt_money(dec!(100)), "$100.00");
        assert_eq!(fmt_money(dec!(1234567)), "$1,234,567.00");
    }

    #[test]
    fn summary_matches_ipc_example() {
        let mut d = limit_buy();
        d.side = Side::Sell;
        d.symbol = "XLE".into();
        d.limit_price = Some("89.40".into());
        let r = req(&d, dec!(40), PositionIntent::Close);
        assert_eq!(
            order_line(&r, DraftSource::Ticket, LineStyle::Summary),
            "SELL 40 XLE LMT 89.40 DAY \u{b7} CLOSE"
        );
        assert_eq!(
            order_line(&r, DraftSource::Ticket, LineStyle::Dialog),
            "SELL 40 XLE LMT 89.40 DAY CLOSE"
        );
        let short = req(&d, dec!(60), PositionIntent::Open);
        assert_eq!(
            order_line(&short, DraftSource::Omni, LineStyle::Dialog),
            "SELL 60 XLE LMT 89.40 DAY OPEN (short) \u{b7} from Omni"
        );
    }

    #[test]
    fn every_type_and_osi_symbol_kept_exact() {
        let mut d = limit_buy();
        d.symbol = "TSLA  250117C00190000".into();
        d.order_type = OrderType::StopLimit;
        d.stop_price = Some("17".into());
        d.limit_price = Some("17.85".into());
        d.time_in_force = TimeInForce::GoodTillCancel;
        let r = req(&d, dec!(2), PositionIntent::Open);
        assert_eq!(
            order_line(&r, DraftSource::Ticket, LineStyle::Summary),
            "BUY 2 TSLA  250117C00190000 STP 17.00 LMT 17.85 GTC \u{b7} OPEN"
        );

        let mut t = limit_buy();
        t.order_type = OrderType::TrailingStopLimit;
        t.trailing_offset = Some("115".into());
        t.trailing_offset_type = Some(TrailingOffsetType::Bps);
        t.limit_offset = Some("-0.50".into());
        t.extended_hours = true;
        let r = req(&t, dec!(1), PositionIntent::Open);
        assert_eq!(
            order_line(&r, DraftSource::Ticket, LineStyle::Summary),
            "BUY 1 AAPL TRAIL 115bps LMT OFS -0.5 DAY EXT \u{b7} OPEN"
        );

        let mut m = limit_buy();
        m.order_type = OrderType::Market;
        m.strategy = crate::orders::StrategyKind::Dma;
        m.dma_destination = Some("XNAS".into());
        let r = req(&m, dec!(1), PositionIntent::Open);
        assert_eq!(
            order_line(&r, DraftSource::Ticket, LineStyle::Summary),
            "BUY 1 AAPL MKT DAY DMA XNAS \u{b7} OPEN"
        );
    }
}
