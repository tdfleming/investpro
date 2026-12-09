import type { ReactNode } from "react";
import { DataTable, EmptyState, ErrorState, type DataTableColumn } from "../../components";
import { fmtQty } from "../../lib/format";
import {
  toAppError,
  type DividendEvent,
  type EarningsEvent,
  type IpoEvent,
  type SplitEvent,
} from "../../lib/types";
import { PanelSkeleton } from "./PanelStates";
import { useEvents } from "./queries";
import { bigMoney, money, plainPct, signedPct, text } from "./researchFormat";

const REPORT_TIME: Record<NonNullable<EarningsEvent["report_time"]>, string> = {
  BMO: "Before open",
  AMC: "After close",
  OTHER: "—",
};

const mono = (s: string) => <span className="font-num tabular-nums">{s}</span>;

/** "4-for-1" from numerator 4, denominator 1. */
export function splitRatio(s: SplitEvent): string {
  return `${fmtQty(s.numerator)}-for-${fmtQty(s.denominator)}`;
}

function Section<T>({
  title,
  rows,
  columns,
  rowKey,
}: {
  title: string;
  rows: readonly T[];
  columns: DataTableColumn<T>[];
  rowKey: (row: T, i: number) => string;
}): ReactNode {
  if (rows.length === 0) return null;
  const keyed = rows.map((r, i) => ({ r, k: rowKey(r, i) }));
  return (
    <section aria-label={title} className="flex flex-col gap-2">
      <h3 className="text-[13px] font-semibold text-text">{title}</h3>
      <DataTable
        caption={title}
        rows={keyed}
        rowKey={(x) => x.k}
        columns={columns.map((c) => ({ ...c, cell: (x: { r: T }) => c.cell(x.r) }))}
      />
    </section>
  );
}

/**
 * Corporate events (UI_SPEC §5.6 Research, instrument page Events tab): earnings,
 * dividends, splits and IPOs from a year ago to 60 days ahead (the API's default range).
 */
export function EventsPanel({ instrumentId }: { instrumentId: string }) {
  const q = useEvents(instrumentId);
  if (q.isPending) return <PanelSkeleton label="Loading events" rows={5} />;
  if (q.isError) {
    return <ErrorState error={toAppError(q.error)} onRetry={() => void q.refetch()} />;
  }
  const e = q.data;
  const cur = e.reporting_currency;
  if (!e.earnings.length && !e.dividends.length && !e.splits.length && !e.ipos.length) {
    return <EmptyState text="No corporate events in the past year or the next 60 days." />;
  }

  const earnings: DataTableColumn<EarningsEvent>[] = [
    { key: "date", header: "Date", cell: (r) => mono(r.date) },
    {
      key: "time",
      header: "Time",
      cell: (r) => (r.report_time ? REPORT_TIME[r.report_time] : "—"),
    },
    { key: "epsEst", header: "EPS est.", numeric: true, cell: (r) => money(r.eps_estimate, cur) },
    { key: "eps", header: "EPS actual", numeric: true, cell: (r) => money(r.eps_actual, cur) },
    {
      key: "epsSurprise",
      header: "EPS surprise",
      numeric: true,
      cell: (r) => signedPct(r.eps_surprise_percent),
    },
    {
      key: "revEst",
      header: "Revenue est.",
      numeric: true,
      cell: (r) => bigMoney(r.revenue_estimate, cur),
    },
    {
      key: "rev",
      header: "Revenue actual",
      numeric: true,
      cell: (r) => bigMoney(r.revenue_actual, cur),
    },
    {
      key: "revSurprise",
      header: "Rev. surprise",
      numeric: true,
      cell: (r) => signedPct(r.revenue_surprise_percent),
    },
    {
      key: "transcript",
      header: "Transcript",
      cell: (r) => (r.transcript_available ? "Available" : "—"),
    },
  ];

  const dividends: DataTableColumn<DividendEvent>[] = [
    { key: "ex", header: "Ex-date", cell: (r) => mono(r.ex_date) },
    { key: "amount", header: "Amount", numeric: true, cell: (r) => money(r.dividend_amount, cur) },
    {
      key: "adjusted",
      header: "Adjusted",
      numeric: true,
      cell: (r) => money(r.adjusted_dividend_amount, cur),
    },
    { key: "yield", header: "Yield", numeric: true, cell: (r) => plainPct(r.dividend_yield) },
    { key: "freq", header: "Frequency", cell: (r) => text(r.frequency) },
    { key: "record", header: "Record", cell: (r) => mono(text(r.record_date)) },
    { key: "pay", header: "Payment", cell: (r) => mono(text(r.payment_date)) },
    { key: "declared", header: "Declared", cell: (r) => mono(text(r.declaration_date)) },
  ];

  const splits: DataTableColumn<SplitEvent>[] = [
    { key: "date", header: "Date", cell: (r) => mono(r.date) },
    { key: "ratio", header: "Ratio", numeric: true, cell: (r) => splitRatio(r) },
    { key: "type", header: "Type", cell: (r) => r.split_type },
  ];

  const ipos: DataTableColumn<IpoEvent>[] = [
    { key: "date", header: "Date", cell: (r) => mono(r.date) },
    { key: "company", header: "Company", cell: (r) => text(r.company) },
    { key: "exchange", header: "Exchange", cell: (r) => text(r.exchange) },
    { key: "range", header: "Price range", cell: (r) => text(r.price_range) },
    { key: "shares", header: "Shares", cell: (r) => text(r.shares) },
    { key: "status", header: "Status", cell: (r) => text(r.actions) },
  ];

  return (
    <div className="flex flex-col gap-6">
      <Section
        title="Earnings"
        rows={e.earnings}
        columns={earnings}
        rowKey={(r, i) => `${r.date}-${i}`}
      />
      <Section
        title="Dividends"
        rows={e.dividends}
        columns={dividends}
        rowKey={(r, i) => `${r.ex_date}-${i}`}
      />
      <Section
        title="Splits"
        rows={e.splits}
        columns={splits}
        rowKey={(r, i) => `${r.date}-${i}`}
      />
      <Section title="IPOs" rows={e.ipos} columns={ipos} rowKey={(r, i) => `${r.date}-${i}`} />
    </div>
  );
}
