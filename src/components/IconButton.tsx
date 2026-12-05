import type { ComponentPropsWithRef, ReactNode } from "react";
import { cx } from "./cx";

export type IconButtonProps = Omit<ComponentPropsWithRef<"button">, "children" | "aria-label"> & {
  /** Accessible name, rendered as `aria-label` (and as the tooltip unless `title` is set). */
  label: string;
  /** Decorative icon element, e.g. `<CloseIcon />` (icons are `aria-hidden` by default). */
  icon: ReactNode;
};

/** UI_SPEC §7 IconButton: 32 px square, icon only, always has an accessible name. */
export function IconButton({
  label,
  icon,
  type = "button",
  title,
  className,
  ...rest
}: IconButtonProps) {
  return (
    <button
      type={type}
      aria-label={label}
      title={title ?? label}
      className={cx(
        "inline-flex h-8 w-8 shrink-0 items-center justify-center rounded-sm border border-line bg-s2 text-text-2",
        "transition-colors duration-150 ease-out hover:bg-s3 hover:text-text",
        "disabled:cursor-not-allowed disabled:opacity-40",
        className,
      )}
      {...rest}
    >
      {icon}
    </button>
  );
}
