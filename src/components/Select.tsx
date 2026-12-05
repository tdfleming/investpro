import type { ComponentPropsWithRef } from "react";
import { cx } from "./cx";
import { INPUT_BASE } from "./inputStyles";

export type SelectOption = {
  value: string;
  label: string;
  /** Disabled options stay visible (UI_SPEC §5.4: disabled with a tooltip, not hidden). */
  disabled?: boolean;
  /** Tooltip explaining why the option is disabled. */
  title?: string;
};

export type SelectProps = Omit<ComponentPropsWithRef<"select">, "children"> & {
  options: readonly SelectOption[];
};

/** UI_SPEC §7 Select: a styled native `<select>`. Wrap it in `Field` for a label. */
export function Select({ options, className, ...rest }: SelectProps) {
  return (
    <select className={cx(INPUT_BASE, "pr-8", className)} {...rest}>
      {options.map((o) => (
        <option
          key={o.value}
          value={o.value}
          disabled={o.disabled}
          title={o.title}
          className="bg-s1 text-text"
        >
          {o.label}
        </option>
      ))}
    </select>
  );
}
