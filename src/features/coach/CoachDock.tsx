// The Guided mode dock (docs/UI_SPEC.md §10.9): the coach, plus a tab with the unchanged Omni
// panel when Omni is on for the account. Same frame, width and open flag as the Omni dock.
import { useEffect, useRef, type KeyboardEvent } from "react";
import { cx } from "../../components/cx";
import { DockFrame } from "../omni/DockFrame";
import { OmniPanel } from "../omni/OmniDock";
import { useOmniStore } from "../omni/omniStore";
import { useOmniEntitlement } from "../omni/queries";
import { CoachPanel } from "./CoachPanel";
import { useCoachStore, type CoachTab } from "./coachStore";
import { COACH_COPY } from "./copy";

export const COACH_DOCK_ID = "coach-dock";

const TABS: readonly { id: CoachTab; label: string }[] = [
  { id: "coach", label: COACH_COPY.title },
  { id: "omni", label: COACH_COPY.omniTab },
];

function DockTabs({ value, onChange }: { value: CoachTab; onChange: (tab: CoachTab) => void }) {
  const refs = useRef<Partial<Record<CoachTab, HTMLButtonElement | null>>>({});
  function onKeyDown(e: KeyboardEvent<HTMLButtonElement>) {
    let next: CoachTab | null = null;
    if (e.key === "ArrowLeft" || e.key === "ArrowRight")
      next = value === "coach" ? "omni" : "coach";
    else if (e.key === "Home") next = "coach";
    else if (e.key === "End") next = "omni";
    if (!next) return;
    e.preventDefault();
    onChange(next);
    refs.current[next]?.focus();
  }
  return (
    <div
      role="tablist"
      aria-label={COACH_COPY.tabs}
      className="flex shrink-0 gap-1 border-b border-line px-3 py-2"
    >
      {TABS.map((t) => (
        <button
          key={t.id}
          ref={(el) => {
            refs.current[t.id] = el;
          }}
          type="button"
          role="tab"
          id={`coach-tab-${t.id}`}
          aria-selected={t.id === value}
          aria-controls="coach-tabpanel"
          tabIndex={t.id === value ? 0 : -1}
          onClick={() => onChange(t.id)}
          onKeyDown={onKeyDown}
          className={cx(
            "inline-flex h-8 items-center rounded-sm px-3 text-[13px] transition-colors duration-150 ease-out",
            t.id === value
              ? "bg-s3 font-semibold text-text"
              : "text-text-2 hover:bg-s2 hover:text-text",
          )}
        >
          {t.label}
        </button>
      ))}
    </div>
  );
}

function OpenDock() {
  const omniView = useOmniStore((s) => s.view);
  const showChat = useOmniStore((s) => s.showChat);
  const tab = useCoachStore((s) => s.tab);
  const selectTab = useCoachStore((s) => s.selectTab);
  const entitled = useOmniEntitlement().data?.enabled === true;
  // Settings → Omni "Review and enable…" opens Omni's consent screen, entitled or not.
  const consenting = omniView === "consent";
  const showTabs = entitled || consenting;
  const active: CoachTab = consenting ? "omni" : showTabs ? tab : "coach";

  // Stay on Omni once it has been enabled there.
  useEffect(() => {
    if (consenting) selectTab("omni");
  }, [consenting, selectTab]);

  function onTab(next: CoachTab) {
    if (next === "coach" && consenting) showChat();
    selectTab(next);
  }

  const panel = active === "omni" ? <OmniPanel /> : <CoachPanel />;
  return (
    <DockFrame
      id={COACH_DOCK_ID}
      title={
        <>
          <span aria-hidden="true" className="mr-2 text-coach">
            ✦
          </span>
          {COACH_COPY.title}
        </>
      }
      closeLabel={COACH_COPY.close}
      resizeLabel={COACH_COPY.resize}
    >
      {showTabs ? (
        <>
          <DockTabs value={active} onChange={onTab} />
          <div
            role="tabpanel"
            id="coach-tabpanel"
            aria-labelledby={`coach-tab-${active}`}
            className="flex min-h-0 flex-1 flex-col"
          >
            {panel}
          </div>
        </>
      ) : (
        panel
      )}
    </DockFrame>
  );
}

export function CoachDock() {
  const open = useOmniStore((s) => s.open);
  return open ? <OpenDock /> : null;
}
