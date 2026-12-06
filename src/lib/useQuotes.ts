// Live quotes for the instruments a view has on screen (docs/TASKS.md P2-03, IPC.md
// `set_quote_subscriptions` + `market-data`).
import { useEffect, useMemo } from "react";
import { skipToken, useQueries } from "@tanstack/react-query";
import { snapshotKey } from "./events";
import { setQuoteSubscriptions } from "./ipc";
import type { MarketDataSnapshot } from "./types";

export type Quote = {
  instrumentId: string;
  /** Latest snapshot from the quote poller, or undefined until the first one arrives. */
  snapshot: MarketDataSnapshot | undefined;
  /** ISO time of the poll that produced `snapshot`. */
  updatedAt: string | undefined;
};

// Subscription calls go out strictly one after another, so a quick unmount/remount
// (React StrictMode, or navigating between two views) can't land out of order in Rust and
// leave an owner removed while it is still on screen.
let queue: Promise<void> = Promise.resolve();

function enqueue(owner: string, instrumentIds: string[]): void {
  queue = queue
    .then(() => setQuoteSubscriptions(owner, instrumentIds))
    .catch(() => {
      // Rust only rejects blank owners/ids, which this hook filters out. Nothing to show.
    });
}

/** Wait for queued subscription calls (tests only). */
export function flushQuoteSubscriptions(): Promise<void> {
  return queue;
}

// Ids never contain NUL, so joining on it gives a stable, reversible dependency key that
// survives a new array identity on every render.
const SEP = "\u0000";

/**
 * Subscribes `owner` (a stable key per view, e.g. `"instrument:<id>"`, `"watchlist:<id>"`,
 * `"ticket"`) to quotes for `instrumentIds` and returns the latest snapshots, in the same
 * order, from the `['snapshot', id]` query cache that `useMarketDataUpdates` fills.
 *
 * - Registers on mount and replaces the owner's ids whenever they change.
 * - Unregisters (empty list) on unmount or when `owner` changes.
 * - Pass instrument UUIDs: the cache is keyed by the snapshot's `instrument_id`.
 * - Use one owner per mounted view; two components sharing an owner overwrite each other.
 */
export function useQuotes(owner: string, instrumentIds: readonly string[]): Quote[] {
  const idsKey = instrumentIds.filter((id) => id.trim() !== "").join(SEP);
  const ids = useMemo(() => (idsKey === "" ? [] : idsKey.split(SEP)), [idsKey]);

  // Register / replace. Never sends [] on an id change, so there is no gap.
  useEffect(() => {
    if (owner.trim() === "") return;
    enqueue(owner, ids);
  }, [owner, ids]);

  // Unregister when the view goes away (or is renamed).
  useEffect(() => {
    if (owner.trim() === "") return;
    return () => enqueue(owner, []);
  }, [owner]);

  const results = useQueries({
    queries: ids.map((id) => ({
      queryKey: snapshotKey(id),
      // Never fetched here: only the quote poller's `market-data` event writes it.
      queryFn: skipToken,
      staleTime: Infinity,
    })),
  });

  return ids.map((id, i) => {
    const r = results[i];
    const snapshot = r?.data as MarketDataSnapshot | undefined;
    const at = r?.dataUpdatedAt;
    return {
      instrumentId: id,
      snapshot,
      updatedAt: snapshot && at ? new Date(at).toISOString() : undefined,
    };
  });
}

/** Single-instrument convenience over {@link useQuotes}. */
export function useQuote(owner: string, instrumentId: string): Quote {
  const [quote] = useQuotes(owner, [instrumentId]);
  return quote ?? { instrumentId, snapshot: undefined, updatedAt: undefined };
}
