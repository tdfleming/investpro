import { lazy, Suspense } from "react";
import { Navigate, Route, Routes } from "react-router-dom";
import { AlertsPage } from "./features/alerts/AlertsPage";
import { ConnectPage, PassphrasePage } from "./features/connect/ConnectPage";
import { UnlockPage } from "./features/connect/UnlockPage";
import { PortfolioPage } from "./features/dashboard/PortfolioPage";
import { InstrumentPage } from "./features/market/InstrumentPage";
import { MarketsPage } from "./features/markets/MarketsPage";
import { Shell } from "./features/shell/Shell";
import { ChainPage } from "./features/options/ChainPage";
import { OptionsPage } from "./features/options/OptionsPage";
import { OrdersPage } from "./features/orders/OrdersPage";
import { ResearchPage } from "./features/research/ResearchPage";
import { ScreenerPage } from "./features/screener/ScreenerPage";
import { SettingsPage } from "./features/settings/SettingsPage";
import { WatchlistsPage } from "./features/watchlists/WatchlistsPage";

// Dev-only component gallery (task P2-00). `import.meta.env.DEV` is replaced with `false` in
// production builds, so this lazy import (and the gallery code) is dropped from the bundle.
const ComponentGallery = import.meta.env.DEV
  ? lazy(() => import("./features/dev/ComponentGallery"))
  : null;

function PlaceholderPage({ title }: { title: string }) {
  return (
    <section className="flex flex-col gap-2">
      <h1 className="text-[22px] font-bold text-text">{title}</h1>
      <p className="text-[14px] text-muted">Coming in a later phase.</p>
    </section>
  );
}

export function AppRoutes() {
  return (
    <Routes>
      <Route path="/connect" element={<ConnectPage />} />
      <Route path="/connect/passphrase" element={<PassphrasePage />} />
      <Route path="/unlock" element={<UnlockPage />} />
      {ComponentGallery && (
        <Route
          path="/dev/components"
          element={
            <Suspense fallback={null}>
              <ComponentGallery />
            </Suspense>
          }
        />
      )}

      <Route element={<Shell />}>
        <Route path="/" element={<Navigate to="/portfolio" replace />} />
        <Route path="/portfolio" element={<PortfolioPage />} />
        <Route path="/orders" element={<OrdersPage />} />
        <Route path="/markets" element={<MarketsPage />} />
        <Route path="/instrument/:id" element={<InstrumentPage />} />
        <Route path="/watchlists" element={<WatchlistsPage />} />
        <Route path="/watchlists/:id" element={<WatchlistsPage />} />
        <Route path="/screeners" element={<ScreenerPage />} />
        <Route path="/screeners/:id" element={<ScreenerPage />} />
        <Route path="/options" element={<OptionsPage />} />
        <Route path="/options/:underlyingId" element={<ChainPage />} />
        <Route path="/research" element={<ResearchPage />} />
        <Route path="/research/:id" element={<ResearchPage />} />
        <Route path="/alerts" element={<AlertsPage />} />
        <Route path="/settings" element={<SettingsPage />} />
      </Route>

      <Route path="*" element={<Navigate to="/portfolio" replace />} />
    </Routes>
  );
}
