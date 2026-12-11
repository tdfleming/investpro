// Reads for the Guided trade flow (UI_SPEC §10.6). `guided_plan_order` sends and previews
// nothing (IPC.md); the holdings and journal reads are GETs / local reads. Nothing here can
// place an order: that only happens in ReviewStep through the gated commands.
import { keepPreviousData, useQuery } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { useTauriEvent, type MarketStatusEvent } from "../../lib/events";
import { positionsKey } from "../../lib/events";
import { getMarketStatus, getPositions, guidedPlanOrder, journalList } from "../../lib/ipc";
import type { GuidedOrderPlan, GuidedOrderRequest, Money, TradeReason } from "../../lib/types";
import { detailToStatusEvent } from "../shell/MarketStatus";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";
import { usePaperPositions } from "../practice/queries";
import { useInstrumentNames } from "../today/queries";
import type { TradeInstrument } from "./tradeSchema";

/**
 * `guided_plan_order` runs this long after the last change (UI_SPEC §10.6 says 300 ms;
 * N3-05 uses ≥ 500 ms because each call reads balances, positions, orders and a snapshot).
 */
export const PLAN_DEBOUNCE_MS = 500;
/** Rust keeps a plan for 10 minutes; re-plan well before that. */
const PLAN_STALE_MS = 5 * 60_000;

export const guidedPlanKeyRoot = ["guided", "plan"] as const;

/** Debounces `value` by `ms` (the latest value wins). */
export function useDebounced<T>(value: T, ms: number): T {
  const [debounced, setDebounced] = useState(value);
  useEffect(() => {
    const t = setTimeout(() => setDebounced(value), ms);
    return () => clearTimeout(t);
  }, [value, ms]);
  return debounced;
}

export type PlanState = {
  /** The plan for exactly the current answers, or undefined while it is being computed. */
  plan: GuidedOrderPlan | undefined;
  /** The last plan shown (may be for slightly older answers), for a steady gauge. */
  shown: GuidedOrderPlan | undefined;
  pending: boolean;
  error: unknown;
  refetch: () => void;
};

/**
 * The Guided order plan for `req`, re-run `PLAN_DEBOUNCE_MS` after the last change. The
 * key includes the money and the mode epoch, so a mode change never reuses an old plan.
 */
export function useGuidedPlan(req: GuidedOrderRequest | null): PlanState {
  const money = useModeStore((s) => s.state?.money);
  const epoch = useModeStore((s) => s.state?.epoch);
  const key = req ? JSON.stringify(req) : "";
  const debouncedKey = useDebounced(key, PLAN_DEBOUNCE_MS);
  const query = useQuery({
    queryKey: [...guidedPlanKeyRoot, money, epoch, debouncedKey],
    queryFn: () => guidedPlanOrder(JSON.parse(debouncedKey) as GuidedOrderRequest),
    enabled: debouncedKey !== "" && money !== undefined,
    staleTime: PLAN_STALE_MS,
    gcTime: PLAN_STALE_MS,
    placeholderData: keepPreviousData,
  });
  const current = key !== "" && key === debouncedKey && !query.isPlaceholderData;
  return {
    plan: current && query.isSuccess ? query.data : undefined,
    shown: key === "" ? undefined : query.data,
    pending: key !== "" && (!current || query.isFetching),
    error: current && query.isError ? query.error : null,
    refetch: () => void query.refetch(),
  };
}

export type OwnedHolding = TradeInstrument & { quantity: string };

/**
 * What the user can sell in Guided mode: long stock/fund holdings of the current money's
 * account (real positions or the practice account). `undefined` while loading.
 */
export function useOwnedHoldings(enabled: boolean): {
  items: OwnedHolding[] | undefined;
  error: unknown;
} {
  const practice = useModeStore((s) => s.state?.money === "practice");
  const session = useSessionStore((s) => s.session);
  const accountId = session?.state === "connected" ? session.selectedAccountId : undefined;
  const real = useQuery({
    queryKey: positionsKey(accountId),
    queryFn: getPositions,
    enabled: enabled && !practice && accountId !== undefined,
  });
  const paper = usePaperPositions(enabled && practice);
  const realRows = (real.data ?? []).filter(
    (p) => p.instrument_type === "COMMON_STOCK" && p.position_type === "LONG",
  );
  const names = useInstrumentNames(practice ? [] : realRows.map((p) => p.instrument_id));
  if (practice) {
    return {
      items: paper.data?.map((p) => ({
        id: p.instrumentId,
        symbol: p.symbol,
        name: p.name,
        quantity: p.quantity,
      })),
      error: paper.error,
    };
  }
  return {
    items: real.data
      ? realRows.map((p) => ({
          id: p.instrument_id,
          symbol: p.symbol,
          name: names.get(p.instrument_id) ?? "",
          quantity: p.quantity,
        }))
      : undefined,
    error: real.error,
  };
}

export const journalKeyRoot = ["journal"] as const;

/** The reasons of earlier Guided buys of this instrument (step 2 for a sell). */
export function useBuyReasons(instrumentId: string | undefined, money: Money | undefined) {
  const query = useQuery({
    queryKey: [...journalKeyRoot, "buy-reasons", instrumentId, money],
    queryFn: () => journalList({ instrumentId, money }),
    enabled: instrumentId !== undefined && money !== undefined,
  });
  const reasons: TradeReason[] = [];
  for (const e of query.data?.items ?? []) {
    if (e.kind === "trade" && e.side === "BUY" && e.reason && !reasons.includes(e.reason)) {
      reasons.push(e.reason);
    }
  }
  return reasons;
}

/** True while the regular session is open (`market-status`, else `get_market_status`). */
export function useRegularHours(): boolean {
  const session = useSessionStore((s) => s.session);
  const [live, setLive] = useState<MarketStatusEvent | null>(null);
  useTauriEvent("market-status", setLive);
  const query = useQuery({
    queryKey: ["market-status"],
    queryFn: getMarketStatus,
    enabled: session?.state === "connected",
  });
  const status = live ?? (query.data ? detailToStatusEvent(query.data) : null);
  return status?.isOpen === true && status.session === "regular";
}
