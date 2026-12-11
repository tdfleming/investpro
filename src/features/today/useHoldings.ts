// What the user holds, for the money in use: the portfolio poller's positions (real) or the
// paper account (practice, N2-03). Shared by Today, Holdings and Discover. Reads only.
import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { balancesKey, positionsKey } from "../../lib/events";
import { getBalances, getPositions } from "../../lib/ipc";
import { toAppError, type AppError, type Position } from "../../lib/types";
import { PAPER_REFRESH_MS, usePaperAccount, usePaperPositions } from "../practice/queries";
import { useModeStore } from "../shell/modeStore";
import { intervalFor } from "../shell/pollerStatus";
import { useSessionStore } from "../shell/sessionStore";
import { buildHoldingRows, type HoldingsCardProps } from "./HoldingsCard";
import {
  findBroadFund,
  holdingRows,
  paperHoldingPositions,
  paperNames,
  useBroadFunds,
  useInstrumentNames,
  usePlanCurrent,
  useSectors,
} from "./queries";

/** Rust's default position limit without an accepted plan (IPC.md `plan_health`). */
export const DEFAULT_LIMIT_PCT = "10";
const EMPTY: never[] = [];

export type Holdings = {
  /** False without a connected account (real money). */
  enabled: boolean;
  /** Everything but cash; undefined while unknown. */
  held: Position[] | undefined;
  /** Portfolio value; undefined while unknown. */
  equity: string | undefined;
  /** Practice: a holding has no quote yet, so `equity` counts it at cost. */
  unpriced: boolean;
  knownNames: ReadonlyMap<string, string>;
  isPending: boolean;
  error: AppError | null;
  refetch: () => void;
  updatedAt: number;
  intervalMs: number;
};

export function useHoldings(): Holdings {
  const session = useSessionStore((s) => s.session);
  const connected = session?.state === "connected";
  const accountId = connected ? session.selectedAccountId : undefined;
  // Practice money reads the paper account, never the real account's holdings.
  const practice = useModeStore((s) => s.state?.money === "practice");
  const enabled = connected && accountId !== undefined && !practice;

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
  const knownNames = useMemo(
    () => paperNames(practice ? (paperPositions.data ?? EMPTY) : EMPTY),
    [practice, paperPositions.data],
  );
  const query = practice ? paperPositions : positions;
  const failure = practice && paperAccount.isError ? paperAccount : query;

  return {
    enabled: enabled || practice,
    held,
    equity: practice ? paperAccount.data?.equity : balances.data?.equity,
    unpriced: practice && (paperPositions.data ?? EMPTY).some((p) => p.marketValue === null),
    knownNames,
    isPending: practice ? paperAccount.isPending || paperPositions.isPending : positions.isPending,
    error: failure.isError ? toAppError(failure.error) : null,
    refetch: () => {
      if (practice) void paperAccount.refetch();
      void query.refetch();
    },
    updatedAt: query.dataUpdatedAt,
    intervalMs: practice ? PAPER_REFRESH_MS : intervalFor("portfolio", null),
  };
}

/**
 * Props for `HoldingsCard`, and the names behind them. `also`: other instruments whose names
 * the caller needs (the plan-health reasons).
 */
export function useHoldingsCard(
  holdings: Holdings,
  also: readonly { instrumentId?: string; symbol?: string }[] = EMPTY,
): { card: HoldingsCardProps; names: ReadonlyMap<string, string> } {
  const { held, equity, knownNames } = holdings;
  const funds = useBroadFunds().data;
  const accepted = usePlanCurrent().data?.accepted;

  const nameIds = useMemo(() => {
    const ids = new Set<string>();
    for (const p of held ?? EMPTY) {
      if (!findBroadFund(funds, p.instrument_id, p.symbol)) ids.add(p.instrument_id);
    }
    for (const r of also) {
      if (r.instrumentId && !findBroadFund(funds, r.instrumentId, r.symbol)) {
        ids.add(r.instrumentId);
      }
    }
    return [...ids].sort();
  }, [held, also, funds]);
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
            !findBroadFund(funds, p.instrument_id, p.symbol),
        )
        .map((p) => p.instrument_id)
        .sort(),
    [held, funds],
  );
  const sectors = useSectors(sectorIds);

  const limitPct = accepted?.limits.positionLimitPct ?? DEFAULT_LIMIT_PCT;
  const rows = useMemo(
    () => held && buildHoldingRows({ positions: held, equity, funds, names, sectors, limitPct }),
    [held, equity, funds, names, sectors, limitPct],
  );

  return {
    card: {
      enabled: holdings.enabled,
      rows,
      isPending: holdings.isPending,
      error: holdings.error,
      onRetry: holdings.refetch,
      updatedAt: holdings.updatedAt,
      intervalMs: holdings.intervalMs,
    },
    names,
  };
}
