// Global banners at the top of the content area (UI_SPEC §6.2, task P1-05).
// The JWT never reaches the UI: key expiry comes from SessionState.keyExpiresAt only.
import { useCallback, useEffect, useState } from "react";
import { Link } from "react-router-dom";
import { useTauriEvent } from "../../lib/events";
import { daysUntil } from "../../lib/format";
import { useSessionStore } from "./sessionStore";

/** Warn when the key expires in this many days or fewer (PLAN.md §4.6). */
export const KEY_EXPIRY_WARNING_DAYS = 7;

// Focus ring comes from global.css (:focus-visible uses --focus).
const actionClass =
  "shrink-0 rounded-sm border bg-s1 px-3 py-1 text-[13px] font-medium text-text hover:bg-s2";
const dismissClass = "shrink-0 rounded-sm px-2 py-1 text-[12px] hover:bg-s2";

/** Tracks the latest `rate-limited` event; clears itself when `until` passes. */
function useRateLimitedUntil(): [string | null, () => void] {
  const [until, setUntil] = useState<string | null>(null);

  const onRateLimited = useCallback((payload: { until: string }) => {
    const next = Date.parse(payload.until);
    // Ignore malformed or already-past events.
    if (Number.isNaN(next) || next <= Date.now()) return;
    setUntil((current) =>
      current !== null && Date.parse(current) >= next ? current : payload.until,
    );
  }, []);
  useTauriEvent("rate-limited", onRateLimited);

  useEffect(() => {
    if (until === null) return;
    const remaining = Math.max(0, Date.parse(until) - Date.now());
    const timer = setTimeout(() => setUntil(null), remaining);
    return () => clearTimeout(timer);
  }, [until]);

  const clear = useCallback(() => setUntil(null), []);
  return [until, clear];
}

export function Banners() {
  const session = useSessionStore((s) => s.session);
  const buildInfo = useSessionStore((s) => s.buildInfo);
  const [dismissedExpiry, setDismissedExpiry] = useState(false);
  const [rateLimitedUntil, clearRateLimited] = useRateLimitedUntil();

  const isMock = buildInfo?.build === "mock";
  const isExpired = session?.state === "expired";
  const expiryDays =
    session?.state === "connected" && session.keyExpiresAt ? daysUntil(session.keyExpiresAt) : null;
  const showExpiry =
    !dismissedExpiry && expiryDays !== null && expiryDays <= KEY_EXPIRY_WARNING_DAYS;

  return (
    <>
      {isExpired && (
        <div
          role="alert"
          className="flex items-center justify-between gap-4 border-b border-loss-line bg-loss-soft px-4 py-2.5 text-[13px] text-loss-text"
        >
          <span>
            <strong className="font-semibold">Key expired or revoked.</strong> Live updates are
            paused. Paste a new key to reconnect.
          </span>
          <Link to="/connect" className={`${actionClass} border-loss-line`}>
            Paste new key
          </Link>
        </div>
      )}

      {showExpiry && (
        <div className="flex items-center justify-between gap-4 border-b border-live-line bg-live-soft px-4 py-2 text-[13px] text-live-text">
          <span>
            Your API key expires in {expiryDays} {expiryDays === 1 ? "day" : "days"}.
          </span>
          <div className="flex items-center gap-2">
            <Link to="/connect" className={`${actionClass} border-live-line`}>
              Replace key
            </Link>
            <button
              type="button"
              onClick={() => setDismissedExpiry(true)}
              aria-label="Dismiss key expiry warning"
              className={`${dismissClass} text-live-text`}
            >
              Dismiss
            </button>
          </div>
        </div>
      )}

      {rateLimitedUntil !== null && (
        <div
          role="status"
          className="flex items-center justify-between gap-4 border-b border-live-line bg-live-soft px-4 py-2 text-[13px] text-live-text"
        >
          <span>ClearStreet is rate limiting requests. Updates are slowed down.</span>
          <button
            type="button"
            onClick={clearRateLimited}
            aria-label="Dismiss rate limit notice"
            className={`${dismissClass} text-live-text`}
          >
            Dismiss
          </button>
        </div>
      )}

      {isMock && (
        <div className="flex items-center justify-between border-b border-line-soft bg-accent-soft px-4 py-2 text-[13px] text-accent-text">
          <span>Mock build: no real orders, sample data.</span>
        </div>
      )}
    </>
  );
}
