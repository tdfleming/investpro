// Display helpers for Omni structured actions (UI_SPEC §5.8). Pure, no floats: prices and
// quantities stay strings and go through src/lib/format.ts.
import { fmtPrice, fmtQty } from "../../lib/format";
import type {
  OpenChartAction,
  OpenEntitlementConsentAction,
  PrefillModifyOrder,
  PrefillNewOrder,
  PrefillOrderAction,
  ReplaceChanges,
  StructuredActionPart,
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

/** Omni's MODIFY fields as `preview_replace` changes (omitted = unchanged). Only string
 * values are used: parseAction already refused an action with a number for money. */
export function modifyChanges(o: PrefillModifyOrder): ReplaceChanges {
  const c: ReplaceChanges = {};
  const str = (v: unknown): v is string => typeof v === "string" && v !== "";
  if (str(o.quantity)) c.quantity = o.quantity;
  if (str(o.limit_price)) c.limitPrice = o.limit_price;
  if (str(o.stop_price)) c.stopPrice = o.stop_price;
  if (str(o.trailing_offset)) c.trailingOffset = o.trailing_offset;
  if (o.trailing_offset_type === "PRICE" || o.trailing_offset_type === "BPS") {
    c.trailingOffsetType = o.trailing_offset_type;
  }
  if (str(o.limit_offset)) c.limitOffset = o.limit_offset;
  return c;
}

/** "Limit 178.00 · Qty 5" — the suggested changes, for the SUGGESTED CHANGE card. */
export function modifyChangeText(o: PrefillModifyOrder): string {
  const parts: string[] = [];
  const c = modifyChanges(o);
  if (c.quantity) parts.push(`Qty ${fmtQty(c.quantity)}`);
  if (c.limitPrice) parts.push(`Limit ${fmtPrice(c.limitPrice)}`);
  if (c.stopPrice) parts.push(`Stop ${fmtPrice(c.stopPrice)}`);
  if (c.trailingOffset) {
    parts.push(`Trail ${trailingText(c.trailingOffset, o.trailing_offset_type)}`);
  }
  if (c.limitOffset) parts.push(`Limit offset ${fmtPrice(c.limitOffset)}`);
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

/** A structured action, narrowed by its key. `unsupported`: an action this app doesn't
 * know, or one whose shape doesn't match the spec (never rendered as an order card). */
export type ParsedAction =
  | { kind: "prefill_order"; action: PrefillOrderAction }
  | { kind: "open_chart"; action: OpenChartAction }
  | { kind: "open_screener"; action: Record<string, unknown> }
  | { kind: "open_entitlement_consent"; action: OpenEntitlementConsentAction }
  | { kind: "unsupported" };

// ---- Runtime guards ------------------------------------------------------------------------
// Parts come from the API through Rust unchanged; their TypeScript types are a promise the
// server may break. Everything read from a part is checked here first. Money and
// quantities must be strings (never numbers: CLAUDE.md rule 3).

type Obj = Record<string, unknown>;

export function isObj(v: unknown): v is Obj {
  return typeof v === "object" && v !== null && !Array.isArray(v);
}
const isStr = (v: unknown): v is string => typeof v === "string";
/** Absent, null, or a string. */
const optStr = (v: unknown) => v === undefined || v === null || isStr(v);
const optNum = (v: unknown) => v === undefined || v === null || typeof v === "number";

const MONEY_FIELDS = [
  "quantity",
  "limit_price",
  "stop_price",
  "trailing_offset",
  "limit_offset",
] as const;

function newOrderOk(o: unknown): boolean {
  return (
    isObj(o) &&
    isStr(o.side) &&
    isStr(o.order_type) &&
    isStr(o.time_in_force) &&
    isStr(o.quantity) &&
    optStr(o.symbol) &&
    optStr(o.instrument_id) &&
    optStr(o.trailing_offset_type) &&
    MONEY_FIELDS.every((f) => optStr(o[f]))
  );
}

function modifyOrderOk(o: unknown): boolean {
  return (
    isObj(o) &&
    isStr(o.order_id) &&
    optNum(o.account_id) &&
    optStr(o.trailing_offset_type) &&
    MONEY_FIELDS.every((f) => optStr(o[f]))
  );
}

function cancelOrderOk(o: unknown): boolean {
  return isObj(o) && isStr(o.order_id) && typeof o.account_id === "number";
}

function prefillOk(p: unknown): p is PrefillOrderAction {
  if (!isObj(p) || !Array.isArray(p.orders)) return false;
  const orders: unknown[] = p.orders;
  switch (p.action_type) {
    case "NEW":
      return orders.every(newOrderOk);
    case "MODIFY":
      return orders.every(modifyOrderOk);
    case "CANCEL":
      return orders.every(cancelOrderOk);
    default:
      return false;
  }
}

export function parseAction(action: unknown): ParsedAction {
  if (!isObj(action)) return { kind: "unsupported" };
  if ("prefill_order" in action) {
    const p = action.prefill_order;
    return prefillOk(p) ? { kind: "prefill_order", action: p } : { kind: "unsupported" };
  }
  if ("open_chart" in action) {
    const c = action.open_chart;
    return isObj(c) && isStr(c.symbol) && optStr(c.timeframe)
      ? { kind: "open_chart", action: c as OpenChartAction }
      : { kind: "unsupported" };
  }
  if ("open_screener" in action) {
    // Spec `OpenScreenerAction` requires `filters`; the screener page maps the rest
    // defensively against the catalog (unknown parts are listed as ignored).
    const s = action.open_screener;
    return isObj(s) && Array.isArray(s.filters)
      ? { kind: "open_screener", action: s }
      : { kind: "unsupported" };
  }
  if ("open_entitlement_consent" in action) {
    const c = action.open_entitlement_consent;
    return isObj(c) && isStr(c.reason)
      ? { kind: "open_entitlement_consent", action: c as OpenEntitlementConsentAction }
      : { kind: "unsupported" };
  }
  return { kind: "unsupported" };
}

/** A content part, checked. Anything malformed or unknown is `null` (not rendered). */
export type SafePart =
  | { type: "text"; text: string }
  | { type: "thinking"; thoughts: string[] }
  | { type: "structured_action"; part: StructuredActionPart };

export function safePart(p: unknown): SafePart | null {
  if (!isObj(p)) return null;
  switch (p.type) {
    case "text":
      return isStr(p.text) ? { type: "text", text: p.text } : null;
    case "thinking":
      return Array.isArray(p.thoughts)
        ? { type: "thinking", thoughts: p.thoughts.filter(isStr) }
        : null;
    case "structured_action":
      return isStr(p.action_id) && p.action_id !== "" && isObj(p.action)
        ? { type: "structured_action", part: p as unknown as StructuredActionPart }
        : null;
    default:
      return null;
  }
}

/** The parts of a response or message, checked (a non-array is no parts). */
export function safeParts(parts: unknown): SafePart[] {
  if (!Array.isArray(parts)) return [];
  return parts.map(safePart).filter((p): p is SafePart => p !== null);
}
