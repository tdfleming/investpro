// Screener queries (P5-01, P5-02). The catalog is cached by Rust for 24 h; the UI keeps it
// for the session too. Saved screeners live on ClearStreet.
import { useQuery } from "@tanstack/react-query";
import { getScreenerCatalog, listSavedScreeners } from "../../lib/ipc";

export const catalogKey = ["screener-catalog"] as const;
export const savedScreenersKey = ["saved-screeners"] as const;

export function screenerPath(id?: string): string {
  return id ? `/screeners/${encodeURIComponent(id)}` : "/screeners";
}

export function useScreenerCatalog() {
  return useQuery({ queryKey: catalogKey, queryFn: getScreenerCatalog, staleTime: Infinity });
}

export function useSavedScreeners() {
  return useQuery({ queryKey: savedScreenersKey, queryFn: listSavedScreeners });
}
