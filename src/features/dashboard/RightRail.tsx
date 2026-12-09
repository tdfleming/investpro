import { useState, type ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "react-router-dom";
import { Button, EmptyState, ErrorState, Price, Qty, Select, Skeleton } from "../../components";
import { exchangeName } from "../../lib/exchanges";
import { fmtTime } from "../../lib/format";
import { getExecutions } from "../../lib/ipc";
import { useSettings, useUpdateSettings } from "../../lib/settings";
import {
  toAppError,
  type Execution,
  type WatchlistDetail,
  type WatchlistEntry,
} from "../../lib/types";
import { useWatchlist, useWatchlists, watchlistPath } from "../watchlists/queries";
import { PctChange, PriceOrDash, SymbolCell, useWatchlistRows } from "../watchlists/WatchlistTable";

export const executionsKey = (accountId: number | undefined) => ["executions", accountId] as const;

export const NO_WATCHLIST_TEXT = "No watchlist yet.";
export const NO_FILLS_TEXT = "No recent fills.";

const SIDE_CLASS: Record<Execution["side"], string> = {
  BUY: "text-gain",
  SELL: "text-loss",
  OTHER: "text-text-2",
};

function RailSection({ title, children }: { title: string; children: ReactNode }) {
  const id = `rail-${title.toLowerCase().replace(/\s+/g, "-")}`;
  return (
    <section aria-labelledby={id} className="flex flex-col gap-2">
      <h2 id={id} className="text-[15px] font-semibold text-text">
        {title}
      </h2>
      {children}
    </section>
  );
}

/** Most watchlist rows the rail shows (UI_SPEC §5.3: 6–10 rows). */
export const RAIL_WATCHLIST_ROWS = 10;

function GoToWatchlists() {
  const navigate = useNavigate();
  return (
    <Button size="sm" onClick={() => navigate("/watchlists")}>
      Go to watchlists
    </Button>
  );
}

function RailLoading({ testId }: { testId: string }) {
  return (
    <div className="flex flex-col gap-2" data-testid={testId}>
      {[0, 1, 2].map((i) => (
        <Skeleton key={i} w="100%" h={28} />
      ))}
    </div>
  );
}

/**
 * The watchlist the rail shows: `preferred` (the saved `railWatchlistId`) when it still
 * exists, otherwise the first one (e.g. the saved list was deleted). Undefined when there
 * are no watchlists.
 */
export function railWatchlistId(
  lists: readonly WatchlistEntry[],
  preferred: string | undefined,
): string | undefined {
  const match = preferred === undefined ? undefined : lists.find((w) => w.id === preferred);
  return (match ?? lists[0])?.id;
}

/**
 * The chosen watchlist (default: the first) with live quotes: symbol, last, % change
 * (UI_SPEC §5.3). With more than one watchlist a select switches it; the choice is saved
 * as `railWatchlistId` in settings.
 */
function WatchlistSection({ enabled }: { enabled: boolean }) {
  const lists = useWatchlists(enabled);
  const entries = lists.data ?? [];
  // A saved choice only matters when there is more than one list to choose from.
  const choosable = entries.length > 1;
  const settings = useSettings(enabled && choosable);
  const saveSettings = useUpdateSettings();
  // This session's pick, shown at once even if saving it fails.
  const [picked, setPicked] = useState<string | undefined>(undefined);
  const preferred = picked ?? settings.data?.railWatchlistId;
  const selectedId = railWatchlistId(entries, preferred);

  function choose(id: string) {
    setPicked(id);
    // A failed save only means the choice isn't remembered next launch; the rail still
    // shows it now, so there is nothing to surface.
    saveSettings.mutate({ railWatchlistId: id });
  }

  const picker = choosable ? (
    <Select
      aria-label="Choose watchlist"
      options={entries.map((w) => ({ value: w.id, label: w.name }))}
      value={selectedId}
      onChange={(e) => choose(e.target.value)}
      className="min-w-0 flex-1"
    />
  ) : undefined;

  let body;
  if (lists.isPending || (choosable && settings.isPending && picked === undefined)) {
    body = <RailLoading testId="rail-watchlist-loading" />;
  } else if (lists.isError) {
    body = <ErrorState error={toAppError(lists.error)} onRetry={() => void lists.refetch()} />;
  } else if (selectedId === undefined) {
    body = <EmptyState className="py-6" text={NO_WATCHLIST_TEXT} action={<GoToWatchlists />} />;
  } else {
    body = <ChosenWatchlist id={selectedId} enabled={enabled} picker={picker} />;
  }
  return <RailSection title="Watchlist">{body}</RailSection>;
}

function ChosenWatchlist({
  id,
  enabled,
  picker,
}: {
  id: string;
  enabled: boolean;
  picker: ReactNode;
}) {
  const detail = useWatchlist(id, enabled);
  let body;
  if (detail.isPending) body = <RailLoading testId="rail-watchlist-loading" />;
  else if (detail.isError) {
    body = <ErrorState error={toAppError(detail.error)} onRetry={() => void detail.refetch()} />;
  } else body = <RailWatchlist detail={detail.data} />;
  return (
    <div className="flex flex-col gap-1">
      <div className="flex items-center justify-between gap-2 text-[13px]">
        {picker ?? <span className="min-w-0 truncate text-text-2">{detail.data?.name ?? ""}</span>}
        <Link to={watchlistPath(id)} className="shrink-0 text-accent-text hover:underline">
          View all
        </Link>
      </div>
      {body}
    </div>
  );
}

function RailWatchlist({ detail }: { detail: WatchlistDetail }) {
  const items = detail.items.slice(0, RAIL_WATCHLIST_ROWS);
  const rows = useWatchlistRows(`dashboard-watchlist:${detail.id}`, items);
  return (
    <div className="flex flex-col gap-1">
      {rows.length === 0 ? (
        <EmptyState className="py-6" text={noSymbolsInText(detail.name)} />
      ) : (
        <ul aria-label={`Watchlist ${detail.name}`} className="m-0 flex list-none flex-col p-0">
          {rows.map(({ item, snapshot }) => (
            <li
              key={item.id}
              className="flex items-baseline gap-2 border-b border-line-soft py-1.5 text-[13px] last:border-b-0"
            >
              <span className="min-w-0 flex-1 truncate">
                <SymbolCell item={item} />
              </span>
              <span className="text-text">
                <PriceOrDash value={snapshot?.last_trade?.price} />
              </span>
              <span className="w-16 text-right">
                <PctChange value={snapshot?.session.change_percent} />
              </span>
            </li>
          ))}
        </ul>
      )}
    </div>
  );
}

export function noSymbolsInText(name: string): string {
  return `No symbols in ${name} yet.`;
}

function FillRow({ e }: { e: Execution }) {
  const meta = [fmtTime(e.transaction_time), e.venue && exchangeName(e.venue)]
    .filter(Boolean)
    .join(" · ");
  return (
    <li className="flex flex-col gap-0.5 border-b border-line-soft py-2 last:border-b-0">
      <div className="flex items-baseline gap-2 text-[13px]">
        <span className={`font-semibold ${SIDE_CLASS[e.side]}`}>{e.side}</span>
        <Qty value={e.quantity} className="text-text" />
        {/* OSI symbols keep their exact spacing (CLAUDE.md rule 6). */}
        <span className="min-w-0 truncate font-num whitespace-pre text-text">
          {e.symbol ?? "—"}
        </span>
        {e.price && (
          <span className="ml-auto text-text-2">
            <span className="sr-only">at </span>
            <Price value={e.price} />
          </span>
        )}
      </div>
      <div className="font-num text-[12px] text-muted tabular-nums">{meta}</div>
    </li>
  );
}

function RecentFills({ accountId, enabled }: { accountId: number | undefined; enabled: boolean }) {
  const query = useQuery({
    queryKey: executionsKey(accountId),
    queryFn: () => getExecutions(),
    enabled: enabled && accountId !== undefined,
  });

  let body;
  if (query.isPending) {
    body = (
      <div className="flex flex-col gap-2" data-testid="fills-loading">
        {[0, 1, 2].map((i) => (
          <Skeleton key={i} w="100%" h={36} />
        ))}
      </div>
    );
  } else if (query.isError) {
    body = <ErrorState error={toAppError(query.error)} onRetry={() => void query.refetch()} />;
  } else if (query.data.items.length === 0) {
    body = <EmptyState className="py-6" text={NO_FILLS_TEXT} />;
  } else {
    body = (
      <ul className="m-0 flex list-none flex-col p-0">
        {query.data.items.slice(0, 5).map((e) => (
          <FillRow key={e.id} e={e} />
        ))}
      </ul>
    );
  }
  return <RailSection title="Recent fills">{body}</RailSection>;
}

export type RightRailProps = { accountId: number | undefined; enabled: boolean };

/**
 * Dashboard right rail (UI_SPEC §4, §5.3): chosen watchlist (default first) + last 5
 * executions.
 * A full-height side column (320 px, `--bg-side`, left border) at xl+; below xl it
 * stacks under the page content with a top border.
 */
export function RightRail({ accountId, enabled }: RightRailProps) {
  return (
    <aside
      aria-label="Watchlist and recent fills"
      className="flex shrink-0 flex-col gap-6 border-t border-line bg-bg-side p-4 *:shrink-0 xl:min-h-0 xl:w-[320px] xl:overflow-auto xl:border-t-0 xl:border-l"
    >
      <WatchlistSection enabled={enabled} />
      <RecentFills accountId={accountId} enabled={enabled} />
    </aside>
  );
}
