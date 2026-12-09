import { Badge, EmptyState, ErrorState, type BadgeTone } from "../../components";
import { toAppError, type AnalystConsensus, type AnalystRating } from "../../lib/types";
import { PanelSkeleton } from "./PanelStates";
import { useAnalysts } from "./queries";
import { money } from "./researchFormat";

export const RATING_LABEL: Record<AnalystRating, string> = {
  STRONG_BUY: "Strong buy",
  BUY: "Buy",
  HOLD: "Hold",
  SELL: "Sell",
  STRONG_SELL: "Strong sell",
  OTHER: "Other",
};

const RATING_TONE: Record<AnalystRating, BadgeTone> = {
  STRONG_BUY: "gain",
  BUY: "gain",
  HOLD: "neutral",
  SELL: "loss",
  STRONG_SELL: "loss",
  OTHER: "outline",
};

type Dist = NonNullable<AnalystConsensus["distribution"]>;
const DIST_ORDER: readonly (keyof Dist)[] = ["strong_buy", "buy", "hold", "sell", "strong_sell"];
const DIST_LABEL: Record<keyof Dist, string> = {
  strong_buy: "Strong buy",
  buy: "Buy",
  hold: "Hold",
  sell: "Sell",
  strong_sell: "Strong sell",
};

/** Analyst consensus (UI_SPEC §5.6): rating, price target, recommendation counts. */
export function AnalystsPanel({ instrumentId }: { instrumentId: string }) {
  const q = useAnalysts(instrumentId);
  if (q.isPending) return <PanelSkeleton label="Loading analyst consensus" rows={4} />;
  if (q.isError) {
    return <ErrorState error={toAppError(q.error)} onRetry={() => void q.refetch()} />;
  }
  const a = q.data;
  if (a === null || (!a.rating && !a.price_target && !a.distribution)) {
    return <EmptyState text="No analyst coverage for this instrument." />;
  }
  // Analyst counts are whole numbers (not money), so plain arithmetic is fine here.
  const total = a.distribution
    ? DIST_ORDER.reduce((sum, k) => sum + (a.distribution?.[k] ?? 0), 0)
    : 0;

  return (
    <div className="flex flex-col gap-6">
      <div className="flex flex-wrap items-center gap-3">
        <span className="text-[12px] font-semibold text-muted">Consensus</span>
        {a.rating ? (
          <Badge tone={RATING_TONE[a.rating]}>{RATING_LABEL[a.rating]}</Badge>
        ) : (
          <span className="text-[13px] text-muted">—</span>
        )}
        <span className="text-[12px] text-muted">
          as of <span className="font-num tabular-nums">{a.date}</span>
          {total > 0 && ` · ${total} analysts`}
        </span>
      </div>

      {a.price_target && (
        <section aria-label="Price target" className="flex flex-col gap-2">
          <h3 className="text-[13px] font-semibold text-text">Price target</h3>
          <dl className="grid grid-cols-3 gap-6 sm:max-w-md">
            {(
              [
                ["Low", a.price_target.low],
                ["Average", a.price_target.average],
                ["High", a.price_target.high],
              ] as const
            ).map(([label, v]) => (
              <div key={label} className="flex flex-col gap-0.5">
                <dt className="text-[12px] font-semibold text-muted">{label}</dt>
                <dd className="font-num text-[13px] text-text tabular-nums">
                  {money(v, a.price_target?.currency)}
                </dd>
              </div>
            ))}
          </dl>
        </section>
      )}

      {a.distribution && total > 0 && (
        <section aria-label="Recommendations" className="flex flex-col gap-2">
          <h3 className="text-[13px] font-semibold text-text">Recommendations</h3>
          <ul aria-label="Analyst recommendations" className="flex max-w-md flex-col gap-1.5">
            {DIST_ORDER.map((k) => {
              const n = a.distribution?.[k] ?? 0;
              return (
                <li key={k} className="grid grid-cols-[96px_1fr_40px] items-center gap-3">
                  <span className="text-[13px] text-text-2">{DIST_LABEL[k]}</span>
                  <span aria-hidden="true" className="h-2 rounded-pill bg-s2">
                    <span
                      className="block h-2 rounded-pill bg-accent"
                      style={{ width: `${(n / total) * 100}%` }}
                    />
                  </span>
                  <span className="text-right font-num text-[13px] text-text tabular-nums">
                    {n}
                  </span>
                </li>
              );
            })}
          </ul>
        </section>
      )}
    </div>
  );
}
