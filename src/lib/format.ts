// Pure string-based number & display formatters (docs/UI_SPEC.md §2).
// Hard rule (CLAUDE.md #3): never call parseFloat() or Number() on prices, quantities,
// or money values. All decimal arithmetic and rounding here operates directly on digit strings.

const MINUS = "\u2212"; // U+2212 minus sign (UI_SPEC §1 Colour rules)

type ParsedDecimal = {
  negative: boolean;
  intDigits: string; // non-empty, no leading zeros unless "0"
  fracDigits: string; // may be empty
};

function parseDecimal(raw: string): ParsedDecimal | null {
  const s = raw.trim();
  if (!s) return null;

  let i = 0;
  let negative = false;
  if (s[i] === "-" || s[i] === MINUS) {
    negative = true;
    i += 1;
  } else if (s[i] === "+") {
    i += 1;
  }

  const body = s.slice(i);
  if (!/^(?:\d+(?:\.\d*)?|\.\d+)$/.test(body)) return null;

  const dot = body.indexOf(".");
  const rawInt = dot === -1 ? body : body.slice(0, dot);
  const rawFrac = dot === -1 ? "" : body.slice(dot + 1);

  const intDigits = rawInt.replace(/^0+(?=\d)/, "") || "0";
  return { negative, intDigits, fracDigits: rawFrac };
}

function isAllZeros(digits: string): boolean {
  for (let i = 0; i < digits.length; i += 1) {
    if (digits[i] !== "0") return false;
  }
  return true;
}

function addOne(digits: string): string {
  const arr = digits.split("");
  for (let i = arr.length - 1; i >= 0; i -= 1) {
    const code = arr[i].charCodeAt(0);
    if (code < 57) {
      arr[i] = String.fromCharCode(code + 1);
      return arr.join("");
    }
    arr[i] = "0";
  }
  return `1${arr.join("")}`;
}

/** Rounds half-up to exactly `decimals` fractional digits using string digits only. */
function roundHalfUp(
  parsed: ParsedDecimal,
  decimals: number,
): { negative: boolean; intDigits: string; fracDigits: string; isZero: boolean } {
  const { intDigits, fracDigits } = parsed;
  let outInt = intDigits;
  let outFrac: string;

  if (fracDigits.length <= decimals) {
    outFrac = fracDigits.padEnd(decimals, "0");
  } else {
    const kept = fracDigits.slice(0, decimals);
    const nextDigit = fracDigits.charCodeAt(decimals) - 48;
    if (nextDigit >= 5) {
      if (decimals === 0) {
        outInt = addOne(intDigits);
        outFrac = "";
      } else {
        const combined = addOne(`${intDigits}${kept}`);
        outInt = combined.slice(0, combined.length - decimals) || "0";
        outFrac = combined.slice(combined.length - decimals);
      }
    } else {
      outFrac = kept;
    }
  }

  const isZero = outInt === "0" && isAllZeros(outFrac);
  return {
    negative: isZero ? false : parsed.negative,
    intDigits: outInt,
    fracDigits: outFrac,
    isZero,
  };
}

/** Shifts decimal point right by `places` digits (e.g. ratio × 100 for places = 2). */
function shiftRight(parsed: ParsedDecimal, places: number): ParsedDecimal {
  const padded = parsed.fracDigits.padEnd(places, "0");
  const moved = padded.slice(0, places);
  const rest = padded.slice(places);
  const intDigits = `${parsed.intDigits}${moved}`.replace(/^0+(?=\d)/, "") || "0";
  return { negative: parsed.negative, intDigits, fracDigits: rest };
}

function addCommas(intDigits: string): string {
  return intDigits.replace(/\B(?=(\d{3})+(?!\d))/g, ",");
}

/** Formats USD money, e.g. "148203.17" -> "$148,203.17", "-3564.8" -> "−$3,564.80". */
export function fmtMoney(value: string): string {
  const parsed = parseDecimal(value);
  if (!parsed) return "—";
  const r = roundHalfUp(parsed, 2);
  const sign = r.negative ? MINUS : "";
  return `${sign}$${addCommas(r.intDigits)}.${r.fracDigits}`;
}

