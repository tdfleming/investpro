// Today (`/today`, the Guided default route; UI_SPEC §10.3, task N1-09). Only
// the brief card uses AI. Health, reasons and the mix are Rust's rules-based `plan_health` (kept fresh by the Shell's
// `plan-health` listener), holdings are the portfolio poller's positions (real money) or
// the paper account's (practice, N2-03). Every read here is a GET or a paper read; nothing
// on this screen can place, change or cancel an order.
import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { balancesKey, positionsKey } from "../../lib/events";
import { getBalances, getPositions } from "../../lib/ipc";
import { toAppError } from "../../lib/types";
import { PAPER_REFRESH_MS, usePaperAccount, usePaperPositions } from "../practice/queries";
import { useModeStore } from "../shell/modeStore";
import { intervalFor } from "../shell/pollerStatus";
import { useSessionStore } from "../shell/sessionStore";
import { AttentionCard, type AttentionItem } from "./AttentionCard";
import { BriefCard } from "./BriefCard";
import { displayName, phraseReason, TODAY_COPY } from "./copy";
import { HealthCard } from "./HealthCard";
import { buildHoldingRows, HoldingsCard } from "./HoldingsCard";
import { FinishPlanCard } from "./PlanCards";
import {
  findBroadFund,
  holdingRows,
  paperHoldingPositions,
  paperNames,
  useBroadFunds,
  useInstrumentNames,
  usePlanCurrent,
  usePlanHealth,
  useSectors,
} from "./queries";

/** Rust's default position limit without an accepted plan (IPC.md `plan_health`). */
const DEFAULT_LIMIT_PCT = "10";
const EMPTY: never[] = [];

export function TodayPage() {
  const session = useSessionStore((s) => s.session);
  const connected = session?.state === "connected";
  const accountId = connected ? session.selectedAccountId : undefined;
  // Practice money reads the paper account (N2-03), never the real account's holdings.
  const practice = useModeStore((s) => s.state?.money === "practice");
  const enabled = connected && accountId !== undefined && !practice;

  const health = usePlanHealth();
  const plans = usePlanCurrent();
  const funds = useBroadFunds();
  const balances = useQuery({ queryKey: balancesKey(accountId), queryFn: getBalances, enabled });
  const positions = useQuery({
    queryKey: positionsKey(accountId),
    queryFn: getPositions,
    enabled,
  });
  const paperAccount = usePaperAccount(practice);
  const paperPositions = usePaperPositions(practice);

  const held = useMemo(() => {
    if (practice) {
      // No practice account yet: nothing held.
      if (paperAccount.data === null) return EMPTY;
      return paperPositions.data ? paperHoldingPositions(paperPositions.data) : undefined;
    }
    return positions.data ? holdingRows(positions.data) : undefined;
  }, [practice, paperAccount.data, paperPositions.data, positions.data]);
  const equity = practice ? paperAccount.data?.equity : balances.data?.equity;
  const knownNames = useMemo(
    () => paperNames(practice ? (paperPositions.data ?? EMPTY) : EMPTY),
    [practice, paperPositions.data],
  );
  const holdingsQuery = practice ? paperPositions : positions;
  const reasons = health.data?.reasons ?? EMPTY;

  // Names for the table and for "{Name}" in the reasons (broad funds carry their own).
  const nameIds = useMemo(() => {
    const ids = new Set<string>();
    for (const p of held ?? EMPTY) {
      if (!findBroadFund(funds.data, p.instrument_id, p.symbol)) ids.add(p.instrument_id);
    }
    for (const r of reasons) {
      if (r.instrumentId && !findBroadFund(funds.data, r.instrumentId, r.symbol)) {
        ids.add(r.instrumentId);
      }
    }
    return [...ids].sort();
  }, [held, reasons, funds.data]);
  const fetchedNames = useInstrumentNames(nameIds);
  // Practice: the paper engine's names fill in until the instrument lookups answer.
  const names = useMemo(
    () => (knownNames.size === 0 ? fetchedNames : new Map([...knownNames, ...fetchedNames])),
    [knownNames, fetchedNames],
  );

  const sectorIds = useMemo(
    () =>
      (held ?? EMPTY)
        .filter(
          (p) =>
            p.instrument_type === "COMMON_STOCK" &&
            !findBroadFund(funds.data, p.instrument_id, p.symbol),
        )
        .map((p) => p.instrument_id)
        .sort(),
    [held, funds.data],
  );
  const sectors = useSectors(sectorIds);

  const items: AttentionItem[] = useMemo(
    () =>
      reasons.map((reason) => {
        const fund = findBroadFund(funds.data, reason.instrumentId, reason.symbol);
        const name = fund?.name ?? (reason.instrumentId ? names.get(reason.instrumentId) : null);
        return { reason, sentence: phraseReason(reason, displayName(name, reason.symbol)) };
      }),
    [reasons, funds.data, names],
  );

  const accepted = plans.data?.accepted ?? null;
  const limitPct = accepted?.limits.positionLimitPct ?? DEFAULT_LIMIT_PCT;
  const rows = useMemo(
    () =>
      held === undefined
        ? undefined
        : buildHoldingRows({
            positions: held,
            equity,
            funds: funds.data,
            names,
            sectors,
            limitPct,
          }),
    [held, equity, funds.data, names, sectors, limitPct],
  );

  const healthError = health.isError ? toAppError(health.error) : null;
  const holdingsFailure = practice && paperAccount.isError ? paperAccount : holdingsQuery;
  const holdingsError = holdingsFailure.isError ? toAppError(holdingsFailure.error) : null;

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
        target={accepted?.targetMix ?? null}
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

      <HoldingsCard
        enabled={enabled || practice}
        rows={rows}
        isPending={
          practice ? paperAccount.isPending || paperPositions.isPending : positions.isPending
        }
        error={holdingsError}
        onRetry={() => {
          if (practice) void paperAccount.refetch();
          void holdingsQuery.refetch();
        }}
        updatedAt={holdingsQuery.dataUpdatedAt}
        intervalMs={practice ? PAPER_REFRESH_MS : intervalFor("portfolio", null)}
      />

      <FinishPlanCard
        plans={plans.data}
        isPending={plans.isPending}
        error={plans.isError ? toAppError(plans.error) : null}
        onRetry={() => void plans.refetch()}
      />
    </section>
  );
}
