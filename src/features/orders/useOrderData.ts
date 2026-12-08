// Order list data (docs/TASKS.md P3-08). The orders poller's `order-update` event feeds
// the per-account query cache; the queries below only fetch when the cache is empty (first
// open before the first event), so the event stays the source of truth.
import {
  useInfiniteQuery,
  useQuery,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";
import { announce } from "../../lib/announce";
import {
  allOrdersKey,
  fillsTodayKey,
  openOrdersKey,
  unknownOrdersKey,
  useTauriEvent,
} from "../../lib/events";
import { getExecutions, listOrders } from "../../lib/ipc";
import type { Execution, Order, OrderUpdate, UnknownOrderStatus } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";
import { isNewYorkToday, statusChangeMessages } from "./orderFormat";

/** The selected account, or undefined when not connected. */
export function useSelectedAccountId(): number | undefined {
  return useSessionStore((s) =>
    s.session?.state === "connected" ? s.session.selectedAccountId : undefined,
  );
}

/**
 * Mount once (in the Shell): writes every `order-update` into the `['orders','open',id]`,
 * `['executions','today',id]` and `['orders','unknown',id]` caches, announces status
 * changes in the live region, and refreshes "All orders" when the open set changed.
 */
export function useOrderUpdates(): void {
  const queryClient = useQueryClient();
  useTauriEvent("order-update", (payload) => {
    void applyOrderUpdate(queryClient, payload);
  });
}

async function applyOrderUpdate(queryClient: QueryClient, payload: OrderUpdate): Promise<void> {
  const id = payload.accountId;
  // A fallback fetch still in flight would land after this event and overwrite newer
  // data with older; cancel it first (the event is the source of truth).
  await Promise.all([
    queryClient.cancelQueries({ queryKey: openOrdersKey(id) }),
    queryClient.cancelQueries({ queryKey: fillsTodayKey(id) }),
    queryClient.cancelQueries({ queryKey: unknownOrdersKey(id) }),
  ]);
  const prev = queryClient.getQueryData<Order[]>(openOrdersKey(id));
  const messages = statusChangeMessages(prev, payload.open, payload.recentExecutions);
  queryClient.setQueryData(openOrdersKey(id), payload.open);
  queryClient.setQueryData(fillsTodayKey(id), payload.recentExecutions);
  queryClient.setQueryData(unknownOrdersKey(id), payload.unknown);
  if (messages.length > 0) {
    announce(messages.join(" "));
    void queryClient.invalidateQueries({ queryKey: allOrdersKey(id) });
  }
}

/**
 * Open orders of the selected account (event-fed; `list_orders` open as a fallback). The
 * fallback drops `list_orders`' local UNKNOWN rows: unknown outcomes come from
 * `order-update.unknown` (with their checking / not found state), and they must never be
 * counted by Cancel all or get Replace / Cancel buttons.
 */
export function useOpenOrders(accountId: number | undefined) {
  return useQuery({
    queryKey: openOrdersKey(accountId),
    queryFn: async (): Promise<Order[]> =>
      (await listOrders({ status: "open" })).items.filter((o) => o.status !== "UNKNOWN"),
    enabled: accountId !== undefined,
    staleTime: Infinity,
  });
}

/** Today's fills (event-fed; first page of `get_executions` filtered to today as fallback). */
export function useFillsToday(accountId: number | undefined) {
  return useQuery({
    queryKey: fillsTodayKey(accountId),
    queryFn: async (): Promise<Execution[]> => {
      const page = await getExecutions();
      const now = new Date();
      return page.items.filter((e) => isNewYorkToday(e.transaction_time, now));
    },
    enabled: accountId !== undefined,
    staleTime: Infinity,
  });
}

/** Unknown-outcome rows (event-only; empty until the first `order-update`). */
export function useUnknownOrders(accountId: number | undefined) {
  return useQuery({
    queryKey: unknownOrdersKey(accountId),
    queryFn: (): Promise<UnknownOrderStatus[]> => Promise.resolve([]),
    enabled: accountId !== undefined,
    staleTime: Infinity,
  });
}

/** "All orders", paged with `list_orders` (`status: 'all'`). */
export function useAllOrders(accountId: number | undefined, enabled: boolean) {
  return useInfiniteQuery({
    queryKey: allOrdersKey(accountId),
    queryFn: ({ pageParam }) => listOrders({ status: "all", pageToken: pageParam }),
    initialPageParam: undefined as string | undefined,
    getNextPageParam: (last) => last.nextPageToken,
    enabled: enabled && accountId !== undefined,
  });
}
