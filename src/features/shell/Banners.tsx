// Global banners at the top of the content area (UI_SPEC §6.2, task P1-05).
// The JWT never reaches the UI: key expiry comes from SessionState.keyExpiresAt only.
import { useCallback, useEffect, useReducer, useState } from "react";
import { Link } from "react-router-dom";
import { useTauriEvent, type PollerHealthEvent } from "../../lib/events";
import { daysUntil } from "../../lib/format";
import { connectionProblems, mergeHealth, type PollerHealthMap } from "./pollerStatus";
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

export const OFFLINE_TEXT = "Can't reach ClearStreet. Retrying…";

/**
 * 403 / offline state from `poller-health` (P8-07, UI_SPEC §6.2). A dismissed banner stays
 * hidden only until its condition clears, so the next outage shows it again.
 */
function usePollerProblems(): {
  offline: boolean;
  forbidden: string | null;
  dismissOffline: () => void;
  dismissForbidden: () => void;
} {
  const [state, dispatch] = useReducer(problemsReducer, INITIAL_PROBLEMS);
  const onHealth = useCallback(
    (event: PollerHealthEvent) => dispatch({ type: "health", event }),
    [],
  );
  useTauriEvent("poller-health", onHealth);
  const { offline, forbidden } = connectionProblems(state.health);

  return {
    offline: offline && !state.offlineDismissed,
    forbidden: forbidden !== null && forbidden !== state.forbiddenDismissed ? forbidden : null,
    dismissOffline: useCallback(() => dispatch({ type: "dismissOffline" }), []),
    dismissForbidden: useCallback(() => dispatch({ type: "dismissForbidden" }), []),
  };
}

type ProblemsState = {
  health: PollerHealthMap;
  offlineDismissed: boolean;
  /** The 403 message the user dismissed (a different one shows again). */
  forbiddenDismissed: string | null;
};

const INITIAL_PROBLEMS: ProblemsState = {
  health: {},
  offlineDismissed: false,
  forbiddenDismissed: null,
};

type ProblemsAction =
  | { type: "health"; event: PollerHealthEvent }
  | { type: "dismissOffline" }
  | { type: "dismissForbidden" };

function problemsReducer(state: ProblemsState, action: ProblemsAction): ProblemsState {
  switch (action.type) {
    case "health": {
      const health = mergeHealth(state.health, action.event);
      const { offline, forbidden } = connectionProblems(health);
      return {
        health,
        // Recovery forgets a dismissal.
        offlineDismissed: offline && state.offlineDismissed,
        forbiddenDismissed: forbidden === null ? null : state.forbiddenDismissed,
      };
    }
    case "dismissOffline":
      return { ...state, offlineDismissed: true };
    case "dismissForbidden":
      return { ...state, forbiddenDismissed: connectionProblems(state.health).forbidden };
  }
}

export function Banners() {
  const session = useSessionStore((s) => s.session);
  const buildInfo = useSessionStore((s) => s.buildInfo);
  const [dismissedExpiry, setDismissedExpiry] = useState(false);
  const [rateLimitedUntil, clearRateLimited] = useRateLimitedUntil();
  const problems = usePollerProblems();
  // Pollers only run while connected; a 401 has its own banner.
  const isConnected = session?.state === "connected";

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

      {isConnected && problems.forbidden !== null && (
        <div
          role="alert"
          className="flex items-center justify-between gap-4 border-b border-loss-line bg-loss-soft px-4 py-2 text-[13px] text-loss-text"
        >
          <span>{problems.forbidden}</span>
          <button
            type="button"
            onClick={problems.dismissForbidden}
            aria-label="Dismiss permission notice"
            className={`${dismissClass} text-loss-text`}
          >
            Dismiss
          </button>
        </div>
      )}

      {isConnected && problems.offline && (
        <div
          role="status"
          className="flex items-center justify-between gap-4 border-b border-live-line bg-live-soft px-4 py-2 text-[13px] text-live-text"
        >
          <span>{OFFLINE_TEXT}</span>
          <button
            type="button"
            onClick={problems.dismissOffline}
            aria-label="Dismiss connection notice"
            className={`${dismissClass} text-live-text`}
          >
            Dismiss
          </button>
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
