// TanStack Query hooks for research (P6-01) and news (P6-02). Research is per instrument
// (not per account), keyed by the instrument UUID.
import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { getNews, getResearch } from "../../lib/ipc";
import type { StatementKind } from "../../lib/types";

/** Research changes slowly (quarterly filings, daily consensus). */
const RESEARCH_STALE_MS = 10 * 60_000;
const NEWS_STALE_MS = 2 * 60_000;

export const researchKey = (instrumentId: string, kind: string) =>
  ["research", instrumentId, kind] as const;

/** Sorted so the same set of instruments shares one cache entry. */
export const newsKey = (instrumentIds: readonly string[]) =>
  ["news", [...instrumentIds].sort().join(",")] as const;

export function useFundamentals(instrumentId: string) {
  return useQuery({
    queryKey: researchKey(instrumentId, "fundamentals"),
    queryFn: async () => (await getResearch(instrumentId, "fundamentals")).data,
    staleTime: RESEARCH_STALE_MS,
  });
}

export function useAnalysts(instrumentId: string) {
  return useQuery({
    queryKey: researchKey(instrumentId, "analysts"),
    queryFn: async () => (await getResearch(instrumentId, "analysts")).data,
    staleTime: RESEARCH_STALE_MS,
  });
}

export function useEvents(instrumentId: string) {
  return useQuery({
    queryKey: researchKey(instrumentId, "events"),
    queryFn: async () => (await getResearch(instrumentId, "events")).data,
    staleTime: RESEARCH_STALE_MS,
  });
}

/** Statement periods, 8 per page, newest first; `fetchNextPage` loads older periods. */
export function useStatements(instrumentId: string, kind: StatementKind) {
  return useInfiniteQuery({
    queryKey: researchKey(instrumentId, kind),
    queryFn: async ({ pageParam }) => (await getResearch(instrumentId, kind, pageParam)).data,
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.nextPageToken,
    staleTime: RESEARCH_STALE_MS,
  });
}

/** Earnings call transcripts, one per page, newest first. */
export function useTranscripts(instrumentId: string) {
  return useInfiniteQuery({
    queryKey: researchKey(instrumentId, "transcripts"),
    queryFn: async ({ pageParam }) =>
      (await getResearch(instrumentId, "transcripts", pageParam)).data,
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.nextPageToken,
    staleTime: RESEARCH_STALE_MS,
  });
}

/** News, 20 per page, for the given instruments (all news when empty). */
export function useNews(instrumentIds: readonly string[]) {
  return useInfiniteQuery({
    queryKey: newsKey(instrumentIds),
    queryFn: ({ pageParam }) =>
      getNews(
        pageParam
          ? { instrumentIds: [...instrumentIds], pageToken: pageParam }
          : { instrumentIds: [...instrumentIds] },
      ),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.nextPageToken,
    staleTime: NEWS_STALE_MS,
  });
}
