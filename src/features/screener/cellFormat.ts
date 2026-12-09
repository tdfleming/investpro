// Formatting for screener result cells (UI_SPEC §2 number formatting). Values are strings
// from Rust; nothing here converts them to numbers (CLAUDE.md rule 3).

import {
  fmtCompact,
  fmtCompactMoney,
  fmtMoney,
  fmtPctRaw,
  fmtPrice,
  fmtQty,
} from "../../lib/format";
import type { ScreenerColumn } from "../../lib/types";
import { ratingLabel } from "./model";

const PLAIN = /^([-−+])?(\d+)(?:\.(\d+))?$/;

/** Compact form from a million ("3.56T"); `null` below. Shared with research (lib/format). */
export const compact = fmtCompact;
const compactMoney = fmtCompactMoney;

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
