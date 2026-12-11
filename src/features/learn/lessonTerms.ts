// The glossary term behind a plan-health reason or a pre-trade fact. Its lesson, if any, is the
// glossary's `lessonId` (see `LessonLink`), so lesson ids live in one place.
import type { PlanHealthReasonKind, PretradeFactKind } from "../../lib/types";

const REASON_TERM: Partial<Record<PlanHealthReasonKind, string>> = {
  drift: "rebalancing",
  position_over_limit: "diversification",
  big_move: "volatility",
  earnings_soon: "earnings",
};

const FACT_TERM: Partial<Record<PretradeFactKind, string>> = {
  over_limit: "diversification",
  core_over_target: "diversification",
  earnings_soon: "earnings",
  chasing: "volatility",
  panic_sell: "volatility",
  wash_sale_may: "wash-sale",
  day_trade: "day-trade",
};

export const reasonTerm = (kind: PlanHealthReasonKind): string | null => REASON_TERM[kind] ?? null;
export const factTerm = (kind: PretradeFactKind): string | null => FACT_TERM[kind] ?? null;
