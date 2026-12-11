// Today (`/today`, the Guided default route; UI_SPEC §10.3, task N1-09). Only
// the brief card uses AI. Health, reasons and the mix are Rust's rules-based `plan_health` (kept fresh by the Shell's
// `plan-health` listener), holdings are the portfolio poller's positions (real money) or
// the paper account's (practice, N2-03). Every read here is a GET or a paper read; nothing
// on this screen can place, change or cancel an order.
import { useMemo } from "react";
import { toAppError } from "../../lib/types";
import { AttentionCard, type AttentionItem } from "./AttentionCard";
import { BriefCard } from "./BriefCard";
import { displayName, phraseReason, TODAY_COPY } from "./copy";
import { HealthCard } from "./HealthCard";
import { HoldingsCard } from "./HoldingsCard";
import { FinishPlanCard } from "./PlanCards";
import { findBroadFund, useBroadFunds, usePlanCurrent, usePlanHealth } from "./queries";
import { useHoldings, useHoldingsCard } from "./useHoldings";

const EMPTY: never[] = [];

export function TodayPage() {
  const health = usePlanHealth();
  const plans = usePlanCurrent();
  const funds = useBroadFunds();
  const reasons = health.data?.reasons ?? EMPTY;
  // Names for the table and for "{Name}" in the reasons (broad funds carry their own).
  const { card, names } = useHoldingsCard(useHoldings(), reasons);

  const items: AttentionItem[] = useMemo(
    () =>
      reasons.map((reason) => {
        const fund = findBroadFund(funds.data, reason.instrumentId, reason.symbol);
        const name = fund?.name ?? (reason.instrumentId ? names.get(reason.instrumentId) : null);
        return { reason, sentence: phraseReason(reason, displayName(name, reason.symbol)) };
      }),
    [reasons, funds.data, names],
  );

  const healthError = health.isError ? toAppError(health.error) : null;

  return (
    <section aria-labelledby="today-title" className="flex flex-col gap-6">
      <h1 id="today-title" className="text-[22px] font-bold text-text">
        {TODAY_COPY.title}
      </h1>

      <HealthCard
        health={health.data}
        isPending={health.isPending}
        error={healthError}
        onRetry={() => void health.refetch()}
        target={plans.data?.accepted?.targetMix ?? null}
        sentences={items.map((i) => i.sentence)}
      />

      <BriefCard />

      <AttentionCard
        health={health.data}
        items={items}
        isPending={health.isPending}
        error={healthError}
        onRetry={() => void health.refetch()}
      />

      <HoldingsCard {...card} />

      <FinishPlanCard
        plans={plans.data}
        isPending={plans.isPending}
        error={plans.isError ? toAppError(plans.error) : null}
        onRetry={() => void plans.refetch()}
      />
    </section>
  );
}
