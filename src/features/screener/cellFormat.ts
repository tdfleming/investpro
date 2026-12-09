// Formatting for screener result cells (UI_SPEC §2 number formatting). Values are strings
// from Rust; nothing here converts them to numbers (CLAUDE.md rule 3).

import { fmtFixed, fmtMoney, fmtPctRaw, fmtPrice, fmtQty } from "../../lib/format";
import type { ScreenerColumn } from "../../lib/types";
import { ratingLabel } from "./model";

const MINUS = "−";
const PLAIN = /^([-−+])?(\d+)(?:\.(\d+))?$/;

const UNITS: ReadonlyArray<[number, string]> = [
  [12, "T"],
  [9, "B"],
  [6, "M"],
];

/**
 * Compact form for values of a million or more: "3561234567890" → "3.56T" (half-up, two
 * decimals, string digits only). `null` below a million or for non-decimals.
 */
export function compact(value: string): string | null {
  const m = PLAIN.exec(value.trim());
  if (!m) return null;
  const int = m[2].replace(/^0+(?=\d)/, "");
  const frac = m[3] ?? "";
  for (const [zeros, unit] of UNITS) {
    if (int.length > zeros) {
      const shifted = `${int.slice(0, int.length - zeros)}.${int.slice(int.length - zeros)}${frac}`;
      const sign = m[1] === "-" || m[1] === MINUS ? "-" : "";
      return `${fmtFixed(`${sign}${shifted}`, 2)}${unit}`;
    }
  }
  return null;
}

function compactMoney(value: string): string | null {
  const c = compact(value);
  if (c === null) return null;
  return c.startsWith(MINUS) ? `${MINUS}$${c.slice(1)}` : `$${c}`;
}

/** True when the column holds numbers (right-aligned, mono). */
export function isNumericColumn(col: ScreenerColumn): boolean {
  const vt = col.field.value_type;
  return col.type === "CURR_USD" || col.type === "PERCENT" || vt === "DECIMAL" || vt === "INTEGER";
}

/** Display text for one cell. Unknown shapes fall back to the raw text. */
export function formatCell(col: ScreenerColumn): string {
  const v = col.value;
  if (v === undefined || v === null || v === "") return "—";
  const decimal = PLAIN.test(v.trim());
  if (col.type === "CURR_USD" && decimal) return compactMoney(v) ?? fmtMoney(v);
  if (col.type === "PERCENT" && decimal) return fmtPctRaw(v);
  switch (col.field.value_type) {
    case "INTEGER":
      return decimal ? (compact(v) ?? fmtQty(v)) : v;
    case "DECIMAL":
      return decimal ? (compact(v) ?? fmtPrice(v)) : v;
    case "ANALYST_RATING":
      return ratingLabel(v);
    default:
      return v;
  }
}

/** Key identifying a column across rows: base name + period/lookback. */
export function columnKey(col: { field: ScreenerColumn["field"] }): string {
  const f = col.field;
  return `${f.name}|${f.period ?? ""}|${f.lookback ?? ""}`;
}
