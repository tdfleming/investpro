import { useId, type ComponentPropsWithRef, type ReactNode } from "react";
import { cx } from "./cx";

export type CheckboxProps = Omit<ComponentPropsWithRef<"input">, "type"> & {
  /** Visible label, clickable. */
  label: ReactNode;
};

/** UI_SPEC §7 Checkbox: native checkbox with its own `<label>`. */
export function Checkbox({ label, id, className, disabled, title, ...rest }: CheckboxProps) {
  const autoId = useId();
  const inputId = id ?? autoId;
  return (
    <div
      className={cx("inline-flex items-center gap-2", disabled && "opacity-50", className)}
      title={title}
    >
      <input
        id={inputId}
        type="checkbox"
        disabled={disabled}
        className="h-4 w-4 shrink-0 accent-accent disabled:cursor-not-allowed"
        {...rest}
      />
      <label
        htmlFor={inputId}
        className={cx("text-[14px] text-text select-none", disabled && "cursor-not-allowed")}
      >
        {label}
      </label>
    </div>
  );
}
