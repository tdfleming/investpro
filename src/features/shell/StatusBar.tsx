import { Fragment, useState, type ReactNode } from "react";
import { LastUpdated } from "../../components";
import { useTauriEvent } from "../../lib/events";
import { daysUntil } from "../../lib/format";
import {
  STATUS_BAR_POLLERS,
  intervalFor,
  isDegraded,
  mergeHealth,
  type PollerHealthMap,
} from "./pollerStatus";
import { useSessionStore } from "./sessionStore";

/** `notice`: optional right-side notice, e.g. "Update available" (P8-04, from the shell). */
export function StatusBar({ notice }: { notice?: ReactNode } = {}) {
  const session = useSessionStore((s) => s.session);
  const buildInfo = useSessionStore((s) => s.buildInfo);

  const [health, setHealth] = useState<PollerHealthMap>({});
  const [marketOpen, setMarketOpen] = useState<boolean | null>(null);
  useTauriEvent("poller-health", (event) => setHealth((prev) => mergeHealth(prev, event)));
  useTauriEvent("market-status", (event) => setMarketOpen(event.isOpen));

  const isConnected = session?.state === "connected";
  const isExpired = session?.state === "expired";
  const host = isConnected ? session.host : (buildInfo?.host ?? "—");

  const expiryDays = isConnected && session.keyExpiresAt ? daysUntil(session.keyExpiresAt) : null;
  const expirySoon = expiryDays !== null && expiryDays <= 7;

  const degraded = isConnected && isDegraded(health);
  const dotClass = degraded
    ? "bg-live"
    : isConnected
      ? "bg-gain"
      : isExpired
        ? "bg-loss"
        : "bg-muted";
  const statusLabel = degraded
    ? "Connection degraded"
    : isConnected
      ? "Connected"
      : isExpired
        ? "Session expired"
        : "Disconnected";

  return (
    <footer className="flex h-7 shrink-0 items-center justify-between gap-4 border-t border-line bg-s1 px-3 text-[12px] text-muted">
      <div className="flex min-w-0 items-center gap-3">
        <span className="flex items-center gap-1.5 text-text-2">
          <span aria-hidden="true" className={`inline-block h-2 w-2 rounded-pill ${dotClass}`} />
          <span>{statusLabel}</span>
          <span aria-hidden="true" className="text-muted">
            ·
          </span>
          <span className="font-num tabular-nums text-muted">{host}</span>
        </span>

        {STATUS_BAR_POLLERS.map(({ kind, label }) => {
          const h = health[kind];
          return (
            <Fragment key={kind}>
              <span aria-hidden="true" className="text-line">
                |
              </span>
              {h?.state === "paused" ? (
                <span className="font-num tabular-nums">{label} paused</span>
              ) : h?.lastOkAt ? (
                <LastUpdated
                  at={h.lastOkAt}
                  intervalMs={intervalFor(kind, marketOpen)}
                  label={label}
                />
              ) : (
                <span className="font-num tabular-nums">{label} —</span>
              )}
            </Fragment>
          );
        })}
      </div>

      <div className="flex shrink-0 items-center gap-3">
        {notice}
        {expiryDays !== null && (
          <span className={expirySoon ? "font-medium text-live" : "text-muted"}>
            Key expires in {expiryDays} {expiryDays === 1 ? "day" : "days"}
          </span>
        )}
      </div>
    </footer>
  );
}
