import type { HTMLAttributes, ReactNode } from "react";
import { cx } from "./cx";
import { AlertTriangleIcon } from "./icons/AlertTriangleIcon";
import { InfoCircleIcon } from "./icons/InfoCircleIcon";

export type CalloutTone = "live" | "loss" | "info";

export type CalloutProps = Omit<HTMLAttributes<HTMLDivElement>, "title"> & {
  tone: CalloutTone;
  /** Bold first line, e.g. "This opens a short of 40 shares." */
  title?: ReactNode;
};

const TONE: Record<CalloutTone, { box: string; icon: string; title: string }> = {
  live: {
    box: "border-live-line bg-live-soft text-live-text",
    icon: "text-live",
    title: "text-live",
  },
  loss: {
    box: "border-loss-line bg-loss-soft text-loss-text",
    icon: "text-loss",
    title: "text-loss-text",
  },
  info: {
    box: "border-line bg-accent-soft text-text-2",
    icon: "text-accent-text",
    title: "text-text",
  },
};

/** UI_SPEC §7 Callout: inline notice. live/loss show a triangle icon, info a circle. */
export function Callout({ tone, title, children, className, ...rest }: CalloutProps) {
  const t = TONE[tone];
  const Icon = tone === "info" ? InfoCircleIcon : AlertTriangleIcon;
  return (
    <div
      data-tone={tone}
      className={cx("flex gap-2.5 rounded-md border p-3 text-[13px] leading-5", t.box, className)}
      {...rest}
    >
      <Icon size={16} className={cx("mt-0.5 shrink-0", t.icon)} />
      <div className="flex min-w-0 flex-col gap-1">
        {title && <div className={cx("font-semibold", t.title)}>{title}</div>}
        {children}
      </div>
    </div>
  );
}
