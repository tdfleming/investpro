// TanStack Query hooks for the Today screen (UI_SPEC §10.3). All reads; nothing here can
// touch an order.
import { useQueries, useQuery } from "@tanstack/react-query";
import { planHealthKey } from "../../lib/events";
import { getInstrument, getResearch, guidedBroadFunds, planGet, planHealth } from "../../lib/ipc";
import type { BroadFund, PaperPosition, Position } from "../../lib/types";
import { instrumentKey } from "../market/InstrumentPage";
import { researchKey } from "../research/queries";
import { planCurrentKey } from "../plan/queries";

export { planCurrentKey };

export const broadFundsKey = ["guided", "broad-funds"] as const;

/**
 * `plan_health` reads balances and positions in Rust, and `plan-health` only arrives when
 * the status or reasons change, so the figures (the mix) are refreshed once a minute while
 * Today is open. Stale after three missed refreshes.
 */
export const PLAN_HEALTH_REFRESH_MS = 60_000;

export function usePlanHealth() {
  return useQuery({
    queryKey: planHealthKey,
    queryFn: planHealth,
    refetchInterval: PLAN_HEALTH_REFRESH_MS,
  });
}

export function usePlanCurrent() {
  return useQuery({ queryKey: planCurrentKey, queryFn: planGet });
}

/** How often the broad-fund list is re-read while some ids are still unresolved. */
export const BROAD_FUNDS_RETRY_MS = 5 * 60_000;

/**
 * The shipped broad-fund list. Static once every id resolved; while any `instrumentId` is
 * null (Rust couldn't finish the lookups yet, or the symbol is unknown) it is re-read every
 * 5 minutes, matching Rust's retry floor.
 */
export function useBroadFunds() {
  return useQuery({
    queryKey: broadFundsKey,
    queryFn: guidedBroadFunds,
    staleTime: Infinity,
    refetchInterval: (query) => broadFundsRefetchInterval(query.state.data),
  });
}

/** Re-read every 5 minutes while any id is null; never once all resolved. */
export function broadFundsRefetchInterval(funds: readonly BroadFund[] | undefined): number | false {
  return funds?.some((f) => f.instrumentId === null) ? BROAD_FUNDS_RETRY_MS : false;
}

/** Same rule as Rust's core bucket: exact symbol and resolved instrument id. */
export function findBroadFund(
  funds: readonly BroadFund[] | undefined,
  instrumentId: string | undefined,
  symbol: string | undefined,
): BroadFund | undefined {
  if (!funds || !instrumentId || !symbol) return undefined;
  return funds.find((f) => f.instrumentId === instrumentId && f.symbol === symbol);
}

const NAME_STALE_MS = 60 * 60_000;
const SECTOR_STALE_MS = 10 * 60_000;

/** Instrument names by id (shares the instrument page's cache). Missing = not known (yet). */
export function useInstrumentNames(instrumentIds: readonly string[]): Map<string, string> {
  const results = useQueries({
    queries: instrumentIds.map((id) => ({
      queryKey: instrumentKey(id),
      queryFn: () => getInstrument(id),
      staleTime: NAME_STALE_MS,
    })),
  });
  const names = new Map<string, string>();
  results.forEach((r, i) => {
    const name = r.data?.name?.trim();
    if (name) names.set(instrumentIds[i], name);
  });
  return names;
}

/** Sectors (fundamentals) by id, for single companies only. Missing = not known. */
export function useSectors(instrumentIds: readonly string[]): Map<string, string> {
  const results = useQueries({
    queries: instrumentIds.map((id) => ({
      queryKey: researchKey(id, "fundamentals"),
      queryFn: async () => (await getResearch(id, "fundamentals")).data,
      staleTime: SECTOR_STALE_MS,
    })),
  });
  const sectors = new Map<string, string>();
  results.forEach((r, i) => {
    const sector = r.data?.sector?.trim();
    if (sector) sectors.set(instrumentIds[i], sector);
  });
  return sectors;
}

/**
 * Practice holdings as `Position` rows for the holdings table (N2-03). The paper engine
 * holds long stocks and funds only, valued at its last quote; a holding without a quote
 * counts at cost, as in `PaperAccount.marketValue`. `instrument_type` is `COMMON_STOCK`,
 * the same as Rust's practice plan health (`paper::engine::practice_portfolio`).
 * `unrealized_pnl_pct` is already a percent, like the real API's.
 */
export function paperHoldingPositions(positions: readonly PaperPosition[]): Position[] {
  return positions.map((p) => ({
    account_id: 0,
    instrument_id: p.instrumentId,
    instrument_type: "COMMON_STOCK",
    symbol: p.symbol,
    position_type: "LONG",
    quantity: p.quantity,
    available_quantity: p.quantity,
    market_value: p.marketValue ?? p.costBasis,
    avg_price: p.avgPrice,
    cost_basis: p.costBasis,
    instrument_price: p.lastPrice,
    unrealized_pnl: p.unrealizedPnl,
    unrealized_pnl_pct: p.unrealizedPnlPct,
  }));
}

/** Names the paper engine already knows (its snapshot cache), skipping symbol fallbacks. */
export function paperNames(positions: readonly PaperPosition[]): Map<string, string> {
  const names = new Map<string, string>();
  for (const p of positions) {
    const name = p.name.trim();
    if (name && name !== p.symbol) names.set(p.instrumentId, name);
  }
  return names;
}

/** Positions shown as holdings: everything but cash rows. */
export function holdingRows(positions: readonly Position[]): Position[] {
  return positions.filter((p) => p.instrument_type !== "CASH");
}
