// Display helpers for Omni structured actions (UI_SPEC §5.8). Pure, no floats: prices and
// quantities stay strings and go through src/lib/format.ts.
import { fmtPrice, fmtQty } from "../../lib/format";
import type {
  OmniStructuredAction,
  OpenChartAction,
  OpenEntitlementConsentAction,
  PrefillModifyOrder,
  PrefillNewOrder,
  PrefillOrderAction,
  ReplaceChanges,
} from "../../lib/types";

const TYPE_ABBREV: Record<PrefillNewOrder["order_type"], string> = {
  MARKET: "MKT",
  LIMIT: "LMT",
  STOP: "STP",
  STOP_LIMIT: "STP LMT",
  TRAILING_STOP: "TRAIL",
  TRAILING_STOP_LIMIT: "TRAIL LMT",
  OTHER: "OTHER",
};

const TIF_ABBREV: Record<PrefillNewOrder["time_in_force"], string> = {
  DAY: "DAY",
  GOOD_TILL_CANCEL: "GTC",
  IMMEDIATE_OR_CANCEL: "IOC",
  FILL_OR_KILL: "FOK",
  GOOD_TILL_DATE: "GTD",
  AT_OPEN: "AT OPEN",
  AT_CLOSE: "AT CLOSE",
  OTHER: "OTHER",
};

function trailingText(offset: string | null | undefined, type: string | null | undefined) {
  if (!offset) return "";
  return type === "BPS" ? `${fmtQty(offset)} bps` : fmtPrice(offset);
}

function priceText(o: PrefillNewOrder): string {
  switch (o.order_type) {
    case "LIMIT":
      return o.limit_price ? fmtPrice(o.limit_price) : "";
    case "STOP":
      return o.stop_price ? fmtPrice(o.stop_price) : "";
    case "STOP_LIMIT":
      return [o.stop_price, o.limit_price]
        .filter((p): p is string => !!p)
        .map(fmtPrice)
        .join(" / ");
    case "TRAILING_STOP":
      return trailingText(o.trailing_offset, o.trailing_offset_type);
    case "TRAILING_STOP_LIMIT": {
      const off = o.limit_offset ? ` +${fmtPrice(o.limit_offset)}` : "";
      return `${trailingText(o.trailing_offset, o.trailing_offset_type)}${off}`;
    }
    default:
      return "";
  }
}

/**
 * Order line of a suggested new order, e.g. `BUY 1 AAPL LMT 150.00 DAY`. The symbol is
 * exact (OSI keeps its spaces): render in mono with `white-space: pre`.
 */
export function prefillOrderLine(o: PrefillNewOrder): string {
  return [
    o.side,
    fmtQty(o.quantity),
    o.symbol ?? o.instrument_id ?? "—",
    TYPE_ABBREV[o.order_type] ?? o.order_type,
    priceText(o),
    TIF_ABBREV[o.time_in_force] ?? o.time_in_force,
  ]
    .filter((p) => p !== "")
    .join(" ");
}

/** Omni's MODIFY fields as `preview_replace` changes (omitted = unchanged). */
export function modifyChanges(o: PrefillModifyOrder): ReplaceChanges {
  const c: ReplaceChanges = {};
  if (o.quantity) c.quantity = o.quantity;
  if (o.limit_price) c.limitPrice = o.limit_price;
  if (o.stop_price) c.stopPrice = o.stop_price;
  if (o.trailing_offset) c.trailingOffset = o.trailing_offset;
  if (o.trailing_offset_type === "PRICE" || o.trailing_offset_type === "BPS") {
    c.trailingOffsetType = o.trailing_offset_type;
  }
  if (o.limit_offset) c.limitOffset = o.limit_offset;
  return c;
}

/** "Limit 178.00 · Qty 5" — the suggested changes, for the SUGGESTED CHANGE card. */
export function modifyChangeText(o: PrefillModifyOrder): string {
  const parts: string[] = [];
  if (o.quantity) parts.push(`Qty ${fmtQty(o.quantity)}`);
  if (o.limit_price) parts.push(`Limit ${fmtPrice(o.limit_price)}`);
  if (o.stop_price) parts.push(`Stop ${fmtPrice(o.stop_price)}`);
  if (o.trailing_offset) {
    parts.push(`Trail ${trailingText(o.trailing_offset, o.trailing_offset_type)}`);
  }
  if (o.limit_offset) parts.push(`Limit offset ${fmtPrice(o.limit_offset)}`);
  return parts.length > 0 ? parts.join(" · ") : "No changes given";
}

/**
 * Omni's chart `timeframe` is a range ("1D", "1W", "1M", "3M", "1Y", "5Y"); the chart
 * window takes a bar interval. Unknown ranges leave the interval to Rust (daily).
 */
export function timeframeToInterval(timeframe: string | null | undefined): string | undefined {
  switch ((timeframe ?? "").trim().toUpperCase()) {
    case "1D":
      return "5";
    case "5D":
    case "1W":
      return "60";
    case "1M":
    case "3M":
    case "6M":
    case "YTD":
    case "1Y":
      return "D";
    case "5Y":
    case "MAX":
      return "W";
    default:
      return undefined;
  }
}

/** A structured action, narrowed by its key. */
export type ParsedAction =
  | { kind: "prefill_order"; action: PrefillOrderAction }
  | { kind: "open_chart"; action: OpenChartAction }
  | { kind: "open_screener" }
  | { kind: "open_entitlement_consent"; action: OpenEntitlementConsentAction }
  | { kind: "unknown" };

export function parseAction(action: OmniStructuredAction): ParsedAction {
  if ("prefill_order" in action) return { kind: "prefill_order", action: action.prefill_order };
  if ("open_chart" in action) return { kind: "open_chart", action: action.open_chart };
  if ("open_screener" in action) return { kind: "open_screener" };
  if ("open_entitlement_consent" in action) {
    return { kind: "open_entitlement_consent", action: action.open_entitlement_consent };
  }
  return { kind: "unknown" };
}
