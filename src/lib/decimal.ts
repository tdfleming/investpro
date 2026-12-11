// Exact decimal helpers (CLAUDE.md rule 3: money is never a float). Shared by the dashboard
// and the option chain.
//
// API decimal strings are converted to scaled `bigint`s (exact integers, never floats), so
// comparisons, differences and ratios here are exact. The only `number`s produced in this
// file are chart pixel coordinates in `chartGeometry`, which are derived from the bigint
// math at the very end and are never shown as a value or used for money logic.

/** Fixed number of fractional digits every value is scaled to. */
const SCALE = 8;
const SCALE_FACTOR = 10n ** BigInt(SCALE);
const DECIMAL = /^([+\-−]?)(\d+)(?:\.(\d*))?$|^([+\-−]?)\.(\d+)$/;

/** "-123.45" → -12345000000n (× 10^SCALE). Extra digits beyond SCALE are truncated. */
export function toScaled(value: string): bigint | null {
  const m = DECIMAL.exec(value.trim());
  if (!m) return null;
  const sign = m[1] ?? m[4] ?? "";
  const intPart = m[2] ?? "0";
  const fracPart = (m[3] ?? m[5] ?? "").slice(0, SCALE).padEnd(SCALE, "0");
  const abs = BigInt(intPart) * SCALE_FACTOR + BigInt(fracPart);
  return sign === "-" || sign === "−" ? -abs : abs;
}

/** Inverse of `toScaled`: -12345000000n → "-123.45000000" (feed it to the formatters). */
export function fromScaled(scaled: bigint): string {
  const negative = scaled < 0n;
  const abs = negative ? -scaled : scaled;
  const intPart = abs / SCALE_FACTOR;
  const fracPart = (abs % SCALE_FACTOR).toString().padStart(SCALE, "0");
  return `${negative ? "-" : ""}${intPart.toString()}.${fracPart}`;
}

/**
 * Exact comparison of two decimal strings: -1 if a < b, 0 if equal, 1 if a > b, or null if
 * either input is not a decimal. ("250" and "250.00" are equal; "1000" > "250".) Digits past
 * the 8th decimal are ignored.
 */
export function compareDecimal(a: string, b: string): -1 | 0 | 1 | null {
  const x = toScaled(a);
  const y = toScaled(b);
  if (x === null || y === null) return null;
  return x < y ? -1 : x > y ? 1 : 0;
}

/** Exact `a + b` as a decimal string, or null if either input is not a decimal. */
export function addDecimal(a: string, b: string): string | null {
  const x = toScaled(a);
  const y = toScaled(b);
  if (x === null || y === null) return null;
  return fromScaled(x + y);
}

/** Exact `a - b` as a decimal string, or null if either input is not a decimal. */
export function subtractDecimal(a: string, b: string): string | null {
  const x = toScaled(a);
  const y = toScaled(b);
  if (x === null || y === null) return null;
  return fromScaled(x - y);
}

/**
 * `numerator / denominator × 100` as a percent decimal string with 4 decimals, rounded half
 * away from zero (e.g. ("1204.55", "146998.62") → "0.8194"). Format with `fmtPctRaw`.
 * Null when an input is invalid or the denominator is zero.
 */
export function ratioPercent(numerator: string, denominator: string): string | null {
  const n = toScaled(numerator);
  const d = toScaled(denominator);
  if (n === null || d === null || d === 0n) return null;
  const negative = n < 0n !== d < 0n;
  const absN = n < 0n ? -n : n;
  const absD = d < 0n ? -d : d;
  // percent × 10^4 = n × 100 × 10^4 / d; the common SCALE cancels out.
  const q = (2n * absN * 1_000_000n + absD) / (2n * absD);
  const intPart = q / 10_000n;
  const fracPart = (q % 10_000n).toString().padStart(4, "0");
  const isZero = q === 0n;
  return `${negative && !isZero ? "-" : ""}${intPart.toString()}.${fracPart}`;
}

export type ChartPoint = { x: number; y: number };

export type ChartGeometry = {
  points: ChartPoint[];
  /** Index of the lowest and highest value (for the accessible summary). */
  minIndex: number;
  maxIndex: number;
};

/**
 * DISPLAY-ONLY: maps decimal strings to SVG pixel coordinates for the history chart.
 *
 * CLAUDE.md rule 3 bans parseFloat/Number on prices. This function never converts a money
 * value to a float: min/max and the vertical scale are computed with exact bigints, and only
 * the resulting *pixel* offset (hundredths of a pixel, a bigint) is turned into a `number`
 * for the SVG `d` attribute. Never use these numbers for money logic, price comparisons, or
 * anything displayed as a value; displayed values come from the string formatters.
 *
 * Returns null if any value is not a decimal string or there are no values.
 */
export function chartGeometry(
  values: readonly string[],
  width: number,
  height: number,
  padding: number,
): ChartGeometry | null {
  if (values.length === 0) return null;
  const scaled: bigint[] = [];
  for (const v of values) {
    const s = toScaled(v);
    if (s === null) return null;
    scaled.push(s);
  }

  let minIndex = 0;
  let maxIndex = 0;
  scaled.forEach((s, i) => {
    if (s < scaled[minIndex]) minIndex = i;
    if (s > scaled[maxIndex]) maxIndex = i;
  });
  const min = scaled[minIndex];
  const range = scaled[maxIndex] - min;

  const plotW = width - padding * 2;
  const plotH = height - padding * 2;
  // Pixel height in hundredths of a pixel, as a bigint for the exact scale step.
  const plotHHundredths = BigInt(Math.round(plotH * 100));
  const last = scaled.length - 1;

  const points = scaled.map((s, i) => {
    const x = padding + (last === 0 ? plotW / 2 : (plotW * i) / last);
    let y: number;
    if (range === 0n) {
      y = padding + plotH / 2;
    } else {
      // Distance from the top in hundredths of a pixel: (max - s) / range × plotH.
      const fromTop = ((range - (s - min)) * plotHHundredths) / range;
      y = padding + Number(fromTop) / 100; // pixel coordinate only, not a money value
    }
    return { x, y };
  });

  return { points, minIndex, maxIndex };
}
