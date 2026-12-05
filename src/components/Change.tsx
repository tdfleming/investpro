import { fmtPct, fmtPctRaw, fmtPrice, fmtSignedMoney } from "../lib/format";
import { cx } from "./cx";
import { decimalSign } from "./decimalSign";
import { TriangleDownIcon } from "./icons/TriangleDownIcon";
import { TriangleUpIcon } from "./icons/TriangleUpIcon";

export type ChangeProps = {
  /** Signed decimal string, e.g. "1204.55" or "-3.1". */
  value: string;
  /** Optional percentage shown after the value in parentheses. */
  pct?: string;
  /** Show ▲/▼. Default true (tables and tiles must show an arrow, UI_SPEC §1). */
  arrow?: boolean;
  /** `money` (default): "+$1,204.55". `price`: "+1.23" (price change, no $). */
  format?: "money" | "price";
  /** `ratio` (default): "0.0065" → "+0.65%". `percent`: API already gives a percent. */
  pctFormat?: "ratio" | "percent";
  className?: string;
};

function signedPrice(value: string, sign: ReturnType<typeof decimalSign>): string {
  const body = fmtPrice(value);
  return sign === "positive" ? `+${body}` : body;
}

/**
 * UI_SPEC §7 Change: gain/loss is never colour alone. Always a sign (+ / U+2212) plus an
 * optional arrow, coloured `--gain` / `--loss`. Zero is neutral (`--text-2`, no arrow).
 */
export function Change({
  value,
  pct,
  arrow = true,
  format = "money",
  pctFormat = "ratio",
  className,
}: ChangeProps) {
  const sign = decimalSign(value);
  const main = format === "money" ? fmtSignedMoney(value) : signedPrice(value, sign);
  const pctText = pct === undefined ? null : pctFormat === "ratio" ? fmtPct(pct) : fmtPctRaw(pct);

  const tone =
    sign === "positive" ? "text-gain" : sign === "negative" ? "text-loss" : "text-text-2";

  return (
    <span
      data-sign={sign}
      className={cx("inline-flex items-center gap-1 font-num tabular-nums", tone, className)}
    >
      {arrow && sign === "positive" && <TriangleUpIcon size={10} />}
      {arrow && sign === "negative" && <TriangleDownIcon size={10} />}
      <span>{main}</span>
      {pctText !== null && <span>({pctText})</span>}
    </span>
  );
}
