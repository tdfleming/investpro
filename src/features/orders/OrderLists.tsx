import { useId, useRef, useState, type KeyboardEvent } from "react";
import { Badge, Button, Card, ErrorState, Skeleton } from "../../components";
import { cx } from "../../components/cx";
import { toAppError } from "../../lib/types";
import { FillsTable } from "./FillsTable";
import {
  AllOrdersTable,
  OpenOrdersTable,
  openRows,
  type OrderActions,
  type UnknownActions,
} from "./OpenOrdersTable";
import {
  useAllOrders,
  useFillsToday,
  useOpenOrders,
  useSelectedAccountId,
  useUnknownOrders,
} from "./useOrderData";

export type OrderListTab = "open" | "fills" | "all";

const TABS: readonly { id: OrderListTab; label: string }[] = [
  { id: "open", label: "Open" },
  { id: "fills", label: "Fills today" },
  { id: "all", label: "All orders" },
];

export type OrderListsProps = {
  /** ACTIONS slot on open orders (P3-10: Replace / Cancel). No column when omitted. */
  actions?: OrderActions;
  /** ACTIONS slot on UNKNOWN rows (P3-07: Check now / Dismiss). */
  unknownActions?: UnknownActions;
  className?: string;
};

function ListSkeleton() {
  return (
    <div className="flex flex-col gap-2 p-4" data-testid="orders-loading">
      {[0, 1, 2].map((i) => (
        <Skeleton key={i} w="100%" h={28} />
      ))}
    </div>
  );
}

/**
 * Order lists card (UI_SPEC §5.4): tabs "Open · n", "Fills today · n", "All orders".
 * Open orders and today's fills come from the orders poller's `order-update` event (via
 * the Shell's `useOrderUpdates`); "All orders" pages through `list_orders`.
 * Self-contained so the Orders page can mount it as `<OrderLists />`.
 */
export function OrderLists({ actions, unknownActions, className }: OrderListsProps) {
  const accountId = useSelectedAccountId();
  const [tab, setTab] = useState<OrderListTab>("open");
  const baseId = useId();
  const tabRefs = useRef<Record<OrderListTab, HTMLButtonElement | null>>({
    open: null,
    fills: null,
    all: null,
  });

  const open = useOpenOrders(accountId);
  const unknown = useUnknownOrders(accountId);
  const fills = useFillsToday(accountId);
  const all = useAllOrders(accountId, tab === "all");

  const counts: Partial<Record<OrderListTab, number>> = {
    open: open.data ? openRows(open.data, unknown.data).length : undefined,
    fills: fills.data?.length,
  };

  function onTabKeyDown(e: KeyboardEvent<HTMLButtonElement>, index: number) {
    let next: number | null = null;
    if (e.key === "ArrowRight") next = (index + 1) % TABS.length;
    else if (e.key === "ArrowLeft") next = (index - 1 + TABS.length) % TABS.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = TABS.length - 1;
    if (next === null) return;
    e.preventDefault();
    const t = TABS[next];
    if (!t) return;
    setTab(t.id);
    tabRefs.current[t.id]?.focus();
  }

  const tabList = (
    <div role="tablist" aria-label="Order lists" className="flex items-center gap-1">
      {TABS.map((t, i) => {
        const selected = t.id === tab;
        const count = counts[t.id];
        return (
          <button
            key={t.id}
            ref={(el) => {
              tabRefs.current[t.id] = el;
            }}
            type="button"
            role="tab"
            id={`${baseId}-tab-${t.id}`}
            aria-selected={selected}
            aria-label={count !== undefined ? `${t.label} · ${count}` : undefined}
            aria-controls={`${baseId}-panel-${t.id}`}
            tabIndex={selected ? 0 : -1}
            onClick={() => setTab(t.id)}
            onKeyDown={(e) => onTabKeyDown(e, i)}
            className={cx(
              "inline-flex h-8 items-center gap-2 rounded-sm px-3 text-[13px] transition-colors duration-150 ease-out",
              selected
                ? "bg-s3 font-semibold text-text"
                : "text-text-2 hover:bg-s2 hover:text-text",
            )}
          >
            {t.label}
            {count !== undefined && (
              <Badge tone={t.id === "open" && count > 0 ? "info" : "neutral"}>
                <span className="font-num tabular-nums">{count}</span>
              </Badge>
            )}
          </button>
        );
      })}
    </div>
  );

  let body;
  if (accountId === undefined) {
    body = <p className="p-4 text-[14px] text-muted">No account connected.</p>;
  } else if (tab === "open") {
    body = open.isPending ? (
      <ListSkeleton />
    ) : open.isError ? (
      <div className="p-4">
        <ErrorState error={toAppError(open.error)} onRetry={() => void open.refetch()} />
      </div>
    ) : (
      <OpenOrdersTable
        orders={open.data}
        unknown={unknown.data ?? []}
        actions={actions}
        unknownActions={unknownActions}
      />
    );
  } else if (tab === "fills") {
    body = fills.isPending ? (
      <ListSkeleton />
    ) : fills.isError ? (
      <div className="p-4">
        <ErrorState error={toAppError(fills.error)} onRetry={() => void fills.refetch()} />
      </div>
    ) : (
      <FillsTable fills={fills.data} />
    );
  } else {
    body = all.isPending ? (
      <ListSkeleton />
    ) : all.isError ? (
      <div className="p-4">
        <ErrorState error={toAppError(all.error)} onRetry={() => void all.refetch()} />
      </div>
    ) : (
      <div className="flex flex-col">
        <AllOrdersTable orders={all.data.pages.flatMap((p) => p.items)} />
        {all.hasNextPage && (
          <div className="flex justify-center p-3">
            <Button
              size="sm"
              onClick={() => void all.fetchNextPage()}
              disabled={all.isFetchingNextPage}
            >
              {all.isFetchingNextPage ? "Loading…" : "Load more"}
            </Button>
          </div>
        )}
      </div>
    );
  }

  return (
    <Card title="Orders" actions={tabList} flush className={className}>
      <div
        role="tabpanel"
        id={`${baseId}-panel-${tab}`}
        aria-labelledby={`${baseId}-tab-${tab}`}
        tabIndex={0}
      >
        {body}
      </div>
    </Card>
  );
}