/** Formats signed USD money: "+" for positive, "−" for negative, unsigned for zero. */
export function fmtSignedMoney(value: string): string {
  const parsed = parseDecimal(value);
  if (!parsed) return "—";
  const r = roundHalfUp(parsed, 2);
  const sign = r.isZero ? "" : r.negative ? MINUS : "+";
  return `${sign}$${addCommas(r.intDigits)}.${r.fracDigits}`;
}

/**
 * Formats a price: min 2 decimals, keeping up to 4 if non-zero (e.g. "212.4800" -> "212.48",
 * "0.0525" -> "0.0525").
 */
export function fmtPrice(value: string): string {
  const parsed = parseDecimal(value);
  if (!parsed) return "—";
  const r = roundHalfUp(parsed, 4);
  let frac = r.fracDigits;
  while (frac.length > 2 && frac.endsWith("0")) {
    frac = frac.slice(0, -1);
  }
  const sign = r.negative ? MINUS : "";
  return `${sign}${addCommas(r.intDigits)}.${frac}`;
}

/** Formats a share/contract quantity: thousands commas, no trailing fractional zeros. */
export function fmtQty(value: string): string {
  const parsed = parseDecimal(value);
  if (!parsed) return "—";
  const trimmedFrac = parsed.fracDigits.replace(/0+$/, "");
  const isZero = parsed.intDigits === "0" && trimmedFrac.length === 0;
  const sign = !isZero && parsed.negative ? MINUS : "";
  const intPart = addCommas(parsed.intDigits);
  return trimmedFrac ? `${sign}${intPart}.${trimmedFrac}` : `${sign}${intPart}`;
}

function formatPercentFromParsed(parsed: ParsedDecimal): string {
  const r = roundHalfUp(parsed, 2);
  const sign = r.isZero ? "" : r.negative ? MINUS : "+";
  return `${sign}${addCommas(r.intDigits)}.${r.fracDigits}%`;
}

/** Formats a decimal ratio as a signed percentage (×100): "0.0065" -> "+0.65%". */
export function fmtPct(value: string): string {
  const parsed = parseDecimal(value);
  if (!parsed) return "—";
  return formatPercentFromParsed(shiftRight(parsed, 2));
}

/** Formats a value that is already a percentage: "2.2780" -> "+2.28%". */
export function fmtPctRaw(value: string): string {
  const parsed = parseDecimal(value);
  if (!parsed) return "—";
  return formatPercentFromParsed(parsed);
}

/** Formats an ISO timestamp as local 24-hour HH:MM:SS (e.g. "10:42:17"). */
export function fmtTime(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "—";
  const hh = String(d.getHours()).padStart(2, "0");
  const mm = String(d.getMinutes()).padStart(2, "0");
  const ss = String(d.getSeconds()).padStart(2, "0");
  return `${hh}:${mm}:${ss}`;
}

/**
 * Formats elapsed time between `iso` and `now` (default current time):
 * "2s ago", "41s ago", "3m ago", "1h ago" (or compact "41s", "3m", "1h" when suffix=false).
 */
export function fmtAgo(iso: string, now: Date | number = Date.now(), suffix = true): string {
  const thenMs = new Date(iso).getTime();
  const nowMs = typeof now === "number" ? now : now.getTime();
  if (Number.isNaN(thenMs) || Number.isNaN(nowMs)) return "—";

  const secs = Math.max(0, Math.floor((nowMs - thenMs) / 1000));
  let unit: string;
  if (secs < 60) {
    unit = `${secs}s`;
  } else if (secs < 3600) {
    unit = `${Math.floor(secs / 60)}m`;
  } else if (secs < 86400) {
    unit = `${Math.floor(secs / 3600)}h`;
  } else {
    unit = `${Math.floor(secs / 86400)}d`;
  }
  return suffix ? `${unit} ago` : unit;
}

