import { useEffect, useMemo } from "react";
import { Outlet, useNavigate } from "react-router-dom";
import {
  DensityContext,
  LiveRegion,
  TermCoachContext,
  TermLessonContext,
} from "../../components";
import {
  useMarketDataUpdates,
  usePaperUpdates,
  usePlanHealthUpdates,
  usePositionUpdates,
} from "../../lib/events";
import { modalOpen } from "../../lib/keyboard";
import { useSettings } from "../../lib/settings";
import { useAlertFired } from "../alerts/queries";
import { CoachDock } from "../coach/CoachDock";
import { useAskCoachAboutTerm, useCoachResponses } from "../coach/queries";
import { lessonPath } from "../learn/queries";
import { OmniDock } from "../omni/OmniDock";
import { useOmniStore } from "../omni/omniStore";
import { useOmniResponses } from "../omni/queries";
import { SafetyTourHost } from "../onboarding/SafetyTour";
import { UpdateNotice } from "../settings/UpdateNotice";
import { useOrderUpdates } from "../orders/useOrderData";
import { useFirstRunRedirect } from "../welcome/firstRun";
import { Banners } from "./Banners";
import { ContentFrame } from "./ModeChips";
import { useMode, useModeStore } from "./modeStore";
import { SideNav } from "./SideNav";
import { StatusBar } from "./StatusBar";
import { TopBar } from "./TopBar";

/** ⌘J / Ctrl+J toggles the dock: Omni in Pro (UI_SPEC §8), the coach in Guided (§10.9). */
function useOmniShortcut(): void {
  const toggle = useOmniStore((s) => s.toggle);
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if ((e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey && e.key.toLowerCase() === "j") {
        if (modalOpen()) return; // P7-05: the open dialog keeps focus
        e.preventDefault();
        toggle();
      }
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [toggle]);
}

/** The money the mode store shows (plan-health payloads for another money are dropped). */
const currentMoney = () => useModeStore.getState().state?.money;

export function Shell() {
  // Portfolio poller → ['balances', id] / ['positions', id] query cache.
  usePositionUpdates();
  // Quote poller → ['snapshot', instrumentId] query cache.
  useMarketDataUpdates();
  // `plan-health` → ['plan', 'health'] query cache (Guided Today, N1-09).
  usePlanHealthUpdates(currentMoney);
  // Paper engine → ['paper', …] caches, plan health refresh, fill announcements (N2-03).
  usePaperUpdates(currentMoney);
  // Orders poller → ['orders','open',id] / ['executions','today',id] + live region.
  useOrderUpdates();
  // Omni poller → ['omni','turns'] query cache.
  useOmniResponses();
  // Coach answers → the coach dock's conversation (Guided, §10.9).
  useCoachResponses();
  const guided = useMode() === "guided";
  const askCoachAboutTerm = useAskCoachAboutTerm();
  const navigate = useNavigate();
  // Glossary "Read more" → the linked lesson (Guided only: Pro has no `/learn`).
  const readLesson = useMemo(
    () => (guided ? (id: string) => void navigate(lessonPath(id)) : null),
    [guided, navigate],
  );
  useOmniShortcut();
  // Alerts engine → live region + row highlight (the OS notification comes from Rust).
  useAlertFired();
  // Guided first run (UI_SPEC §10.2): no profile yet → `/welcome`, once per run.
  useFirstRunRedirect();
  // Settings → Trading row density (P8-03), read by every DataTable.
  const density = useSettings().data?.density ?? "compact";

  return (
    <DensityContext.Provider value={density}>
      <div className="flex h-full min-h-0 flex-col bg-bg text-text">
        <TopBar />

        <div className="flex min-h-0 flex-1">
          <SideNav />

          <div className="flex min-h-0 min-w-0 flex-1 flex-col">
            {/* Global banners (UI_SPEC §6.2) */}
            <Banners />

            {/* Content area; practice money adds the practice frame (UI_SPEC §10.1) */}
            <ContentFrame>
              <TermCoachContext.Provider value={askCoachAboutTerm}>
                <TermLessonContext.Provider value={readLesson}>
                  <Outlet />
                </TermLessonContext.Provider>
              </TermCoachContext.Provider>
            </ContentFrame>
          </div>

          {/* The dock pushes the content area: Omni (UI_SPEC §5.8) or the coach (§10.9) */}
          {guided ? <CoachDock /> : <OmniDock />}
        </div>

        <StatusBar notice={<UpdateNotice />} />

        {/* The one polite live region (UI_SPEC §9): order status changes, alert fires. */}
        <LiveRegion />

        {/* First-run safety tour (UI_SPEC §6.4); also opened from Settings. */}
        <SafetyTourHost />
      </div>
    </DensityContext.Provider>
  );
}
