import { lazy, Suspense } from "react";
import { Navigate, Route, Routes } from "react-router-dom";
import { AlertsPage } from "./features/alerts/AlertsPage";
import { ConsentPage } from "./features/coach/ConsentPage";
import { ConnectPage, PassphrasePage } from "./features/connect/ConnectPage";
import { UnlockPage } from "./features/connect/UnlockPage";
import { PortfolioPage } from "./features/dashboard/PortfolioPage";
import { DiscoverPage } from "./features/discover/DiscoverPage";
import { HoldingsPage } from "./features/holdings/HoldingsPage";
import { JournalPage } from "./features/journal/JournalPage";
import { InstrumentPage } from "./features/market/InstrumentPage";
import { MarketsPage } from "./features/markets/MarketsPage";
import { GuidedPlaceholder } from "./features/shell/GuidedPlaceholder";
import { useGuidedPractice, useMode } from "./features/shell/modeStore";
import { Shell } from "./features/shell/Shell";
import { ChainPage } from "./features/options/ChainPage";
import { OptionsPage } from "./features/options/OptionsPage";
import { OrdersPage } from "./features/orders/OrdersPage";
import { PlanPage } from "./features/plan/PlanPage";
import { PracticePage } from "./features/practice/PracticePage";
import { ResearchPage } from "./features/research/ResearchPage";
import { ScreenerPage } from "./features/screener/ScreenerPage";
import { ProCheck } from "./features/settings/ProCheck";
import { SettingsPage } from "./features/settings/SettingsPage";
import { TodayPage } from "./features/today/TodayPage";
import { TradePage } from "./features/trade/TradePage";
import { WatchlistsPage } from "./features/watchlists/WatchlistsPage";
import { WelcomePage } from "./features/welcome/WelcomePage";

// Dev-only component gallery (task P2-00). `import.meta.env.DEV` is replaced with `false` in
// production builds, so this lazy import (and the gallery code) is dropped from the bundle.
const ComponentGallery = import.meta.env.DEV
  ? lazy(() => import("./features/dev/ComponentGallery"))
  : null;

/**
 * Guided routes (UI_SPEC §10.3). Pro-only paths are not declared, so they fall through to
 * `/today`. Placeholders stand in for the screens later N-tasks build.
 */
function guidedShellRoutes(practice: boolean) {
  return (
    <>
      <Route path="/" element={<Navigate to="/today" replace />} />
      <Route path="/today" element={<TodayPage />} />
      <Route path="/discover" element={<DiscoverPage />} />
      <Route path="/holdings" element={<HoldingsPage />} />
      <Route path="/trade" element={<TradePage />} />
      <Route path="/trade/:instrumentId" element={<TradePage />} />
      <Route path="/journal" element={<JournalPage />} />
      <Route path="/learn" element={<GuidedPlaceholder title="Learn" />} />
      <Route path="/learn/:lessonId" element={<GuidedPlaceholder title="Learn" />} />
      <Route
        path="/practice"
        element={practice ? <PracticePage /> : <Navigate to="/today" replace />}
      />
      <Route path="/plan" element={<PlanPage />} />
      <Route path="/welcome" element={<WelcomePage />} />
      <Route path="/coach/consent" element={<ConsentPage />} />
      <Route path="/settings/pro-check" element={<ProCheck />} />
      <Route path="/instrument/:id" element={<InstrumentPage />} />
      <Route path="/settings" element={<SettingsPage />} />
    </>
  );
}

/** Pro routes (UI_SPEC §4): the 0.1.2 app. Guided-only paths fall through to `/portfolio`. */
function proShellRoutes() {
  return (
    <>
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
    </>
  );
}

export function AppRoutes() {
  const guided = useMode() === "guided";
  const practice = useGuidedPractice();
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

      <Route element={<Shell />}>{guided ? guidedShellRoutes(practice) : proShellRoutes()}</Route>

      <Route path="*" element={<Navigate to={guided ? "/today" : "/portfolio"} replace />} />
    </Routes>
  );
}