/** Masks an account ID to its last 4 digits: 19816 -> "••••9816". */
export function fmtAccount(id: number | string): string {
  const s = String(id);
  const tail = s.length > 4 ? s.slice(-4) : s;
  return `\u2022\u2022\u2022\u2022${tail}`;
}

/** Shortens a client ID to first 7 + "…" + last 4: "ip-0193…a7f2". */
export function fmtClientId(id: string): string {
  if (id.length <= 12) return id;
  return `${id.slice(0, 7)}\u2026${id.slice(-4)}`;
}

/**
 * Reads an unverified `exp` claim from a pasted JWT (YYYY-MM-DD UTC) for Connect screen
 * feedback before submission (UI_SPEC §5.1). Returns null for non-JWTs or missing `exp`.
 */
export function parseJwtExpiryDate(raw: string): string | null {
  const trimmed = raw.trim();
  const parts = trimmed.split(".");
  if (parts.length !== 3 || !parts[1]) return null;
  try {
    const b64 = parts[1].replace(/-/g, "+").replace(/_/g, "/");
    const padded = b64.padEnd(Math.ceil(b64.length / 4) * 4, "=");
    const json = JSON.parse(atob(padded)) as { exp?: unknown };
    if (typeof json.exp !== "number" || !Number.isFinite(json.exp)) return null;
    const d = new Date(json.exp * 1000);
    if (Number.isNaN(d.getTime())) return null;
    return d.toISOString().slice(0, 10);
  } catch {
    return null;
  }
}

/** Days remaining until an ISO timestamp (rounded up; null if invalid). */
export function daysUntil(iso: string, now: number = Date.now()): number | null {
  const target = new Date(iso).getTime();
  if (Number.isNaN(target)) return null;
  return Math.max(0, Math.ceil((target - now) / 86_400_000));
}

/**
 * Formats a plain decimal (e.g. an option delta) to exactly `decimals` places, half-up, with
 * `−` for negatives and no sign for positives: ("-0.4812", 2) → "−0.48".
 */
export function fmtFixed(value: string, decimals: number): string {
  const parsed = parseDecimal(value);
  if (!parsed) return "—";
  const r = roundHalfUp(parsed, decimals);
  const sign = r.negative ? MINUS : "";
  return r.fracDigits ? `${sign}${r.intDigits}.${r.fracDigits}` : `${sign}${r.intDigits}`;
}

const COMPACT_PLAIN = /^([-−+])?(\d+)(?:\.(\d+))?$/;
const COMPACT_UNITS: ReadonlyArray<[number, string]> = [
  [12, "T"],
  [9, "B"],
  [6, "M"],
];

/**
 * Compact form for values of a million or more: "3561234567890" → "3.56T", "-12500000" →
 * "−12.50M" (half-up, two decimals, string digits only). `null` below a million or for
 * anything that isn't a plain decimal.
 */
export function fmtCompact(value: string): string | null {
  const m = COMPACT_PLAIN.exec(value.trim());
  if (!m) return null;
  const int = m[2].replace(/^0+(?=\d)/, "");
  const frac = m[3] ?? "";
  for (const [zeros, unit] of COMPACT_UNITS) {
    if (int.length > zeros) {
      const shifted = `${int.slice(0, int.length - zeros)}.${int.slice(int.length - zeros)}${frac}`;
      const sign = m[1] === "-" || m[1] === MINUS ? "-" : "";
      return `${fmtFixed(`${sign}${shifted}`, 2)}${unit}`;
    }
  }
  return null;
}

/** USD money, compact from a million: "29943000000" → "$29.94B", "-2600000000" → "−$2.60B". */
export function fmtCompactMoney(value: string): string | null {
  const c = fmtCompact(value);
  if (c === null) return null;
  return c.startsWith(MINUS) ? `${MINUS}$${c.slice(1)}` : `$${c}`;
}
