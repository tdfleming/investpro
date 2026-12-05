// String-only sign detection for API decimal strings (CLAUDE.md rule 3: never parse to a
// number, not even to compare).

export type DecimalSign = "positive" | "negative" | "zero" | "invalid";

const DECIMAL = /^[+\-−]?(?:\d+(?:\.\d*)?|\.\d+)$/;

/** Sign of a decimal string such as "-3564.8", "0.000", "+12". */
export function decimalSign(value: string): DecimalSign {
  const s = value.trim();
  if (!DECIMAL.test(s)) return "invalid";
  if (!/[1-9]/.test(s)) return "zero";
  return s.startsWith("-") || s.startsWith("−") ? "negative" : "positive";
}
