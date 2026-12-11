// Discover's results (docs/UI_SPEC.md §10.4): the broad-fund list, or one page of a screener
// the user ran. Prices and market values stay strings (CLAUDE.md rule 3).
import { useQuery } from "@tanstack/react-query";
import { useEffect, useMemo, useRef, type ReactNode } from "react";
import { useNavigate } from "react-router-dom";
import {
  Card,
  DataTable,
  EmptyState,
  ErrorState,
  Skeleton,
  type DataTableColumn,
} from "../../components";
import { fmtPrice } from "../../lib/format";
import { runScreener } from "../../lib/ipc";
import { toAppError, type BroadFund, type ScreenerColumn } from "../../lib/types";
import { useQuotes } from "../../lib/useQuotes";
import { instrumentPath } from "../market/instrument";
import { catalogInfo, type CatalogInfo } from "../screener/model";
import { useScreenerCatalog } from "../screener/queries";
import { toResultRow } from "../screener/ResultsTable";
import { whatItIs } from "../today/HoldingsCard";
import { findBroadFund, useBroadFunds, usePlanCurrent } from "../today/queries";
import { useHoldings } from "../today/useHoldings";
import { DISCOVER_COPY } from "./copy";
import { useDiscoverStore, type Shown } from "./discoverStore";
import { FilterEditor } from "./FilterEditor";
import { byFitThenValue, FIT_TEXT, fitOf, type Fit, type FitInputs } from "./fit";
import { searchRequest } from "./ideas";

type Found = {
  instrumentId: string;
  symbol: string;
  name: string | null;
  sector: string | undefined;
  price: string | null;
  marketCap: string | null;
};

type Row = Found & { whatItIs: string; fit: Fit };

function useFitInputs(): FitInputs {
  const { held, equity, unpriced } = useHoldings();
  const funds = useBroadFunds().data;
  const plan = usePlanCurrent().data;
  const planLimitPct = plan && (plan.accepted?.limits.positionLimitPct ?? null);
  return { held, equity, unpriced, funds, planLimitPct };
}

const COLUMNS: readonly DataTableColumn<Row>[] = [
  {
    key: "name",
    header: "Name",
    cell: (r) => (
      <span className="flex items-baseline gap-2">
        {r.name && <span className="font-semibold text-text">{r.name}</span>}
        {/* Symbols keep their exact spacing (CLAUDE.md rule 6). */}
        <span className="font-num whitespace-pre text-muted">{r.symbol}</span>
      </span>
    ),
  },
  {
    key: "what",
    header: "What it is",
    cell: (r) => <span className="text-text-2">{r.whatItIs}</span>,
  },
  {
    key: "price",
    header: "Price",
    numeric: true,
    cell: (r) => (r.price === null ? "—" : fmtPrice(r.price)),
  },
  {
    key: "fit",
    header: "Fits your plan",
    cell: (r) => (
      <span className={r.fit === "over" ? "text-live" : "text-text-2"}>{FIT_TEXT[r.fit]}</span>
    ),
  },
];

function FoundTable({ caption, found }: { caption: string; found: readonly Found[] }) {
  const navigate = useNavigate();
  const inputs = useFitInputs();
  const rows = found
    .map((f): Row => {
      const fund = findBroadFund(inputs.funds, f.instrumentId, f.symbol);
      return {
        ...f,
        name: fund?.name ?? f.name,
        whatItIs: whatItIs(fund, f.sector),
        fit: fitOf({ ...f, company: f.sector !== undefined }, inputs),
      };
    })
    .sort(byFitThenValue);
  return (
    <DataTable
      caption={caption}
      columns={COLUMNS}
      rows={rows}
      rowKey={(r) => r.instrumentId}
      onRowClick={(r) => navigate(instrumentPath(r.instrumentId))}
      rowLabel={(r) => DISCOVER_COPY.open(r.name ?? r.symbol)}
    />
  );
}

/** Rows without an instrument id or symbol can't be opened and are left out, as are repeats. */
function toFound(rows: readonly ScreenerColumn[][]): Found[] {
  const found = new Map<string, Found>();
  for (const raw of rows) {
    const { instrumentId, symbol, cells } = toResultRow(raw);
    if (!instrumentId || !symbol || found.has(instrumentId)) continue;
    const text = (name: string) => cells.find((c) => c.field.name === name)?.value || null;
    found.set(instrumentId, {
      instrumentId,
      symbol,
      name: text("name"),
      sector: text("sector") ?? undefined,
      price: text("price"),
      marketCap: text("market_cap"),
    });
  }
  return [...found.values()];
}

const RESULTS_STALE_MS = 5 * 60_000;

