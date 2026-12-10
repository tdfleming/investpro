import type { HTMLAttributes } from "react";
import { cx } from "./cx";

export const PRACTICE_BADGE_TEXT = "PRACTICE";
export const PRACTICE_BADGE_LABEL = "Practice money: nothing is sent to ClearStreet";

export type PracticeBadgeProps = Omit<HTMLAttributes<HTMLSpanElement>, "children">;

/**
 * UI_SPEC §10.1 PRACTICE badge: violet pill shown wherever money is practice. Violet means
 * practice money only. `role="img"` so screen readers hear the full label, not "PRACTICE".
 */
export function PracticeBadge({ className, ...rest }: PracticeBadgeProps) {
  return (
    <span
      role="img"
      aria-label={PRACTICE_BADGE_LABEL}
      className={cx(
        "inline-flex h-6 shrink-0 items-center rounded-pill border border-practice-line bg-practice-soft px-2.5 text-[11px] leading-none font-bold tracking-[0.06em] whitespace-nowrap text-practice uppercase",
        className,
      )}
      {...rest}
    >
      {PRACTICE_BADGE_TEXT}
    </span>
  );
}
