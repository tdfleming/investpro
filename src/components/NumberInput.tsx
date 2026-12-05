import type { ChangeEvent, ComponentPropsWithRef } from "react";
import { cx } from "./cx";
import { INPUT_BASE } from "./inputStyles";

export type NumberInputProps = Omit<
  ComponentPropsWithRef<"input">,
  "type" | "value" | "defaultValue" | "onChange" | "inputMode"
> & {
  /** Decimal string; never a JS number (CLAUDE.md rule 3). */
  value: string;
  onChange: (value: string) => void;
  /** Max fractional digits accepted while typing. Omit for no limit; 0 = integers only. */
  maxDecimals?: number;
  /** Allow a leading "-". Default false. */
  allowNegative?: boolean;
};

function pattern(maxDecimals: number | undefined, allowNegative: boolean): RegExp {
  const sign = allowNegative ? "-?" : "";
  if (maxDecimals === 0) return new RegExp(`^${sign}\\d*$`);
  const frac = maxDecimals === undefined ? "\\d*" : `\\d{0,${maxDecimals}}`;
  return new RegExp(`^${sign}\\d*(?:\\.${frac})?$`);
}

/**
 * UI_SPEC §7 NumberInput: keeps a string value, mono font. Keystrokes that would not leave
 * a valid partial decimal (digits, optional ".", optional "-") are ignored. The value is
 * never parsed to a number here; validation of ranges is the form's (and Rust's) job.
 */
export function NumberInput({
  value,
  onChange,
  maxDecimals,
  allowNegative = false,
  className,
  ...rest
}: NumberInputProps) {
  const re = pattern(maxDecimals, allowNegative);

  function handleChange(e: ChangeEvent<HTMLInputElement>) {
    const next = e.target.value.trim();
    if (re.test(next)) onChange(next);
  }

  return (
    <input
      type="text"
      inputMode={maxDecimals === 0 ? "numeric" : "decimal"}
      autoComplete="off"
      spellCheck={false}
      value={value}
      onChange={handleChange}
      className={cx(INPUT_BASE, "font-num tabular-nums", className)}
      {...rest}
    />
  );
}
