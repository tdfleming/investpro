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
  | { state: "uncertain"; error: AppError }
  /** Refused before anything was sent, while the user was elsewhere: shown on their return. */
  | { state: "refused"; error: AppError };

/** `money` is frozen when the review opens: a switch may never move these orders with it. */
export type Review = { proposalId: string; money: Money } & ProposalDrafts;

type RebalanceStore = {
  review: Review | null;
  send: Send | null;
  openReview: (review: Review) => void;
  closeReview: () => void;
  /** `shown`: the review was on screen to show `next` itself. */
  onSend: (next: SendState, shown?: boolean) => void;
  clearSend: () => void;
};

export const useRebalanceStore = create<RebalanceStore>((set) => ({
  review: null,
  send: null,
  openReview: (review) => set({ review, send: null }),
  closeReview: () => set({ review: null }),
  onSend: (next, shown = true) => {
    if (next.state === "not_sent") {
      // L4: the open review shows its own refusal; a review that was left keeps it.
      const kept = !shown && next.error ? { state: "refused" as const, error: next.error } : null;
      set({ send: kept });
      return;
    }
    // Sent, or maybe sent: the review closes and the results show what is known. Rust refuses
    // new drafts or a preview from this suggestion from now on ("These orders may already have
    // been sent…"), so the card is cleared too.
    set(next.state === "sending" ? { send: next } : { send: next, review: null });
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
