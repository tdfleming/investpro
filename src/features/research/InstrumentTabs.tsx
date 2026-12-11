import { useState } from "react";
import { Link } from "react-router-dom";
import { Card } from "../../components";
import { EventsPanel } from "./EventsPanel";
import { FundamentalsPanel } from "./FundamentalsPanel";
import { NewsList } from "./NewsList";
import { researchPath } from "./paths";
import { useMode } from "../shell/modeStore";
import { Tabs, type TabDef } from "./Tabs";

type InstrumentTab = "overview" | "news" | "events";

const TABS: readonly TabDef<InstrumentTab>[] = [
  { id: "overview", label: "Overview" },
  { id: "news", label: "News" },
  { id: "events", label: "Events" },
];

/**
 * Instrument page tabs (UI_SPEC §5.5): Overview (fundamentals summary), News, Events.
 * `instrumentId` is the instrument's UUID. The link to all research is Pro only (§10.5).
 */
export function InstrumentTabs({ instrumentId }: { instrumentId: string }) {
  const [tab, setTab] = useState<InstrumentTab>("overview");
  const guided = useMode() === "guided";
  return (
    <Card>
      <Tabs tabs={TABS} value={tab} onChange={setTab} ariaLabel="Instrument details">
        {tab === "overview" && (
          <div className="flex flex-col gap-4">
            <FundamentalsPanel instrumentId={instrumentId} summary />
            {!guided && (
              <Link
                to={researchPath(instrumentId)}
                className="self-start text-[13px] text-accent-text underline"
              >
                All research: statements, analysts, transcripts
              </Link>
            )}
          </div>
        )}
        {tab === "news" && <NewsList instrumentIds={[instrumentId]} />}
        {tab === "events" && <EventsPanel instrumentId={instrumentId} />}
      </Tabs>
    </Card>
  );
}
