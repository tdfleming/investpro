import { fmtPrice } from "../lib/format";
import { cx } from "./cx";

export type PriceProps = {
  /** Decimal string from the API, e.g. "212.4800". */
  value: string;
  className?: string;
};

/** UI_SPEC §7 Price: `fmtPrice` in the mono figure font ("212.48", "0.0525"). */
export function Price({ value, className }: PriceProps) {
  return <span className={cx("font-num tabular-nums", className)}>{fmtPrice(value)}</span>;
}
