import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Card, ErrorState, Segmented, type SegmentedOption } from "../../components";
import { balancesKey, positionsKey } from "../../lib/events";
import { fmtAccount } from "../../lib/format";
import { getBalances, getPositions } from "../../lib/ipc";
import { toAppError, type HistoryRange } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";
import { ExposureTiles } from "./ExposureTiles";
import { HistoryChart } from "./HistoryChart";
import { PositionsSkeleton, PositionsTable } from "./PositionsTable";
import { RightRail } from "./RightRail";
import { Tiles, TilesSkeleton } from "./Tiles";

const RANGES: readonly SegmentedOption<HistoryRange>[] = [
  { value: "1D", label: "1D" },
  { value: "1W", label: "1W" },
  { value: "1M", label: "1M" },
  { value: "YTD", label: "YTD" },
];

/**
 * Portfolio dashboard (UI_SPEC §5.3). Balances and positions live in the
 * `['balances', id]` / `['positions', id]` query cache, which the Shell's
 * `usePositionUpdates` hook refreshes from every `position-update` event, so this page
 * re-renders live without its own listener.
 */
export function PortfolioPage() {
  const session = useSessionStore((s) => s.session);
  const connected = session?.state === "connected";
  const accountId = connected ? session.selectedAccountId : undefined;
  const enabled = connected && accountId !== undefined;
  const [range, setRange] = useState<HistoryRange>("1M");

  const balances = useQuery({
    queryKey: balancesKey(accountId),
    queryFn: getBalances,
    enabled,
  });
  const positions = useQuery({
    queryKey: positionsKey(accountId),
    queryFn: getPositions,
    enabled,
  });

  const accountKind = balances.data
    ? balances.data.margin_type === "NONE"
      ? "Cash"
      : "Margin"
    : null;

  return (
    // At xl+ (always, given the 1280 px minimum window) the page is pinned to the Shell's
    // <main> with `absolute inset-0`: that ignores main's `p-6`, so the right rail runs
    // full height edge to edge (UI_SPEC §4), and gives both columns a definite height
    // so each scrolls on its own. (A `calc(100% + 3rem)` height didn't resolve in the
    // macOS WebKit webview, so nothing scrolled.) Below xl the page stacks in normal flow
    // and <main> scrolls it.
    <div className="-m-6 flex flex-col xl:absolute xl:inset-0 xl:m-0 xl:flex-row">
      <section
        aria-labelledby="portfolio-title"
        className="flex min-w-0 flex-col gap-6 p-6 *:shrink-0 xl:min-h-0 xl:flex-1 xl:overflow-auto"
      >
        <header className="flex flex-wrap items-center justify-between gap-4">
          <div className="flex items-baseline gap-4">
            <h1 id="portfolio-title" className="text-[22px] font-bold text-text">
              Portfolio
            </h1>
            {balances.data && accountKind && (
              <span className="font-num text-[13px] text-muted tabular-nums">
                Account {fmtAccount(balances.data.account_id)} · {accountKind}
              </span>
            )}
          </div>
          <Segmented ariaLabel="History range" options={RANGES} value={range} onChange={setRange} />
        </header>

        {!enabled ? (
          <p className="text-[14px] text-muted">No account connected.</p>
        ) : balances.isPending ? (
          <TilesSkeleton />
        ) : balances.isError ? (
          <ErrorState error={toAppError(balances.error)} onRetry={() => void balances.refetch()} />
        ) : (
          <Tiles balances={balances.data} />
        )}

        {enabled && (
          <ExposureTiles
            accountId={accountId}
            positions={positions.data}
            positionsUpdatedAt={positions.dataUpdatedAt}
            positionsError={positions.isError}
          />
        )}

        <HistoryChart accountId={accountId} range={range} enabled={enabled} />

        <Card title="Positions" flush>
          {!enabled ? null : positions.isPending ? (
            <PositionsSkeleton />
          ) : positions.isError ? (
            <div className="p-4">
              <ErrorState
                error={toAppError(positions.error)}
                onRetry={() => void positions.refetch()}
              />
            </div>
          ) : (
            <PositionsTable positions={positions.data} />
          )}
        </Card>
      </section>

      <RightRail accountId={accountId} enabled={enabled} />
    </div>
  );
}
