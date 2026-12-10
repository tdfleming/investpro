// Settings → Polling (UI_SPEC §5.10, task P8-03): how often each poller asks ClearStreet,
// read-only. The numbers come from Rust (`get_poll_intervals`, the constants the pollers
// run on), so they can't drift from what the app really does.
import { useQuery } from "@tanstack/react-query";
import { Skeleton } from "../../components";
import { getPollIntervals, type PollInterval } from "../../lib/ipc";
import { toAppError } from "../../lib/types";

export const POLLING_CARD_TITLE = "Polling";
export const POLLING_NOTE = "Set by InvestPro. Not editable.";

/** 3000 → "3 s", 300000 → "5 min", 1500 → "1.5 s". */
export function fmtInterval(ms: number): string {
  if (ms > 60_000 && ms % 60_000 === 0) return `${ms / 60_000} min`;
  return `${ms / 1000} s`;
}

const LABELS: Record<PollInterval["poller"], string> = {
  quotes: "Quotes",
  portfolio: "Portfolio",
  orders: "Orders",
  omni: "Omni",
  clock: "Market clock",
};

/** One line per poller, e.g. "3 s while the market is open, 60 s when it's closed". */
export function describeInterval(p: PollInterval): string {
  const open = fmtInterval(p.openMs);
  const closed = fmtInterval(p.closedMs);
  const idle = p.openMs === p.closedMs ? open : `${open} (market open) / ${closed} (closed)`;
  if (p.busyMs !== undefined) {
    const busy = fmtInterval(p.busyMs);
    if (p.poller === "omni") {
      const max = p.busyMaxMs !== undefined ? `, slowing to ${fmtInterval(p.busyMaxMs)}` : "";
      return `${busy} while an answer is coming in${max}; otherwise ${idle}`;
    }
    return `${busy} while you have open orders; otherwise ${idle}`;
  }
  if (p.openMs === p.closedMs) return open;
  return `${open} while the market is open, ${closed} when it's closed`;
}

export function PollingSettings() {
  const intervals = useQuery({
    queryKey: ["pollIntervals"],
    queryFn: getPollIntervals,
    staleTime: Infinity,
  });

  if (!intervals.data) {
    return intervals.isError ? (
      <p role="alert" className="text-[13px] text-loss-text">
        {toAppError(intervals.error).message}
      </p>
    ) : (
      <Skeleton w="100%" h={96} />
    );
  }

  return (
    <div className="flex flex-col gap-3">
      <dl className="flex flex-col gap-2">
        {intervals.data.map((p) => (
          <div key={p.poller} className="flex items-baseline justify-between gap-4 text-[14px]">
            <dt className="shrink-0 text-muted">{LABELS[p.poller]}</dt>
            <dd className="text-right text-text">{describeInterval(p)}</dd>
          </div>
        ))}
      </dl>
      <p className="text-[12px] text-muted">{POLLING_NOTE}</p>
    </div>
  );
}
