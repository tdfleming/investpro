import { fmtQty } from "../lib/format";
import { cx } from "./cx";

export type QtyProps = {
  /** Decimal string from the API, e.g. "120" or "-40" (short). */
  value: string;
  className?: string;
};

/** UI_SPEC §7 Qty: `fmtQty` in the mono figure font ("1,200", "0.5", "−40"). */
export function Qty({ value, className }: QtyProps) {
  return <span className={cx("font-num tabular-nums", className)}>{fmtQty(value)}</span>;
}
