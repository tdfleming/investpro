// Watchlist queries shared by the Watchlists page and the dashboard right rail
// (task P2-04). Watchlists live on ClearStreet; these only cache what the API returns.
import { useQuery } from "@tanstack/react-query";
import { getWatchlist, listWatchlists } from "../../lib/ipc";
import type { WatchlistItemEntry } from "../../lib/types";

export const watchlistsKey = ["watchlists"] as const;
export const watchlistKey = (id: string) => ["watchlist", id] as const;

export function watchlistPath(id: string): string {
  return `/watchlists/${encodeURIComponent(id)}`;
}

export function useWatchlists(enabled = true) {
  return useQuery({ queryKey: watchlistsKey, queryFn: listWatchlists, enabled });
}

export function useWatchlist(id: string | undefined, enabled = true) {
  return useQuery({
    queryKey: watchlistKey(id ?? ""),
    queryFn: () => getWatchlist(id ?? ""),
    enabled: enabled && id !== undefined && id !== "",
  });
}

/** Instrument UUIDs of the items that have one, for `useQuotes`. */
export function itemInstrumentIds(items: readonly WatchlistItemEntry[]): string[] {
  return items.flatMap((item) => (item.instrument ? [item.instrument.id] : []));
}
