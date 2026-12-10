// Market status + session times (UI_SPEC §5.11 panel 1). Same data as the top bar:
// `get_market_status` (shared `["market-status"]` query) plus the clock poller's
// `market-status` event, which refreshes the schedule when the open/session state changes.
import { useState } from "react";
import { useQuery } from "@tanstack/react-query";
import { Badge, Card, ErrorState, Skeleton } from "../../components";
import { useTauriEvent, type MarketStatusEvent } from "../../lib/events";
import { getMarketStatus } from "../../lib/ipc";
import { toAppError, type MarketHoursDetail, type TradingSessions } from "../../lib/types";
import { detailToStatusEvent, formatMarketStatus } from "../shell/MarketStatus";
import { dayTypeLabel, fmtEtDay, nextSessionsDay, sessionRows } from "./marketsFormat";

export const marketStatusKey = ["market-status"] as const;

/** The market-status query shared with the top bar. */
export function useMarketHours() {
  return useQuery({ queryKey: marketStatusKey, queryFn: getMarketStatus });
}

function Sessions({
  title,
  note,
  sessions,
  empty,
}: {
  title: string;
  note: string | null;
  sessions: TradingSessions;
  empty: string;
}) {
  const rows = sessionRows(sessions);
  return (
    <div className="flex min-w-[220px] flex-1 flex-col gap-2">
      <h3 className="flex items-center gap-2 text-[12px] font-semibold text-muted">
        {title}
        {note && <Badge tone="neutral">{note}</Badge>}
      </h3>
      {rows.length === 0 ? (
        <p className="text-[13px] text-muted">{empty}</p>
      ) : (
        <dl className="flex flex-col gap-1">
          {rows.map((r) => (
            <div key={r.label} className="flex justify-between gap-4 text-[13px]">
              <dt className="text-text-2">{r.label}</dt>
              <dd className="font-num text-text tabular-nums">{r.range}</dd>
            </div>
          ))}
        </dl>
      )}
    </div>
  );
}

function sameState(a: MarketStatusEvent, b: MarketStatusEvent): boolean {
  return a.isOpen === b.isOpen && a.session === b.session;
}

export function MarketHoursBody({
  detail,
  live,
}: {
  detail: MarketHoursDetail;
  live: MarketStatusEvent | null;
}) {
  const display = formatMarketStatus(live ?? detailToStatusEvent(detail));
  const nextDay = nextSessionsDay(detail.next_sessions);
  return (
    <div className="flex flex-col gap-4">
      <p
        className={`flex items-center gap-2 text-[15px] font-semibold ${display.textClass}`}
        role="status"
      >
        <span
          aria-hidden="true"
          className={`inline-block h-2.5 w-2.5 shrink-0 rounded-pill ${display.dotClass}`}
        />
        {display.label}
      </p>
      <div className="flex flex-wrap gap-6">
        <Sessions
          title={`Today · ${fmtEtDay(detail.current_time)}`}
          note={dayTypeLabel(detail.status.day_type)}
          sessions={detail.today_sessions}
          empty="No trading today."
        />
        <Sessions
          title={nextDay ? `Next trading day · ${nextDay}` : "Next trading day"}
          note={null}
          sessions={detail.next_sessions}
          empty="Not announced yet."
        />
      </div>
    </div>
  );
}

export function MarketHours() {
  const q = useMarketHours();
  const [live, setLive] = useState<MarketStatusEvent | null>(null);

  useTauriEvent("market-status", (payload) => {
    setLive(payload);
    // A session started or ended since the schedule was read: read it again.
    if (q.data && !sameState(detailToStatusEvent(q.data), payload)) void q.refetch();
  });

  return (
    <Card title="Market hours">
      {q.isPending ? (
        <div className="flex flex-col gap-3" aria-busy="true" aria-label="Loading market hours">
          <Skeleton w={220} h={20} />
          <Skeleton w="100%" h={16} />
          <Skeleton w="100%" h={16} />
          <Skeleton w="100%" h={16} />
        </div>
      ) : q.isError && !q.data ? (
        <ErrorState error={toAppError(q.error)} onRetry={() => void q.refetch()} />
      ) : (
        <MarketHoursBody detail={q.data} live={live} />
      )}
    </Card>
  );
}
