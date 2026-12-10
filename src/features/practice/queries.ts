// TanStack Query hooks for the practice (paper) account (IPC.md `commands/paper.rs`).
// Every paper command is `blocked` while money is real, so callers enable these only in
// Guided practice. Nothing here can reach a ClearStreet order endpoint: the paper engine
// reads quotes only (SAFETY.md N-9). `paper-update` (Shell, `usePaperUpdates`) keeps the
// caches current; the interval re-reads pick up quote-driven value changes.
import { useQuery } from "@tanstack/react-query";
import { paperKeys } from "../../lib/events";
import { paperGetAccount, paperGetPositions, paperListFills, paperListOrders } from "../../lib/ipc";

/** The paper engine values holdings from the quote poller's cache; re-read this often. */
export const PAPER_REFRESH_MS = 30_000;

export function usePaperAccount(enabled = true) {
  return useQuery({
    queryKey: paperKeys.account,
    queryFn: paperGetAccount,
    enabled,
    refetchInterval: PAPER_REFRESH_MS,
  });
}

export function usePaperPositions(enabled = true) {
  return useQuery({
    queryKey: paperKeys.positions,
    queryFn: paperGetPositions,
    enabled,
    refetchInterval: PAPER_REFRESH_MS,
  });
}

export function usePaperOpenOrders(enabled = true) {
  return useQuery({
    queryKey: paperKeys.openOrders,
    queryFn: () => paperListOrders({ status: "open" }),
    enabled,
  });
}

/** Every order, newest first, at most 200 (Rust's cap): used for the TRADES count. */
export function usePaperAllOrders(enabled = true) {
  return useQuery({
    queryKey: paperKeys.allOrders,
    queryFn: () => paperListOrders({ status: "all" }),
    enabled,
  });
}

/** The first page (50, newest first) of practice fills. */
export function usePaperFills(enabled = true) {
  return useQuery({
    queryKey: paperKeys.fills,
    queryFn: () => paperListFills(),
    enabled,
  });
}
