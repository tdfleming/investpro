// Discover (`/discover`, docs/UI_SPEC.md §10.4): starter ideas, a search in the user's own
// words (the coach) and the results. Nothing runs until "See the list" or "Run search", and
// the rest of the page works with the coach off.
import { useQueryClient } from "@tanstack/react-query";
import { useMemo, type ReactNode } from "react";
import { Button, Callout, Card, ErrorState, Skeleton } from "../../components";
import { toAppError, type CoachProposalOf } from "../../lib/types";
import { AskInWords } from "../coach/AskInWords";
import { CoachGate } from "../coach/CoachGate";
import { COACH_COPY } from "../coach/copy";
import { SuggestionCard } from "../coach/SuggestionCard";
import { SearchBox } from "../market/SearchBox";
import { catalogInfo } from "../screener/model";
import { useScreenerCatalog } from "../screener/queries";
import { DISCOVER_COPY } from "./copy";
import { searchSuggestion, useDiscoverStore } from "./discoverStore";
import { FilterEditor } from "./FilterEditor";
import { starterIdeas, type Idea, type PlainFilter } from "./ideas";
import { Results } from "./Results";

export function DiscoverPage() {
  return (
    <section aria-labelledby="discover-title" className="flex flex-col gap-6">
      <header className="flex flex-col gap-1">
        <h1 id="discover-title" className="text-[22px] font-bold text-text">
          {DISCOVER_COPY.title}
        </h1>
        <p className="text-[14px] text-text-2">{DISCOVER_COPY.lead}</p>
      </header>
      <StarterIdeas />
      <InYourWords />
      <Results />
    </section>
  );
}

function StarterIdeas() {
  const catalog = useScreenerCatalog();
  const show = useDiscoverStore((s) => s.show);
  const ideas = useMemo(
    () => catalog.data && starterIdeas(catalogInfo(catalog.data)),
    [catalog.data],
  );
  return (
    <section aria-labelledby="discover-ideas" className="flex flex-col gap-3">
      <h2 id="discover-ideas" className="text-[15px] font-semibold text-text">
        {DISCOVER_COPY.ideas}
      </h2>
      <div className="grid gap-4 md:grid-cols-2">
        <IdeaCard title={DISCOVER_COPY.funds} onSee={() => show({ kind: "funds" })}>
          <p>{DISCOVER_COPY.fundsWhy}</p>
        </IdeaCard>
        {ideas ? (
          ideas.map((idea) => (
            <ScreenIdea
              key={idea.id}
              idea={idea}
              onSee={() =>
                show({ kind: "search", title: idea.title, filters: idea.filters, sorts: [] })
              }
            />
          ))
        ) : catalog.isError ? (
          <Card>
            <ErrorState error={toAppError(catalog.error)} onRetry={() => void catalog.refetch()} />
          </Card>
        ) : (
          [0, 1].map((i) => (
            <Card key={i}>
              <Skeleton w="100%" h={96} />
            </Card>
          ))
        )}
        <Card title={DISCOVER_COPY.known}>
          <div className="flex flex-col gap-3 text-[14px] text-text-2">
            <p>{DISCOVER_COPY.knownWhy}</p>
            <SearchBox
              label={DISCOVER_COPY.knownSearch}
              placeholder={DISCOVER_COPY.knownSearch}
              globalShortcut={false}
              className="w-full max-w-80"
            />
          </div>
        </Card>
      </div>
    </section>
  );
}

function IdeaCard({
  title,
  disabled,
  onSee,
  children,
}: {
  title: string;
  disabled?: boolean;
  onSee: () => void;
  children: ReactNode;
}) {
  return (
    <Card title={title}>
      <div className="flex h-full flex-col items-start justify-between gap-4 text-[14px] text-text-2">
        <div className="flex flex-col gap-2">{children}</div>
        <Button disabled={disabled} aria-label={DISCOVER_COPY.seeListOf(title)} onClick={onSee}>
          {DISCOVER_COPY.seeList}
        </Button>
      </div>
    </Card>
  );
}

function ScreenIdea({ idea, onSee }: { idea: Idea; onSee: () => void }) {
  const none = idea.filters.length === 0;
  return (
    <IdeaCard title={idea.title} disabled={none} onSee={onSee}>
      {none ? (
        <p>{DISCOVER_COPY.unavailable}</p>
      ) : (
        <>
          <p className="text-[12px] font-semibold text-muted">{DISCOVER_COPY.why}</p>
          <ul className="flex list-disc flex-col gap-1 pl-5">
            {idea.filters.map((f) => (
              <li key={f.line}>{f.line}</li>
            ))}
          </ul>
          {idea.note && <p className="text-[13px] text-muted">{idea.note}</p>}
        </>
      )}
    </IdeaCard>
  );
}

function InYourWords() {
  const queryClient = useQueryClient();
  const { asking, proposal, error } = searchSuggestion.useStore();
  return (
    <Card title={DISCOVER_COPY.wordsTitle}>
      <div className="flex flex-col gap-4">
        <CoachGate off={DISCOVER_COPY.wordsOff}>
          <AskInWords
            label={DISCOVER_COPY.wordsLabel}
            placeholder={DISCOVER_COPY.wordsPlaceholder}
            asking={asking}
            error={error}
            onAsk={(text) => void searchSuggestion.ask(queryClient, text)}
          />
        </CoachGate>
        {proposal && <SuggestedSearch key={proposal.proposalId} p={proposal} />}
      </div>
    </Card>
  );
}

function SuggestedSearch({ p }: { p: CoachProposalOf<"screener"> }) {
  const show = useDiscoverStore((s) => s.show);
  const filters = useMemo(
    () =>
      (p.request.filters ?? []).map((filter, i): PlainFilter => ({
        filter,
        line: p.plainFilters[i] ?? filter.left.name,
      })),
    [p],
  );
  return (
    <SuggestionCard
      title={DISCOVER_COPY.suggestedTitle}
      actions={
        <Button variant="ghost" onClick={searchSuggestion.clear}>
          {COACH_COPY.dismiss}
        </Button>
      }
    >
      <p className="text-[14px] text-text-2">{DISCOVER_COPY.readAs}</p>
      <FilterEditor
        filters={filters}
        onRun={(kept) => {
          searchSuggestion.clear();
          show({
            kind: "search",
            title: DISCOVER_COPY.wordsResults,
            filters: kept,
            sorts: p.request.sorts ?? [],
          });
        }}
      />
      {p.dropped.length > 0 && (
        <Callout tone="live" title={DISCOVER_COPY.dropped}>
          <ul className="list-disc pl-4">
            {p.dropped.map((d, i) => (
              <li key={i}>{d}</li>
            ))}
          </ul>
        </Callout>
      )}
    </SuggestionCard>
  );
}
