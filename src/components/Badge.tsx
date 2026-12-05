import type { HTMLAttributes } from "react";
import { cx } from "./cx";

export type BadgeTone = "info" | "gain" | "loss" | "live" | "neutral" | "outline";

export type BadgeProps = HTMLAttributes<HTMLSpanElement> & {
  tone: BadgeTone;
};

export const BADGE_TONE: Record<BadgeTone, string> = {
  info: "bg-accent-soft text-accent-text",
  gain: "bg-gain-soft text-gain",
  loss: "bg-loss-soft text-loss-text",
  live: "bg-live-soft text-live",
  neutral: "bg-s3 text-text-2",
  outline: "border border-line text-text-2",
};

/** UI_SPEC §7 Badge: pill, 11 px / 600. Text is shown as given (callers pass caps). */
export function Badge({ tone, className, ...rest }: BadgeProps) {
  return (
    <span
      data-tone={tone}
      className={cx(
        "inline-flex h-5 shrink-0 items-center rounded-pill px-2 text-[11px] leading-none font-semibold tracking-[0.04em] whitespace-nowrap",
        BADGE_TONE[tone],
        className,
      )}
      {...rest}
    />
  );
}
