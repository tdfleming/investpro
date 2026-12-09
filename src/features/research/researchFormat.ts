// Display helpers for research values. Inputs are decimal strings (or null = no data);
// nothing is converted to a number (CLAUDE.md rule 3).
import {
  fmtCompact,
  fmtCompactMoney,
  fmtFixed,
  fmtMoney,
  fmtPct,
  fmtPctRaw,
  fmtPrice,
  fmtQty,
} from "../../lib/format";

const DASH = "—";

const isUsd = (currency: string | null | undefined) => !currency || currency === "USD";

/** A price-like amount: "$230.00", or "230.00 EUR" for other currencies. */
export function money(value: string | null | undefined, currency?: string | null): string {
  if (value === null || value === undefined) return DASH;
  return isUsd(currency) ? fmtMoney(value) : `${fmtPrice(value)} ${currency}`;
}

/** A large amount, compact from a million: "$2.80T", or "2.80T EUR". */
export function bigMoney(value: string | null | undefined, currency?: string | null): string {
  if (value === null || value === undefined) return DASH;
  if (isUsd(currency)) return fmtCompactMoney(value) ?? fmtMoney(value);
  return `${fmtCompact(value) ?? fmtQty(value)} ${currency}`;
}

/** A count (shares, volume), compact from a million: "76.00M", "4,321". */
export function count(value: string | null | undefined): string {
  if (value === null || value === undefined) return DASH;
  return fmtCompact(value) ?? fmtQty(value);
}

/** A ratio as an unsigned percent: "0.005" → "0.50%". */
export function ratioPct(value: string | null | undefined): string {
  if (value === null || value === undefined) return DASH;
  return fmtPct(value).replace(/^\+/, "");
}

/** A value that is already a percent, signed: "2.5" → "+2.50%". */
export function signedPct(value: string | null | undefined): string {
  if (value === null || value === undefined) return DASH;
  return fmtPctRaw(value);
}

/** A value that is already a percent, unsigned: "0.44" → "0.44%". */
export function plainPct(value: string | null | undefined): string {
  if (value === null || value === undefined) return DASH;
  return fmtPctRaw(value).replace(/^\+/, "");
}

/** A plain figure to two decimals (beta, P/E): "1.20". */
export function fixed2(value: string | null | undefined): string {
  if (value === null || value === undefined) return DASH;
  return fmtFixed(value, 2);
}

/** An ISO timestamp in local time: "2025-10-31 14:30". */
export function fmtDateTime(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return DASH;
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`;
}

/** `null` → "—"; otherwise the text unchanged. */
export function text(value: string | null | undefined): string {
  return value === null || value === undefined || value === "" ? DASH : value;
}
