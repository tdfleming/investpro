import { fmtMoney } from "../lib/format";
import { cx } from "./cx";

export type MoneyProps = {
  /** Decimal string from the API, e.g. "148203.17". */
  value: string;
  className?: string;
};

/** UI_SPEC §7 Money: `fmtMoney` in the mono figure font ("$148,203.17", "−$3,564.80"). */
export function Money({ value, className }: MoneyProps) {
  return <span className={cx("font-num tabular-nums", className)}>{fmtMoney(value)}</span>;
}
