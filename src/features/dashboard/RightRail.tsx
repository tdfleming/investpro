import type { ReactNode } from "react";
import { useQuery } from "@tanstack/react-query";
import { useNavigate } from "react-router-dom";
import { Button, EmptyState, ErrorState, Price, Qty, Skeleton } from "../../components";
import { fmtTime } from "../../lib/format";
import { getExecutions } from "../../lib/ipc";
import { toAppError, type Execution } from "../../lib/types";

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

/** Placeholder until watchlists land (P2-04). */
function WatchlistSection() {
  const navigate = useNavigate();
  return (
    <RailSection title="Watchlist">
      <EmptyState
        className="py-6"
        text={NO_WATCHLIST_TEXT}
        action={
          <Button size="sm" onClick={() => navigate("/watchlists")}>
            Go to watchlists
          </Button>
        }
      />
    </RailSection>
  );
}

function FillRow({ e }: { e: Execution }) {
  const meta = [fmtTime(e.transaction_time), e.venue].filter(Boolean).join(" · ");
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
 * Dashboard right rail (UI_SPEC §4, §5.3): first watchlist + last 5 executions.
 * A full-height side column (320 px, `--bg-side`, left border) at xl+; below xl it
 * stacks under the page content with a top border.
 */
export function RightRail({ accountId, enabled }: RightRailProps) {
  return (
    <aside
      aria-label="Watchlist and recent fills"
      className="flex shrink-0 flex-col gap-6 border-t border-line bg-bg-side p-4 *:shrink-0 xl:min-h-0 xl:w-[320px] xl:overflow-auto xl:border-t-0 xl:border-l"
    >
      <WatchlistSection />
      <RecentFills accountId={accountId} enabled={enabled} />
    </aside>
  );
}
