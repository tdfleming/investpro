// Exact parsing and comparison of decimal strings typed into the order ticket.
//
// CLAUDE.md rule 3: prices and quantities are never converted to floats, not even to
// compare. Values become `{ negative, digits: bigint, scale }` (value = ±digits / 10^scale),
// so every comparison here is exact at any number of decimals. (`src/lib/decimal.ts`
// truncates past 8 decimals, which is fine for display but not for validation.)
//
// The grammar mirrors `split_decimal` in `src-tauri/src/orders/draft.rs` exactly:
// optional surrounding whitespace, optional "+"/"-", then "12", "12.", "12.5" or ".5".
// No exponents, no thousands separators, at most 28 digits (leading zeros of the integer
// part don't count).

export type ExactDecimal = {
  negative: boolean;
  /** All digits as one integer: "12.50" → 1250n. */
  digits: bigint;
  /** Number of fraction digits as typed: "12.50" → 2. */
  scale: number;
};

const MAX_DIGITS = 28;
const GRAMMAR = /^([+-]?)(\d*)(?:\.(\d*))?$/;

type Split = { negative: boolean; intPart: string; fracPart: string };

function splitDecimal(input: string): Split | null {
  const m = GRAMMAR.exec(input.trim());
  if (!m) return null;
  const intRaw = m[2] ?? "";
  const fracPart = m[3] ?? "";
  if (intRaw === "" && fracPart === "") return null;
  const intPart = intRaw.replace(/^0+/, "");
  if (intPart.length + fracPart.length > MAX_DIGITS) return null;
  return { negative: m[1] === "-", intPart, fracPart };
}

/** Parses user input exactly, or null if it isn't a plain decimal. */
export function parseDecimalInput(input: string): ExactDecimal | null {
  const s = splitDecimal(input);
  if (!s) return null;
  const digits = BigInt(`${s.intPart}${s.fracPart}` || "0");
  return { negative: s.negative, digits, scale: s.fracPart.length };
}

/** Decimal places that matter: "1.50" → 1, "2" → 0, "0.0001" → 4; null if not a decimal. */
export function significantDecimals(input: string): number | null {
  const s = splitDecimal(input);
  return s ? s.fracPart.replace(/0+$/, "").length : null;
}

/** Signed integer of `d` scaled to `scale` fraction digits (scale >= d.scale). */
function scaledTo(d: ExactDecimal, scale: number): bigint {
  const v = d.digits * 10n ** BigInt(scale - d.scale);
  return d.negative ? -v : v;
}

/** -1, 0 or 1. "-0" equals "0". */
export function decimalSign(d: ExactDecimal): -1 | 0 | 1 {
  if (d.digits === 0n) return 0;
  return d.negative ? -1 : 1;
}

/** Exact comparison: -1 if a < b, 0 if equal ("250" vs "250.00"), 1 if a > b. */
export function compareExact(a: ExactDecimal, b: ExactDecimal): -1 | 0 | 1 {
  const scale = Math.max(a.scale, b.scale);
  const x = scaledTo(a, scale);
  const y = scaledTo(b, scale);
  return x < y ? -1 : x > y ? 1 : 0;
}

/**
 * Exact comparison of two decimal strings: -1, 0, 1, or null if either isn't a decimal.
 * Unlike `compareDecimal` in src/lib/decimal.ts, digits past the 8th decimal count.
 */
export function compareDecimalStrings(a: string, b: string): -1 | 0 | 1 | null {
  const x = parseDecimalInput(a);
  const y = parseDecimalInput(b);
  return x && y ? compareExact(x, y) : null;
}

/** True when `d` has no fractional part ("2.000" is whole). */
export function isWholeDecimal(d: ExactDecimal): boolean {
  return d.digits % 10n ** BigInt(d.scale) === 0n;
}

/** True when `d` is a whole multiple of `step` (step must be > 0, else false). */
export function isMultipleOf(d: ExactDecimal, step: ExactDecimal): boolean {
  if (decimalSign(step) <= 0) return false;
  const scale = Math.max(d.scale, step.scale);
  return scaledTo(d, scale) % scaledTo(step, scale) === 0n;
}
