import type { ReactNode } from "react";
import { cx } from "./cx";

export type SegmentedOption<T extends string> = {
  value: T;
  label: ReactNode;
  disabled?: boolean;
  /** Tooltip, e.g. why the option is disabled. */
  title?: string;
  /** Selected colour. Default neutral (`--s3`). Buy uses `gain`, Sell uses `loss`. */
  tone?: "neutral" | "gain" | "loss";
};

export type SegmentedProps<T extends string> = {
  options: readonly SegmentedOption<T>[];
  value: T;
  onChange: (value: T) => void;
  ariaLabel: string;
  /** sm 28 px (page headers), md 40 px (forms). Default sm. */
  size?: "sm" | "md";
  className?: string;
};

const SELECTED: Record<NonNullable<SegmentedOption<string>["tone"]>, string> = {
  neutral: "bg-s3 text-text font-semibold",
  gain: "bg-gain-soft text-gain font-semibold",
  loss: "bg-loss-soft text-loss-text font-semibold",
};

/** UI_SPEC §7 Segmented: `role="group"` of toggle buttons with `aria-pressed`. */
export function Segmented<T extends string>({
  options,
  value,
  onChange,
  ariaLabel,
  size = "sm",
  className,
}: SegmentedProps<T>) {
  return (
    <div
      role="group"
      aria-label={ariaLabel}
      className={cx("inline-flex gap-0.5 rounded-sm border border-line bg-s1 p-0.5", className)}
    >
      {options.map((o) => {
        const selected = o.value === value;
        return (
          <button
            key={o.value}
            type="button"
            aria-pressed={selected}
            disabled={o.disabled}
            title={o.title}
            onClick={() => {
              if (!selected) onChange(o.value);
            }}
            className={cx(
              "rounded-[4px] px-3 transition-colors duration-150 ease-out",
              size === "sm" ? "h-6 text-[12px]" : "h-9 text-[14px]",
              selected ? SELECTED[o.tone ?? "neutral"] : "text-text-2 hover:bg-s2 hover:text-text",
              "disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:bg-transparent",
            )}
          >
            {o.label}
          </button>
        );
      })}
    </div>
  );
}
