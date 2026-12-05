import type { ReactNode, SVGProps } from "react";

export type IconProps = Omit<SVGProps<SVGSVGElement>, "children"> & {
  /** Pixel size (width and height). Default 16. */
  size?: number;
  /**
   * Accessible name. When omitted the icon is decorative and hidden from assistive tech
   * (UI_SPEC §7: `aria-hidden` when decorative).
   */
  title?: string;
};

/** Shared wrapper: 24-unit viewBox, 1.7 px stroke, `currentColor`. */
export function SvgIcon({
  size = 16,
  title,
  children,
  ...rest
}: IconProps & { children: ReactNode }) {
  const a11y = title ? { role: "img", "aria-label": title } : { "aria-hidden": true as const };
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 24 24"
      fill="none"
      stroke="currentColor"
      strokeWidth={1.7}
      strokeLinecap="round"
      strokeLinejoin="round"
      focusable="false"
      {...a11y}
      {...rest}
    >
      {title ? <title>{title}</title> : null}
      {children}
    </svg>
  );
}
