import { useEffect, useState } from "react";
import { fmtAgo } from "../lib/format";
import { cx } from "./cx";

export type LastUpdatedProps = {
  /** ISO timestamp of the last successful update. */
  at: string;
  /** The poller's interval. Stale when older than 3× this (UI_SPEC §4 status bar). */
  intervalMs: number;
  /** Prefix, e.g. "Quotes". Default "Updated". */
  label?: string;
  className?: string;
};

/** Re-render once per second so the age stays current. */
function useNow(tickMs = 1000): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    const t = setInterval(() => setNow(Date.now()), tickMs);
    return () => clearInterval(t);
  }, [tickMs]);
  return now;
}

/** True when `at` is older than 3× `intervalMs` (or unparseable). */
export function isStale(at: string, intervalMs: number, now: number): boolean {
  const t = new Date(at).getTime();
  if (Number.isNaN(t)) return true;
  return now - t > intervalMs * 3;
}

/**
 * UI_SPEC §7 LastUpdated: "Quotes · 2s ago"; when stale turns `--live` (amber) and reads
 * "Quotes stale · 41s" (§4). Data stays visible; this only flags its age.
 */
export function LastUpdated({ at, intervalMs, label = "Updated", className }: LastUpdatedProps) {
  const now = useNow();
  const stale = isStale(at, intervalMs, now);
  const valid = !Number.isNaN(new Date(at).getTime());
  const age = valid ? fmtAgo(at, now, !stale) : "—";

  return (
    <span
      data-stale={stale ? "true" : "false"}
      title={valid ? `Last updated ${new Date(at).toLocaleTimeString()}` : undefined}
      className={cx(
        "font-num text-[12px] tabular-nums",
        stale ? "font-medium text-live" : "text-muted",
        className,
      )}
    >
      {stale ? `${label} stale · ${age}` : `${label} · ${age}`}
    </span>
  );
}
