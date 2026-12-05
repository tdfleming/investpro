import type { ReactNode } from "react";
import { cx } from "./cx";

export type TileTone = "neutral" | "gain" | "loss" | "live";

export type TileProps = {
  /** Caps label, e.g. "NET LIQUIDATION". */
  label: ReactNode;
  /** Formatted value (string or e.g. `<Change />`). Figure L: mono 24 / 600. */
  value: ReactNode;
  /** Sub-line, e.g. "+0.82% today" or "Reg T · 2× margin". */
  sub?: ReactNode;
  /** Value colour. Callers must still show a sign/arrow for gain/loss (UI_SPEC §1). */
  tone?: TileTone;
  className?: string;
};

const TONE: Record<TileTone, string> = {
  neutral: "text-text",
  gain: "text-gain",
  loss: "text-loss",
  live: "text-live",
};

/** UI_SPEC §7 Tile: dashboard figure tile. */
export function Tile({ label, value, sub, tone = "neutral", className }: TileProps) {
  return (
    <div
      data-tone={tone}
      className={cx(
        "flex min-w-[200px] flex-col gap-2 rounded-md border border-line bg-s1 p-4",
        className,
      )}
    >
      <div className="text-[11px] font-semibold tracking-[0.06em] text-muted uppercase">
        {label}
      </div>
      <div className={cx("font-num text-[24px] leading-7 font-semibold tabular-nums", TONE[tone])}>
        {value}
      </div>
      {sub !== undefined && <div className="text-[12px] text-muted">{sub}</div>}
    </div>
  );
}
