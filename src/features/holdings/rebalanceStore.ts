// The rebalance in memory (docs/UI_SPEC.md §10.9): the coach's suggestion, the open review and
// what happened to the orders. It lives outside the page so that leaving the page while orders
// are on their way loses neither the result nor the fact that they may have been sent.
import { create } from "zustand";
import { coachRebalance } from "../../lib/ipc";
import type { AppError, Money, PreviewResult, ProposalDrafts } from "../../lib/types";
import { onCoachCleared } from "../coach/coachStore";
import { createSuggestion } from "../coach/suggestion";
import type { Outcome, SendState } from "../trade/useOrderReview";

export const rebalanceSuggestion = createSuggestion(() => coachRebalance());

export type Send =
  | { state: "sending" }
  | { state: "sent"; outcome: Outcome; preview: PreviewResult }
  | { state: "uncertain"; error: AppError };

/** `money` is frozen when the review opens: a switch may never move these orders with it. */
export type Review = { proposalId: string; money: Money } & ProposalDrafts;

type RebalanceStore = {
  review: Review | null;
  send: Send | null;
  openReview: (review: Review) => void;
  closeReview: () => void;
  onSend: (next: SendState) => void;
  clearSend: () => void;
};

export const useRebalanceStore = create<RebalanceStore>((set) => ({
  review: null,
  send: null,
  openReview: (review) => set({ review, send: null }),
  closeReview: () => set({ review: null }),
  onSend: (next) => {
    if (next.state === "not_sent") {
      set({ send: null });
      return;
    }
    set(next.state === "sent" ? { send: next, review: null } : { send: next });
    // Sent, or maybe sent: the same suggestion can't be turned into orders again.
    if (next.state !== "sending") rebalanceSuggestion.clear();
  },
  clearSend: () => set({ send: null }),
}));

// Mode, money, account or session change: nothing carries over, except orders on their way,
// whose result must still reach the user.
onCoachCleared(() =>
  useRebalanceStore.setState((s) => ({
    review: null,
    send: s.send?.state === "sending" ? s.send : null,
  })),
);
