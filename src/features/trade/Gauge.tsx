// UI_SPEC §10.6 step 3: the plan-fit gauge. A bar for this holding's share of the portfolio
// after the order, with the plan's limit and hard-ceiling marks. Percent strings from Rust
// are compared exactly (`compareDecimal`) and placed into CSS `calc()` as they are, so no
// value is ever turned into a JS number (CLAUDE.md rule 3).
import { cx } from "../../components/cx";
import { compareDecimal, toScaled } from "../../lib/decimal";
import { TRADE_COPY } from "./copy";

/** The bar spans 0 … ceiling × 1.2, so the ceiling mark sits at about 83 %. */
function at(pct: string, ceiling: string): string {
  return `clamp(0%, calc(${pct} / (${ceiling} * 1.2) * 100%), 100%)`;
}

export function Gauge({
  weightPct,
  limitPct,
  ceilingPct,
}: {
  weightPct: string;
  limitPct: string;
  ceilingPct: string;
}) {
  // Only plain decimals reach the style attribute.
  if ([weightPct, limitPct, ceilingPct].some((v) => toScaled(v) === null)) return null;
  if (compareDecimal(ceilingPct, "0") !== 1) return null;
  const over = compareDecimal(weightPct, limitPct) === 1;
  const overCeiling = compareDecimal(weightPct, ceilingPct) === 1;
  return (
    <div
      role="img"
      aria-label={`${TRADE_COPY.gaugeLabel}: ${weightPct}%. ${TRADE_COPY.limitMark(limitPct)}. ${TRADE_COPY.ceilingMark(ceilingPct)}.`}
      className="flex flex-col gap-1"
      data-testid="plan-gauge"
    >
      <div className="relative h-2.5 w-full rounded-pill bg-s3">
        <div
          className={cx(
            "absolute inset-y-0 left-0 rounded-pill",
            overCeiling ? "bg-loss" : over ? "bg-live" : "bg-accent",
          )}
          style={{ width: at(weightPct, ceilingPct) }}
        />
        <span
          aria-hidden="true"
          className="absolute -inset-y-1 w-0.5 bg-text-2"
          style={{ left: at(limitPct, ceilingPct) }}
        />
        <span
          aria-hidden="true"
          className="absolute -inset-y-1 w-0.5 bg-loss"
          style={{ left: at(ceilingPct, ceilingPct) }}
        />
      </div>
      <div aria-hidden="true" className="relative h-4 text-[11px] text-muted">
        <span className="absolute -translate-x-1/2" style={{ left: at(limitPct, ceilingPct) }}>
          {TRADE_COPY.limitMark(limitPct)}
        </span>
        <span className="absolute -translate-x-1/2" style={{ left: at(ceilingPct, ceilingPct) }}>
          {TRADE_COPY.ceilingMark(ceilingPct)}
        </span>
      </div>
    </div>
  );
}