function SearchResults({
  shown,
  info,
}: {
  shown: Extract<Shown, { kind: "search" }>;
  info: CatalogInfo;
}) {
  const request = useMemo(() => searchRequest(shown.filters, shown.sorts, info), [shown, info]);
  // Mounted only after "See the list" or "Run search".
  const results = useQuery({
    queryKey: ["discover", "results", request],
    queryFn: () => runScreener(request),
    staleTime: RESULTS_STALE_MS,
  });
  const found = useMemo(() => results.data && toFound(results.data.rows), [results.data]);
  if (found) {
    return found.length === 0 ? (
      <EmptyState text={DISCOVER_COPY.noMatches} />
    ) : (
      <>
        <FoundTable caption={shown.title} found={found} />
        <p role="status" className="px-4 pt-3 text-[12px] text-muted">
          {DISCOVER_COPY.showing(found.length, results.data?.totalItems)}
        </p>
      </>
    );
  }
  if (results.isError) {
    return (
      <div className="p-4">
        <ErrorState error={toAppError(results.error)} onRetry={() => void results.refetch()} />
      </div>
    );
  }
  return <Loading />;
}

function Loading() {
  return (
    <div className="flex flex-col gap-2 p-4" role="status" aria-label={DISCOVER_COPY.searching}>
      {[0, 1, 2, 3].map((i) => (
        <Skeleton key={i} w="100%" h={28} />
      ))}
    </div>
  );
}

function SearchShown({ shown }: { shown: Extract<Shown, { kind: "search" }> }) {
  const catalog = useScreenerCatalog();
  const show = useDiscoverStore((s) => s.show);
  const info = useMemo(() => catalog.data && catalogInfo(catalog.data), [catalog.data]);
  return (
    <>
      <div className="border-b border-line-soft p-4">
        <FilterEditor
          filters={shown.filters}
          alreadyRun
          onRun={(filters) => show({ ...shown, filters })}
        />
      </div>
      {info ? (
        <SearchResults shown={shown} info={info} />
      ) : catalog.isError ? (
        <div className="p-4">
          <ErrorState error={toAppError(catalog.error)} onRetry={() => void catalog.refetch()} />
        </div>
      ) : (
        <Loading />
      )}
    </>
  );
}

const NO_FUNDS: readonly BroadFund[] = [];

function FundsShown() {
  const funds = useBroadFunds();
  const list = funds.data ?? NO_FUNDS;
  const ids = useMemo(() => list.flatMap((f) => (f.instrumentId ? [f.instrumentId] : [])), [list]);
  const quotes = useQuotes("discover:funds", ids);
  if (funds.data) {
    const found = list.flatMap((f): Found[] =>
      f.instrumentId
        ? [
            {
              instrumentId: f.instrumentId,
              symbol: f.symbol,
              name: f.name,
              sector: undefined,
              price:
                quotes.find((q) => q.instrumentId === f.instrumentId)?.snapshot?.last_trade
                  ?.price ?? null,
              marketCap: null,
            },
          ]
        : [],
    );
    return (
      <>
        {found.length > 0 && <FoundTable caption={DISCOVER_COPY.funds} found={found} />}
        {found.length < list.length && (
          <p className="px-4 pt-3 text-[12px] text-muted">{DISCOVER_COPY.fundsPartial}</p>
        )}
      </>
    );
  }
  if (funds.isError) {
    return (
      <div className="p-4">
        <ErrorState error={toAppError(funds.error)} onRetry={() => void funds.refetch()} />
      </div>
    );
  }
  return <Loading />;
}

export function Results() {
  const shown = useDiscoverStore((s) => s.shown);
  const seq = useDiscoverStore((s) => s.seq);
  if (!shown) return null;
  const funds = shown.kind === "funds";
  return (
    <ResultsCard key={seq} seq={seq} title={funds ? DISCOVER_COPY.funds : shown.title}>
      {funds ? <FundsShown /> : <SearchShown shown={shown} />}
    </ResultsCard>
  );
}

// The last list that took focus: coming back to the page doesn't move focus again.
let focusedSeq = 0;

function ResultsCard({
  seq,
  title,
  children,
}: {
  seq: number;
  title: string;
  children: ReactNode;
}) {
  const headingRef = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (focusedSeq === seq) return;
    focusedSeq = seq;
    headingRef.current?.focus();
  }, [seq]);
  return (
    <Card
      flush
      data-testid="discover-results"
      title={
        <span ref={headingRef} tabIndex={-1} className="outline-none">
          {title}
        </span>
      }
    >
      {children}
      <p className="p-4 text-[12px] text-muted">{DISCOVER_COPY.footer}</p>
    </Card>
  );
}
