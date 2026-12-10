// Economic calendar (UI_SPEC §5.11 panel 2): US events today and the next 7 days from
// `get_economic_events`, grouped by New York date. Figures are shown exactly as sent.
import { useQuery } from "@tanstack/react-query";
import { Badge, Card, EmptyState, ErrorState } from "../../components";
import { getEconomicEvents } from "../../lib/ipc";
import { toAppError, type EconomicEvent } from "../../lib/types";
import { PanelSkeleton } from "../research/PanelStates";
import { fmtEtTime, fmtFigure, groupByDay, impactLabel } from "./marketsFormat";

/** The calendar refreshes once a day upstream; 10 minutes keeps fresh prints visible. */
const CALENDAR_STALE_MS = 10 * 60_000;

export const economicEventsKey = ["economic-events"] as const;

const TH = "px-3 py-2 text-[11px] font-semibold tracking-[0.06em] text-muted uppercase";
const NUM_TD = "px-3 py-2 text-right font-num text-[13px] whitespace-nowrap tabular-nums";

function EventRow({ e }: { e: EconomicEvent }) {
  const impact = impactLabel(e.impact);
  return (
    <tr className="border-t border-line-soft">
      <td className="px-3 py-2 font-num text-[13px] whitespace-nowrap text-text-2 tabular-nums">
        <time dateTime={e.timestamp}>{fmtEtTime(e.timestamp)}</time>
      </td>
      <th scope="row" className="px-3 py-2 text-left text-[13px] font-normal text-text">
        {e.name}
      </th>
      <td className="px-3 py-2">
        {impact ? (
          <Badge tone={e.impact === "HIGH" ? "info" : "outline"}>{impact}</Badge>
        ) : (
          <span className="text-[13px] text-muted">—</span>
        )}
      </td>
      <td className={`${NUM_TD} text-text`}>{fmtFigure(e.actual, e.unit)}</td>
      <td className={`${NUM_TD} text-text-2`}>{fmtFigure(e.estimate, e.unit)}</td>
      <td className={`${NUM_TD} text-text-2`}>{fmtFigure(e.previous, e.unit)}</td>
    </tr>
  );
}

export function EconomicCalendar() {
  const q = useQuery({
    queryKey: economicEventsKey,
    queryFn: () => getEconomicEvents(),
    staleTime: CALENDAR_STALE_MS,
  });

  let body;
  if (q.isPending) {
    body = <PanelSkeleton label="Loading economic calendar" rows={6} />;
  } else if (q.isError && !q.data) {
    body = <ErrorState error={toAppError(q.error)} onRetry={() => void q.refetch()} />;
  } else if (q.data.length === 0) {
    body = <EmptyState text="No US economic events in the next 7 days." />;
  } else {
    body = (
      <div className="max-h-[420px] overflow-auto">
        <table className="w-full border-collapse">
          <caption className="sr-only">US economic events, New York time</caption>
          <thead className="sticky top-0 bg-s1">
            <tr>
              <th scope="col" className={`${TH} text-left`}>
                Time (ET)
              </th>
              <th scope="col" className={`${TH} text-left`}>
                Event
              </th>
              <th scope="col" className={`${TH} text-left`}>
                Impact
              </th>
              <th scope="col" className={`${TH} text-right`}>
                Actual
              </th>
              <th scope="col" className={`${TH} text-right`}>
                Estimate
              </th>
              <th scope="col" className={`${TH} text-right`}>
                Previous
              </th>
            </tr>
          </thead>
          {groupByDay(q.data).map((day) => (
            <tbody key={day.key}>
              <tr>
                <th
                  scope="rowgroup"
                  colSpan={6}
                  className="border-t border-line bg-s2 px-3 py-1.5 text-left text-[12px] font-semibold text-text-2"
                >
                  {day.label}
                </th>
              </tr>
              {day.events.map((e, i) => (
                <EventRow key={`${e.timestamp}-${e.name}-${i}`} e={e} />
              ))}
            </tbody>
          ))}
        </table>
      </div>
    );
  }

  return (
    <Card title="Economic calendar" flush={(q.data?.length ?? 0) > 0}>
      {body}
    </Card>
  );
}
