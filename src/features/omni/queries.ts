// Omni server data in the TanStack Query cache (IPC.md `commands/omni.rs`).
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useTauriEvent } from "../../lib/events";
import {
  omniAgreements,
  omniEnable,
  omniEntitlementStatus,
  omniGetMessages,
  omniListThreads,
  omniOptOut,
  omniSend,
} from "../../lib/ipc";
import { toAppError, type OmniMessage } from "../../lib/types";
import { useSelectedAccountId } from "../orders/useOrderData";
import { useOmniStore } from "./omniStore";
import { applyOmniResponse, attachSend, failSend, pendingTurn, type OmniTurn } from "./turns";

export const omniEntitlementKey = (accountId: number | undefined) =>
  ["omni", "entitlement", accountId] as const;
export const omniAgreementsKey = ["omni", "agreements"] as const;
export const omniThreadsKey = ["omni", "threads"] as const;
export const omniMessagesKey = (threadId: string) => ["omni", "messages", threadId] as const;
/** Live turns from `omni-response` events (all threads). */
export const omniTurnsKey = ["omni", "turns"] as const;

export function useOmniEntitlement(enabled = true) {
  const accountId = useSelectedAccountId();
  return useQuery({
    queryKey: omniEntitlementKey(accountId),
    queryFn: omniEntitlementStatus,
    enabled: enabled && accountId !== undefined,
    staleTime: 60_000,
  });
}

export function useOmniAgreements() {
  return useQuery({ queryKey: omniAgreementsKey, queryFn: omniAgreements, staleTime: Infinity });
}

export function useOmniThreads(enabled: boolean) {
  return useQuery({ queryKey: omniThreadsKey, queryFn: omniListThreads, enabled });
}

/**
 * History of one thread. Fetched once per thread (staleTime Infinity): turns sent in this
 * session are shown from the live-turn cache, so a refetch would only duplicate them.
 */
export function useOmniMessages(threadId: string | null) {
  return useQuery({
    queryKey: omniMessagesKey(threadId ?? ""),
    queryFn: () => omniGetMessages(threadId ?? ""),
    enabled: threadId !== null,
    staleTime: Infinity,
  });
}

function readTurns(qc: QueryClient): OmniTurn[] {
  return qc.getQueryData<OmniTurn[]>(omniTurnsKey) ?? [];
}

export function useOmniTurns() {
  return useQuery({
    queryKey: omniTurnsKey,
    queryFn: () => Promise.resolve<OmniTurn[]>([]),
    initialData: [] as OmniTurn[],
    staleTime: Infinity,
    gcTime: Infinity,
  });
}

/** Mount once (in the Shell): every `omni-response` updates the live-turn cache. */
export function useOmniResponses(): void {
  const queryClient = useQueryClient();
  useTauriEvent("omni-response", (payload) => {
    queryClient.setQueryData<OmniTurn[]>(
      omniTurnsKey,
      applyOmniResponse(readTurns(queryClient), payload),
    );
  });
}

/** Sends a message (new thread when none is selected). Rust starts the Omni poller. */
export function useSendOmniMessage() {
  const queryClient = useQueryClient();
  const selectThread = useOmniStore((s) => s.selectThread);
  return async (text: string, threadId: string | null): Promise<void> => {
    const turn = pendingTurn(text, threadId);
    queryClient.setQueryData<OmniTurn[]>(omniTurnsKey, [...readTurns(queryClient), turn]);
    try {
      const sent = await omniSend(text, threadId ?? undefined);
      queryClient.setQueryData<OmniTurn[]>(
        omniTurnsKey,
        attachSend(readTurns(queryClient), turn.turnId, sent),
      );
      if (threadId === null) {
        // A brand-new thread: its history is exactly the live turn, so don't fetch it.
        queryClient.setQueryData<OmniMessage[]>(omniMessagesKey(sent.threadId), []);
        void queryClient.invalidateQueries({ queryKey: omniThreadsKey });
        // Only follow the new thread if the user is still on "New thread".
        if (useOmniStore.getState().threadId === null) selectThread(sent.threadId);
      }
    } catch (e) {
      queryClient.setQueryData<OmniTurn[]>(
        omniTurnsKey,
        failSend(readTurns(queryClient), turn.turnId, toAppError(e)),
      );
    }
  };
}

/** "Enable" on the consent screen: `omni_enable` with the agreement keys shown. */
export function useEnableOmni() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (agreementKeys: string[]) => omniEnable(agreementKeys),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["omni", "entitlement"] }),
  });
}

/** Settings "Turn off Omni access": `omni_opt_out`. */
export function useOptOutOmni() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: () => omniOptOut(),
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["omni", "entitlement"] }),
  });
}
