import type { ReactNode } from "react";
import { cx } from "./cx";
import { AlertTriangleIcon } from "./icons/AlertTriangleIcon";
import { CloseIcon } from "./icons/CloseIcon";
import { InfoCircleIcon } from "./icons/InfoCircleIcon";

export type BannerTone = "loss" | "live" | "info";

export type BannerProps = {
  /** loss: 401/403 (role="alert"). live: expiry, 429, offline. info: mock build. */
  tone: BannerTone;
  /** Banner text and any inline action button (UI_SPEC §6.2). */
  children: ReactNode;
  /** When set, shows a Dismiss icon button. Omit for non-dismissible banners. */
  onDismiss?: () => void;
  className?: string;
};

const TONE: Record<BannerTone, { box: string; icon: string }> = {
  loss: { box: "border-loss-line bg-loss-soft text-loss-text", icon: "text-loss" },
  live: { box: "border-live-line bg-live-soft text-live-text", icon: "text-live" },
  info: { box: "border-line bg-accent-soft text-accent-text", icon: "text-accent-text" },
};

/** UI_SPEC §7 Banner: full-width strip at the top of the content area (§6.2). */
export function Banner({ tone, children, onDismiss, className }: BannerProps) {
  const t = TONE[tone];
  const Icon = tone === "info" ? InfoCircleIcon : AlertTriangleIcon;
  return (
    <div
      role={tone === "loss" ? "alert" : "status"}
      data-tone={tone}
      className={cx(
        "flex w-full items-center gap-3 border-b px-4 py-2 text-[13px]",
        t.box,
        className,
      )}
    >
      <Icon size={16} className={cx("shrink-0", t.icon)} />
      <div className="flex min-w-0 flex-1 flex-wrap items-center gap-x-3 gap-y-1">{children}</div>
      {onDismiss && (
        <button
          type="button"
          aria-label="Dismiss"
          title="Dismiss"
          onClick={onDismiss}
          className="inline-flex h-7 w-7 shrink-0 items-center justify-center rounded-sm transition-colors duration-150 ease-out hover:bg-s2"
        >
          <CloseIcon size={14} />
        </button>
      )}
    </div>
  );
}
