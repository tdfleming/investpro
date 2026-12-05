import type { ComponentPropsWithRef } from "react";
import { cx } from "./cx";

export type ButtonVariant = "primary" | "secondary" | "ghost" | "danger";
export type ButtonSize = "sm" | "md" | "lg";

export type ButtonProps = ComponentPropsWithRef<"button"> & {
  /** Default `secondary`. `primary`: one per view. `danger`: the Cancel all button ONLY. */
  variant?: ButtonVariant;
  /** sm 32 px (top bar, in-table), md 40 px (forms, default), lg 44 px (panel/dialog primary). */
  size?: ButtonSize;
};

const VARIANT: Record<ButtonVariant, string> = {
  primary: "bg-accent text-white hover:brightness-110",
  secondary: "border border-line bg-s2 text-text hover:bg-s3",
  ghost: "bg-transparent text-text-2 hover:bg-s2 hover:text-text",
  danger: "bg-danger text-white hover:brightness-110",
};

const SIZE: Record<ButtonSize, string> = {
  sm: "h-8 px-3 text-[13px]",
  md: "h-10 px-4 text-[14px]",
  lg: "h-11 px-5 text-[14px]",
};

/** UI_SPEC §7 Button. Defaults to `type="button"` so it never submits a form by accident. */
export function Button({
  variant = "secondary",
  size = "md",
  type = "button",
  className,
  ...rest
}: ButtonProps) {
  return (
    <button
      type={type}
      data-variant={variant}
      data-size={size}
      className={cx(
        "inline-flex shrink-0 items-center justify-center gap-1.5 rounded-sm font-medium whitespace-nowrap",
        "transition-[background-color,filter,color] duration-150 ease-out",
        "disabled:cursor-not-allowed disabled:opacity-40 disabled:hover:brightness-100",
        VARIANT[variant],
        SIZE[size],
        className,
      )}
      {...rest}
    />
  );
}
