import { useId } from "react";
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { Card, Change, EmptyState, ErrorState, Skeleton } from "../../components";
import { fmtMoney } from "../../lib/format";
import { getPortfolioHistory } from "../../lib/ipc";
import { toAppError, type HistoryRange, type PortfolioHistorySegment } from "../../lib/types";
import { chartGeometry, subtractDecimal } from "../../lib/decimal";

export const historyKey = (accountId: number | undefined, range: HistoryRange) =>
  ["portfolio-history", accountId, range] as const;

const WIDTH = 720;
const HEIGHT = 200;
const PADDING = 8;

export const RANGE_LABEL: Record<HistoryRange, string> = {
  "1D": "today",
  "1W": "past week",
  "1M": "past month",
  YTD: "year to date",
};

type SeriesPoint = { date: string; value: string };

/**
 * Equity series for the chart: the first segment's start-of-day equity, then each segment's
 * end-of-day equity (UI_SPEC §5.3 "eod_equity per segment"). Starting from sod_equity gives
 * 1D (a single segment) a real line from open to now instead of a lone dot.
 */
export function historySeries(segments: readonly PortfolioHistorySegment[]): SeriesPoint[] {
  if (segments.length === 0) return [];
  return [
    { date: segments[0].date, value: segments[0].sod_equity },
    ...segments.map((s) => ({ date: s.date, value: s.eod_equity })),
  ];
}

/** Accessible text version of the chart; every value comes from the string formatters. */
export function historySummary(series: readonly SeriesPoint[], range: HistoryRange): string {
  if (series.length === 0) return "";
  const first = series[0];
  const last = series[series.length - 1];
  const geo = chartGeometry(
    series.map((p) => p.value),
    WIDTH,
    HEIGHT,
    PADDING,
  );
  const parts = [
    `Portfolio value ${RANGE_LABEL[range]}: from ${fmtMoney(first.value)} on ${first.date} to ${fmtMoney(last.value)} on ${last.date}.`,
  ];
  if (geo) {
    parts.push(
      `High ${fmtMoney(series[geo.maxIndex].value)} on ${series[geo.maxIndex].date}, low ${fmtMoney(series[geo.minIndex].value)} on ${series[geo.minIndex].date}.`,
    );
  }
  return parts.join(" ");
}

function toPath(points: readonly { x: number; y: number }[]): string {
  return points
    .map((p, i) => `${i === 0 ? "M" : "L"}${p.x.toFixed(2)},${p.y.toFixed(2)}`)
    .join(" ");
}

function ChartSvg({ series, summaryId }: { series: SeriesPoint[]; summaryId: string }) {
  // Pixel geometry only (see chartGeometry): never displayed, never used for money logic.
  const geo = chartGeometry(
    series.map((p) => p.value),
    WIDTH,
    HEIGHT,
    PADDING,
  );
  if (!geo) return null;
  const line = toPath(geo.points);
  const firstX = geo.points[0].x.toFixed(2);
  const lastX = geo.points[geo.points.length - 1].x.toFixed(2);
  const bottom = (HEIGHT - PADDING).toFixed(2);
  const area = `${line} L${lastX},${bottom} L${firstX},${bottom} Z`;

  return (
    <svg
      role="img"
      aria-labelledby={summaryId}
      viewBox={`0 0 ${WIDTH} ${HEIGHT}`}
      preserveAspectRatio="none"
      className="block h-[200px] w-full"
    >
      <path d={area} fill="var(--accent)" fillOpacity={0.12} stroke="none" />
      <path
        d={line}
        fill="none"
        stroke="var(--chart-line)"
        strokeWidth={2}
        strokeLinejoin="round"
        strokeLinecap="round"
        vectorEffect="non-scaling-stroke"
      />
    </svg>
  );
}

export type HistoryChartProps = {
  accountId: number | undefined;
  range: HistoryRange;
  enabled: boolean;
};

export function HistoryChart({ accountId, range, enabled }: HistoryChartProps) {
  const summaryId = useId();
  const query = useQuery({
    queryKey: historyKey(accountId, range),
    queryFn: () => getPortfolioHistory(range),
    enabled: enabled && accountId !== undefined,
    placeholderData: keepPreviousData,
  });

  const series = query.data ? historySeries(query.data) : [];
  const change =
    series.length > 0 ? subtractDecimal(series[series.length - 1].value, series[0].value) : null;

  let body;
  if (query.isPending) {
    body = (
      <div data-testid="history-loading">
        <Skeleton w="100%" h={200} />
      </div>
    );
  } else if (query.isError) {
    body = <ErrorState error={toAppError(query.error)} onRetry={() => void query.refetch()} />;
  } else if (series.length === 0) {
    body = <EmptyState text="No portfolio history for this period yet." />;
  } else {
    body = (
      <figure className="m-0">
        <ChartSvg series={series} summaryId={summaryId} />
        <figcaption id={summaryId} className="sr-only">
          {historySummary(series, range)}
        </figcaption>
      </figure>
    );
  }

  return (
    <Card
      title="Portfolio history"
      actions={
        change !== null && !query.isError ? (
          <span className="text-[13px]">
            <span className="sr-only">Change {RANGE_LABEL[range]}: </span>
            <Change value={change} />
          </span>
        ) : undefined
      }
      aria-busy={query.isFetching}
    >
      {body}
    </Card>
  );
}
