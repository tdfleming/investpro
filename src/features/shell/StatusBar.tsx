import { daysUntil } from "../../lib/format";
import { useSessionStore } from "./sessionStore";

export function StatusBar() {
  const session = useSessionStore((s) => s.session);
  const buildInfo = useSessionStore((s) => s.buildInfo);

  const isConnected = session?.state === "connected";
  const isExpired = session?.state === "expired";
  const host = isConnected ? session.host : (buildInfo?.host ?? "—");

  const expiryDays = isConnected && session.keyExpiresAt ? daysUntil(session.keyExpiresAt) : null;
  const expirySoon = expiryDays !== null && expiryDays <= 7;

  const dotClass = isConnected ? "bg-gain" : isExpired ? "bg-loss" : "bg-muted";
  const statusLabel = isConnected ? "Connected" : isExpired ? "Session expired" : "Disconnected";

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

        <span aria-hidden="true" className="text-line">
          |
        </span>
        <span className="font-num tabular-nums">Quotes —</span>
        <span aria-hidden="true" className="text-line">
          |
        </span>
        <span className="font-num tabular-nums">Portfolio —</span>
        <span aria-hidden="true" className="text-line">
          |
        </span>
        <span className="font-num tabular-nums">Orders —</span>
      </div>

      <div className="flex shrink-0 items-center gap-3">
        {expiryDays !== null && (
          <span className={expirySoon ? "font-medium text-live" : "text-muted"}>
            Key expires in {expiryDays} {expiryDays === 1 ? "day" : "days"}
          </span>
        )}
      </div>
    </footer>
  );
}
