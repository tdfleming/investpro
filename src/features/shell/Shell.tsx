import { useState } from "react";
import { Link, Outlet } from "react-router-dom";
import { usePositionUpdates } from "../../lib/events";
import { daysUntil } from "../../lib/format";
import { useSessionStore } from "./sessionStore";
import { SideNav } from "./SideNav";
import { StatusBar } from "./StatusBar";
import { TopBar } from "./TopBar";

export function Shell() {
  const session = useSessionStore((s) => s.session);
  const buildInfo = useSessionStore((s) => s.buildInfo);
  const [dismissedExpiry, setDismissedExpiry] = useState(false);
  // Portfolio poller → ['balances', id] / ['positions', id] query cache.
  usePositionUpdates();

  const isMock = buildInfo?.build === "mock";
  const isExpired = session?.state === "expired";
  const expiryDays =
    session?.state === "connected" && session.keyExpiresAt ? daysUntil(session.keyExpiresAt) : null;
  const showExpiryBanner = !dismissedExpiry && expiryDays !== null && expiryDays <= 7;

  return (
    <div className="flex h-full min-h-0 flex-col bg-bg text-text">
      <TopBar />

      <div className="flex min-h-0 flex-1">
        <SideNav />

        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          {/* Global banners (UI_SPEC §6.2) */}
          {isMock && (
            <div className="flex items-center justify-between border-b border-line-soft bg-accent-soft px-4 py-2 text-[13px] text-accent-text">
              <span>Mock build: no real orders, sample data.</span>
            </div>
          )}

          {isExpired && (
            <div
              role="alert"
              className="flex items-center justify-between gap-4 border-b border-loss-line bg-loss-soft px-4 py-2.5 text-[13px] text-loss-text"
            >
              <span>
                <strong className="font-semibold">Key expired or revoked.</strong> Live updates are
                paused. Paste a new key to reconnect.
              </span>
              <Link
                to="/connect"
                className="shrink-0 rounded-sm border border-loss-line bg-s1 px-3 py-1 text-[13px] font-medium text-text hover:bg-s2"
              >
                Paste new key
              </Link>
            </div>
          )}

          {showExpiryBanner && (
            <div className="flex items-center justify-between gap-4 border-b border-live-line bg-live-soft px-4 py-2 text-[13px] text-live-text">
              <span>
                Your API key expires in {expiryDays} {expiryDays === 1 ? "day" : "days"}.
              </span>
              <div className="flex items-center gap-2">
                <Link
                  to="/connect"
                  className="rounded-sm border border-live-line bg-s1 px-3 py-1 text-[13px] font-medium text-text hover:bg-s2"
                >
                  Replace key
                </Link>
                <button
                  type="button"
                  onClick={() => setDismissedExpiry(true)}
                  aria-label="Dismiss key expiry warning"
                  className="rounded-sm px-2 py-1 text-[12px] text-live-text hover:bg-s2"
                >
                  Dismiss
                </button>
              </div>
            </div>
          )}

          <main className="min-h-0 flex-1 overflow-auto p-6">
            <Outlet />
          </main>
        </div>
      </div>

      <StatusBar />
    </div>
  );
}
