// Alert rule queries and the `alert-fired` listener (IPC.md `commands/alerts.rs`,
// `alert-fired`). Rules live in the local database; the engine runs in Rust.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { create } from "zustand";
import { announce } from "../../lib/announce";
import { useTauriEvent } from "../../lib/events";
import { deleteAlert, listAlerts, saveAlert } from "../../lib/ipc";
import type { AlertRuleInput } from "../../lib/types";

export const alertsKey = ["alerts"] as const;

/** How often the open Alerts screen re-reads the rules (a local read; picks up the
 * "Can't get quotes" flag from the quote poller). */
export const ALERTS_REFRESH_MS = 30_000;

export function useAlerts() {
  return useQuery({ queryKey: alertsKey, queryFn: listAlerts, refetchInterval: ALERTS_REFRESH_MS });
}

export function useSaveAlert() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (input: AlertRuleInput) => saveAlert(input),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: alertsKey }),
  });
}

export function useDeleteAlert() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (id: string) => deleteAlert(id),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: alertsKey }),
  });
}

/** How long a fired rule's row stays highlighted. */
export const HIGHLIGHT_MS = 10_000;

type HighlightStore = {
  /** Alert id → token of its latest fire. */
  fired: Record<string, number>;
  next: number;
  mark: (id: string) => number;
  clear: (id: string, token: number) => void;
};

export const useAlertHighlights = create<HighlightStore>((set, get) => ({
  fired: {},
  next: 1,
  mark: (id) => {
    const token = get().next;
    set((s) => ({ fired: { ...s.fired, [id]: token }, next: s.next + 1 }));
    return token;
  },
  // Only the latest fire's timer clears the highlight.
  clear: (id, token) =>
    set((s) => {
      if (s.fired[id] !== token) return s;
      const fired = { ...s.fired };
      delete fired[id];
      return { fired };
    }),
}));

/**
 * Mount once (in the Shell): on `alert-fired`, announce the message in the polite live
 * region, highlight the rule's row for a while and refetch the rules (last fired, a
 * `once` rule now off). The OS notification is sent by Rust.
 */
export function useAlertFired(): void {
  const queryClient = useQueryClient();
  useTauriEvent("alert-fired", (event) => {
    announce(event.message);
    const { mark, clear } = useAlertHighlights.getState();
    const token = mark(event.alertId);
    setTimeout(() => clear(event.alertId, token), HIGHLIGHT_MS);
    void queryClient.invalidateQueries({ queryKey: alertsKey });
  });
}
