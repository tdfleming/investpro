import { Outlet } from "react-router-dom";
import { useMarketDataUpdates, usePositionUpdates } from "../../lib/events";
import { Banners } from "./Banners";
import { SideNav } from "./SideNav";
import { StatusBar } from "./StatusBar";
import { TopBar } from "./TopBar";

export function Shell() {
  // Portfolio poller → ['balances', id] / ['positions', id] query cache.
  usePositionUpdates();
  // Quote poller → ['snapshot', instrumentId] query cache.
  useMarketDataUpdates();

  return (
    <div className="flex h-full min-h-0 flex-col bg-bg text-text">
      <TopBar />

      <div className="flex min-h-0 flex-1">
        <SideNav />

        <div className="flex min-h-0 min-w-0 flex-1 flex-col">
          {/* Global banners (UI_SPEC §6.2) */}
          <Banners />

          <main className="relative min-h-0 flex-1 overflow-auto p-6">
            <Outlet />
          </main>
        </div>
      </div>

      <StatusBar />
    </div>
  );
}
