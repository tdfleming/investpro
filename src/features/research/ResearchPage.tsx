import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useParams, useSearchParams } from "react-router-dom";
import { Card, ErrorState, Skeleton } from "../../components";
import { getInstrument } from "../../lib/ipc";
import { toAppError, type Instrument } from "../../lib/types";
import { instrumentKey } from "../market/InstrumentPage";
import { instrumentPath } from "../market/instrument";
import { SearchBox } from "../market/SearchBox";
import { AnalystsPanel } from "./AnalystsPanel";
import { EventsPanel } from "./EventsPanel";
import { FundamentalsPanel } from "./FundamentalsPanel";
import { NewsList } from "./NewsList";
import { StatementPanel } from "./StatementPanel";
import { isTab, RESEARCH_TABS, researchPath, type ResearchTab } from "./paths";
import { Tabs } from "./Tabs";
import { TranscriptsPanel } from "./TranscriptsPanel";

/**
 * Research (UI_SPEC §5.6): `/research` asks for a symbol; `/research/:id` shows the
 * instrument's research in tabs (`?tab=` keeps the selected tab in the URL). The URL id
 * may be a UUID, ticker or OSI symbol (resolved with `get_instrument`); research calls
 * always use the instrument's UUID.
 */
export function ResearchPage() {
  const { id } = useParams<{ id: string }>();
  return id ? <InstrumentResearch id={id} /> : <ResearchHome />;
}

function ResearchHome() {
  const navigate = useNavigate();
  return (
    <section aria-labelledby="research-title" className="flex flex-col gap-4">
      <h1 id="research-title" className="text-[22px] font-bold text-text">
        Research
      </h1>
      <Card>
        <div className="flex flex-col gap-3">
          <p className="text-[14px] text-muted">
            Search for a symbol to see its fundamentals, financial statements, analyst views,
            earnings calls, events and news.
          </p>
          <SearchBox
            label="Search symbols for research"
            globalShortcut={false}
            className="w-80"
            onSelect={(inst) => navigate(researchPath(inst.id))}
          />
        </div>
      </Card>
    </section>
  );
}

function InstrumentResearch({ id }: { id: string }) {
  const instrument = useQuery({
    queryKey: instrumentKey(id),
    queryFn: () => getInstrument(id),
  });
  if (instrument.isPending) {
    return (
      <section aria-busy="true" className="flex flex-col gap-3">
        <h1 className="sr-only">Loading research</h1>
        <Skeleton w={180} h={28} />
        <Skeleton w="100%" h={32} />
        <Skeleton w="100%" h={240} />
      </section>
    );
  }
  if (instrument.isError) {
    return (
      <section className="flex flex-col gap-4">
        <h1 className="text-[22px] font-bold text-text">Research</h1>
        <ErrorState
          error={toAppError(instrument.error)}
          onRetry={() => void instrument.refetch()}
        />
      </section>
    );
  }
  return <ResearchTabs inst={instrument.data} />;
}

function ResearchTabs({ inst }: { inst: Instrument }) {
  const [params, setParams] = useSearchParams();
  const raw = params.get("tab");
  const tab: ResearchTab = isTab(raw) ? raw : "fundamentals";
  const select = (t: ResearchTab) =>
    setParams(t === "fundamentals" ? {} : { tab: t }, { replace: true });

  let panel;
  switch (tab) {
    case "fundamentals":
      panel = <FundamentalsPanel instrumentId={inst.id} />;
      break;
    case "income":
    case "balance":
    case "cashflow":
      panel = <StatementPanel key={tab} instrumentId={inst.id} kind={tab} />;
      break;
    case "analysts":
      panel = <AnalystsPanel instrumentId={inst.id} />;
      break;
    case "transcripts":
      panel = <TranscriptsPanel instrumentId={inst.id} />;
      break;
    case "events":
      panel = <EventsPanel instrumentId={inst.id} />;
      break;
    case "news":
      panel = <NewsList instrumentIds={[inst.id]} />;
      break;
  }

  return (
    <section aria-labelledby="research-title" className="flex flex-col gap-4">
      <header className="flex flex-wrap items-baseline gap-x-4 gap-y-1">
        <h1 id="research-title" className="text-[22px] font-bold text-text">
          <span className="font-num font-semibold whitespace-pre tabular-nums">{inst.symbol}</span>{" "}
          research
        </h1>
        {inst.name && <span className="text-[14px] text-text-2">{inst.name}</span>}
        <Link to={instrumentPath(inst.id)} className="text-[13px] text-accent-text underline">
          Instrument page
        </Link>
      </header>
      <Card>
        <Tabs tabs={RESEARCH_TABS} value={tab} onChange={select} ariaLabel="Research">
          {panel}
        </Tabs>
      </Card>
    </section>
  );
}
