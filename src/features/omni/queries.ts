// Omni server data in the TanStack Query cache (IPC.md `commands/omni.rs`).
//
// Everything Omni shows is scoped to the selected account: threads, messages, live turns
// and drafts are keyed by account id, `omni-response` events for another account are
// dropped, and `resetOmniState` clears it all on an account switch and on every
// `session-changed` (Rust clears its polls and stored answers at the same moments).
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
import { toAppError, type OmniMessage, type ShownAgreement } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";
import { useSelectedAccountId } from "../orders/useOrderData";
import { useOmniStore } from "./omniStore";
import { applyOmniResponse, attachSend, failSend, pendingTurn, type OmniTurn } from "./turns";

export const omniEntitlementKey = (accountId: number | undefined) =>
  ["omni", "entitlement", accountId] as const;
export const omniAgreementsKey = ["omni", "agreements"] as const;
export const omniThreadsKey = (accountId: number | undefined) =>
  ["omni", "threads", accountId] as const;
export const omniMessagesKey = (accountId: number | undefined, threadId: string) =>
  ["omni", "messages", accountId, threadId] as const;
/** Live turns from `omni-response` events (all threads of one account). */
export const omniTurnsKey = (accountId: number | undefined) =>
  ["omni", "turns", accountId] as const;

/** The selected account right now (outside React). */
export function selectedAccountNow(): number | undefined {
  const s = useSessionStore.getState().session;
  return s?.state === "connected" ? s.selectedAccountId : undefined;
}

/**
 * Account switch or `session-changed`: forget every Omni thing on screen (dock state and
 * every `["omni", …]` query), so nothing from the previous account or session can be
 * shown or acted on.
 */
export function resetOmniState(queryClient: QueryClient): void {
  useOmniStore.getState().reset();
  queryClient.removeQueries({ queryKey: ["omni"] });
}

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
  const accountId = useSelectedAccountId();
  return useQuery({
    queryKey: omniThreadsKey(accountId),
    queryFn: omniListThreads,
    enabled: enabled && accountId !== undefined,
  });
}

/**
 * History of one thread. Fetched once per thread (staleTime Infinity): turns sent in this
 * session are shown from the live-turn cache, so a refetch would only duplicate them.
 */
export function useOmniMessages(threadId: string | null) {
  const accountId = useSelectedAccountId();
  return useQuery({
    queryKey: omniMessagesKey(accountId, threadId ?? ""),
    queryFn: () => omniGetMessages(threadId ?? ""),
    enabled: threadId !== null && accountId !== undefined,
    staleTime: Infinity,
  });
}

function readTurns(qc: QueryClient, accountId: number): OmniTurn[] {
  return qc.getQueryData<OmniTurn[]>(omniTurnsKey(accountId)) ?? [];
}

export function useOmniTurns() {
  const accountId = useSelectedAccountId();
  return useQuery({
    queryKey: omniTurnsKey(accountId),
    queryFn: () => Promise.resolve<OmniTurn[]>([]),
    initialData: [] as OmniTurn[],
    staleTime: Infinity,
    gcTime: Infinity,
  });
}

/**
 * Mount once (in the Shell): every `omni-response` for the selected account updates its
 * live-turn cache. Events for another account (a poll that was in flight during a switch)
 * are dropped.
 */
export function useOmniResponses(): void {
  const queryClient = useQueryClient();
  useTauriEvent("omni-response", (payload) => {
    const accountId = selectedAccountNow();
    if (accountId === undefined || payload.accountId !== accountId) return;
    queryClient.setQueryData<OmniTurn[]>(
      omniTurnsKey(accountId),
      applyOmniResponse(readTurns(queryClient, accountId), payload, accountId),
    );
  });
}

/** Sends a message (new thread when none is selected). Rust starts the Omni poller. */
export function useSendOmniMessage() {
  const queryClient = useQueryClient();
  const selectThread = useOmniStore((s) => s.selectThread);
  return async (text: string, threadId: string | null): Promise<void> => {
    const accountId = selectedAccountNow();
    if (accountId === undefined) return;
    const turn = pendingTurn(text, threadId, accountId);
    const key = omniTurnsKey(accountId);
    queryClient.setQueryData<OmniTurn[]>(key, [...readTurns(queryClient, accountId), turn]);
    // The account changed (or the session reset Omni) while sending: drop the result.
    const stillHere = () =>
      selectedAccountNow() === accountId &&
      readTurns(queryClient, accountId).some((t) => t.turnId === turn.turnId);
    try {
      const sent = await omniSend(accountId, text, threadId ?? undefined);
      if (!stillHere()) return;
      queryClient.setQueryData<OmniTurn[]>(
        key,
        attachSend(readTurns(queryClient, accountId), turn.turnId, sent),
      );
      if (threadId === null) {
        // A brand-new thread: its history is exactly the live turn, so don't fetch it.
        queryClient.setQueryData<OmniMessage[]>(omniMessagesKey(accountId, sent.threadId), []);
        void queryClient.invalidateQueries({ queryKey: omniThreadsKey(accountId) });
        // Only follow the new thread if the user is still on "New thread".
        if (useOmniStore.getState().threadId === null) selectThread(sent.threadId);
      }
    } catch (e) {
      if (!stillHere()) return;
      queryClient.setQueryData<OmniTurn[]>(
        key,
        failSend(readTurns(queryClient, accountId), turn.turnId, toAppError(e)),
      );
    }
  };
}

/**
 * "Enable" on the consent screen: `omni_enable` with exactly the agreements shown. When
 * Rust refuses because an agreement changed, the agreements are fetched again so the
 * screen shows the new text before the user can accept it.
 */
export function useEnableOmni() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (agreements: ShownAgreement[]) => {
      const accountId = selectedAccountNow();
      if (accountId === undefined) {
        return Promise.reject(new Error("Connect your ClearStreet account first."));
      }
      return omniEnable(accountId, agreements);
    },
    onSuccess: () => queryClient.invalidateQueries({ queryKey: ["omni", "entitlement"] }),
    onError: (e) => {
      if (toAppError(e).kind === "validation") {
        void queryClient.invalidateQueries({ queryKey: omniAgreementsKey });
      }
    },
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
