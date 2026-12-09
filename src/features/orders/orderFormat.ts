// Display helpers for the order lists (UI_SPEC §5.4). Pure functions, no floats: prices
// and quantities stay strings and go through src/lib/format.ts.
import { toScaled } from "../../lib/decimal";
import { fmtPrice, fmtQty } from "../../lib/format";
import type { Execution, Order } from "../../lib/types";

const TYPE_ABBREV: Record<Order["order_type"], string> = {
  MARKET: "MKT",
  LIMIT: "LMT",
  STOP: "STP",
  STOP_LIMIT: "STP LMT",
  TRAILING_STOP: "TRAIL",
  TRAILING_STOP_LIMIT: "TRAIL LMT",
  OTHER: "OTHER",
};

const TIF_ABBREV: Record<Order["time_in_force"], string> = {
  DAY: "DAY",
  GOOD_TILL_CANCEL: "GTC",
  IMMEDIATE_OR_CANCEL: "IOC",
  FILL_OR_KILL: "FOK",
  GOOD_TILL_DATE: "GTD",
  AT_OPEN: "AT OPEN",
  AT_CLOSE: "AT CLOSE",
  OTHER: "OTHER",
};

/** The order's symbol exactly as sent (OSI keeps its spaces), or "—". */
export function orderSymbol(o: Pick<Order, "symbol" | "instrument_id">): string {
  return o.symbol ?? o.instrument_id ?? "—";
}

function trailing(o: Order): string {
  if (!o.trailing_offset) return "";
  return o.trailing_offset_type === "BPS"
    ? `${fmtQty(o.trailing_offset)} bps`
    : fmtPrice(o.trailing_offset);
}

/** The price part of the summary for the order type ("48.00", "45.00 / 44.50", …). */
function priceText(o: Order): string {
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
      return trailing(o);
    case "TRAILING_STOP_LIMIT": {
      const off = o.limit_offset ? ` +${fmtPrice(o.limit_offset)}` : "";
      return `${trailing(o)}${off}`;
    }
    default:
      return "";
  }
}

/**
 * One-line order description in the batch-preview style (UI_SPEC §5.4):
 * `BUY 10 AAPL LMT 48.00`. Render in mono with `white-space: pre` (OSI symbols).
 */
export function orderSummary(o: Order): string {
  return [o.side, fmtQty(o.quantity), orderSymbol(o), TYPE_ABBREV[o.order_type], priceText(o)]
    .filter((p) => p !== "")
    .join(" ");
}

/** "TIF · STRATEGY" column, e.g. "DAY · SOR", "GTC · DMA XNAS". */
export function tifStrategy(o: Order): string {
  const tif = TIF_ABBREV[o.time_in_force];
  const s = o.strategy;
  if (!s) return tif;
  const strategy = s.type === "DMA" ? `DMA ${s.destination}` : s.type;
  return `${tif} · ${strategy}`;
}

/** FILLED column: `80 / 200`. */
export function filledText(o: Order): string {
  return `${fmtQty(o.filled_quantity)} / ${fmtQty(o.quantity)}`;
}

/** "PARTIALLY_FILLED" → "partially filled" (for spoken announcements only). */
export function spokenStatus(status: string): string {
  return status.toLowerCase().replace(/_/g, " ");
}

/** Sum of today's fills for `orderId` covers the order's full quantity. */
function fullyFilledByExecutions(o: Order, executions: readonly Execution[]): boolean {
  const want = toScaled(o.quantity);
  if (want === null || want <= 0n) return false;
  let got = 0n;
  for (const e of executions) {
    if (e.order_id !== o.id) continue;
    const q = toScaled(e.quantity);
    if (q !== null) got += q;
  }
  return got >= want;
}

/**
 * Sentences describing how the open orders changed between two `order-update`s, for the
 * live region. `prev` undefined (first update for the account) announces nothing.
 */
export function statusChangeMessages(
  prev: readonly Order[] | undefined,
  next: readonly Order[],
  executions: readonly Execution[],
): string[] {
  if (prev === undefined) return [];
  const before = new Map(prev.map((o) => [o.id, o]));
  const after = new Set(next.map((o) => o.id));
  const out: string[] = [];
  for (const o of next) {
    const old = before.get(o.id);
    if (!old) {
      out.push(`${orderSummary(o)}: ${spokenStatus(o.status)}.`);
    } else if (old.status !== o.status) {
      out.push(`${orderSummary(o)}: now ${spokenStatus(o.status)}.`);
    }
  }
  for (const o of prev) {
    if (after.has(o.id)) continue;
    out.push(
      fullyFilledByExecutions(o, executions)
        ? `${orderSummary(o)}: filled.`
        : `${orderSummary(o)}: no longer open.`,
    );
  }
  return out;
}

const NY_DATE = new Intl.DateTimeFormat("en-CA", {
  timeZone: "America/New_York",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
});

/** True when `iso` falls on the same New York calendar day as `now`. */
export function isNewYorkToday(iso: string, now: Date = new Date()): boolean {
  const t = new Date(iso);
  if (Number.isNaN(t.getTime())) return false;
  return NY_DATE.format(t) === NY_DATE.format(now);
}
