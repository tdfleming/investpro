import { cx } from "./cx";

export type SkeletonProps = {
  /** Width: number = px, string = any CSS length ("100%"). */
  w: number | string;
  /** Height: number = px, string = any CSS length. */
  h: number | string;
  className?: string;
};

function len(v: number | string): string {
  return typeof v === "number" ? `${v}px` : v;
}

/** UI_SPEC §7 Skeleton: `--s2` pulse; static under `prefers-reduced-motion`. Decorative. */
export function Skeleton({ w, h, className }: SkeletonProps) {
  return (
    <div
      aria-hidden="true"
      data-skeleton=""
      style={{ width: len(w), height: len(h) }}
      className={cx("animate-pulse rounded-sm bg-s2 motion-reduce:animate-none", className)}
    />
  );
}
