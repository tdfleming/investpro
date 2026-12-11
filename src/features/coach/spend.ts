// The spend meter and the monthly limit. Amounts stay decimal strings (CLAUDE.md rule 3).
import { compareDecimal, ratioPercent, toScaled } from "../../lib/decimal";
import { fmtFixed } from "../../lib/format";

/** At 80 % of the limit or more the meter turns amber (UI_SPEC §10.9). */
export function nearLimit(spent: string, cap: string): boolean {
  const pct = ratioPercent(spent, cap);
  return pct !== null && compareDecimal(pct, "80") !== -1;
}

/** CSS width of the spend bar, computed by the browser from the strings as they are. */
export function spendWidth(spent: string, cap: string): string {
  if (toScaled(spent) === null || compareDecimal(cap, "0") !== 1) return "0%";
  return `clamp(0%, calc(${spent} / ${cap} * 100%), 100%)`;
}

/** The limit as Rust takes it ("5" → "5.00"), or null outside $1 to $100 (OQ-3). */
export function parseLimit(value: string): string | null {
  const low = compareDecimal(value, "1");
  const high = compareDecimal(value, "100");
  if (low === null || low === -1 || high === null || high === 1) return null;
  return fmtFixed(value, 2);
}
