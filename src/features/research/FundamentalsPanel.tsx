import { EmptyState, ErrorState } from "../../components";
import { toAppError, type Fundamentals } from "../../lib/types";
import { PanelSkeleton } from "./PanelStates";
import { useFundamentals } from "./queries";
import { bigMoney, count, fixed2, money, ratioPct, text } from "./researchFormat";

type Item = { label: string; value: string; mono?: boolean };

/** The key figures, in display order. */
export function fundamentalItems(f: Fundamentals): Item[] {
  const cur = f.reporting_currency;
  const range =
    f.fifty_two_week_low !== null && f.fifty_two_week_high !== null
      ? `${money(f.fifty_two_week_low, cur)} – ${money(f.fifty_two_week_high, cur)}`
      : "—";
  return [
    { label: "Market cap", value: bigMoney(f.market_cap, cur), mono: true },
    { label: "P/E", value: fixed2(f.price_to_earnings), mono: true },
    { label: "EPS (TTM)", value: money(f.earnings_per_share, cur), mono: true },
    { label: "Dividend yield", value: ratioPct(f.dividend_yield), mono: true },
    { label: "Beta", value: fixed2(f.beta), mono: true },
    { label: "52-week range", value: range, mono: true },
    { label: "Previous close", value: money(f.previous_close, cur), mono: true },
    { label: "Avg. volume (30 days)", value: count(f.average_volume), mono: true },
    { label: "Sector", value: text(f.sector) },
    { label: "Industry", value: text(f.industry) },
    { label: "Listed", value: text(f.list_date), mono: true },
    { label: "Reporting currency", value: text(f.reporting_currency) },
  ];
}

/**
 * Fundamentals (UI_SPEC §5.6 Research, and the instrument page's Overview tab with
 * `summary`): a grid of key figures and, unless `summary`, the company description.
 */
export function FundamentalsPanel({
  instrumentId,
  summary = false,
}: {
  instrumentId: string;
  summary?: boolean;
}) {
  const q = useFundamentals(instrumentId);
  if (q.isPending) return <PanelSkeleton label="Loading fundamentals" rows={4} />;
  if (q.isError) {
    return <ErrorState error={toAppError(q.error)} onRetry={() => void q.refetch()} />;
  }
  if (q.data === null) {
    return <EmptyState text="ClearStreet has no fundamentals for this instrument." />;
  }
  const items = fundamentalItems(q.data);
  const shown = summary ? items.slice(0, 8) : items;
  return (
    <div className="flex flex-col gap-4">
      <dl className="grid grid-cols-2 gap-x-6 gap-y-3 md:grid-cols-4">
        {shown.map((it) => (
          <div key={it.label} className="flex min-w-0 flex-col gap-0.5">
            <dt className="text-[12px] font-semibold text-muted">{it.label}</dt>
            <dd
              className={
                it.mono ? "font-num text-[13px] text-text tabular-nums" : "text-[13px] text-text"
              }
            >
              {it.value}
            </dd>
          </div>
        ))}
      </dl>
      {!summary && q.data.description && (
        <p className="max-w-[72ch] text-[14px] leading-relaxed text-text-2">{q.data.description}</p>
      )}
    </div>
  );
}
