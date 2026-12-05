import { cloneElement, isValidElement, type ReactElement, type ReactNode } from "react";
import { cx } from "./cx";

/** Props Field injects into its single input child. */
type FieldChildProps = {
  id?: string;
  "aria-describedby"?: string;
  "aria-invalid"?: boolean | "true" | "false";
};

export type FieldProps = {
  label: ReactNode;
  /** The input's id; Field sets it on the child and points the `<label>` at it. */
  id: string;
  error?: string;
  hint?: ReactNode;
  className?: string;
  /** One input element: TextInput, NumberInput, Select, … */
  children: ReactElement<FieldChildProps>;
};

/**
 * UI_SPEC §7 Field: label above, hint and error below (error in `--loss-text`). Wires the
 * child's `id`, `aria-describedby` and `aria-invalid` so screen readers read hint + error.
 */
export function Field({ label, id, error, hint, className, children }: FieldProps) {
  const hintId = hint ? `${id}-hint` : undefined;
  const errorId = error ? `${id}-error` : undefined;
  const describedBy =
    [children.props["aria-describedby"], hintId, errorId].filter(Boolean).join(" ") || undefined;

  const child = isValidElement(children)
    ? cloneElement(children, {
        id,
        "aria-describedby": describedBy,
        "aria-invalid": error ? true : children.props["aria-invalid"],
      })
    : children;

  return (
    <div className={cx("flex flex-col gap-1.5", className)}>
      <label htmlFor={id} className="text-[12px] font-semibold text-muted">
        {label}
      </label>
      {child}
      {hint && (
        <p id={hintId} className="text-[12px] text-muted">
          {hint}
        </p>
      )}
      {error && (
        <p id={errorId} className="text-[12px] font-medium text-loss-text">
          {error}
        </p>
      )}
    </div>
  );
}
