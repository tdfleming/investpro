// A suggestion the user asked the coach for outside the chat: a search (Discover), an alert
// (the dock) or a rebalance (Holdings). Each is asked for by one press of a button: nothing
// here runs on mount, focus or retry, because every answer costs money. Kept in memory, so
// leaving the screen doesn't lose an answer that was paid for, and dropped whenever Rust
// drops its own (`onCoachCleared`). A suggestion never acts.
import type { QueryClient } from "@tanstack/react-query";
import { create } from "zustand";
import { announce } from "../../lib/announce";
import { toAppError, type AppError } from "../../lib/types";
import { onCoachCleared } from "./coachStore";
import { COACH_COPY } from "./copy";
import { refreshCoachStatus } from "./queries";

export type SuggestionState<P> = {
  asking: boolean;
  proposal: P | null;
  error: AppError | null;
};

export function createSuggestion<Args extends unknown[], P>(
  request: (...args: Args) => Promise<P>,
) {
  const EMPTY: SuggestionState<P> = { asking: false, proposal: null, error: null };
  const useStore = create<SuggestionState<P>>(() => EMPTY);
  // Bumped by every question and every clear: an older reply is dropped.
  let seq = 0;

  function clear(): void {
    seq += 1;
    useStore.setState(EMPTY);
  }
  onCoachCleared(clear);

  return {
    useStore,
    clear,
    /** Replaces the suggestion with an error (it expired in Rust). */
    fail: (error: AppError) => {
      seq += 1;
      useStore.setState({ ...EMPTY, error });
    },
    /** Asks once. Does nothing while an earlier question is still running. */
    ask: async (queryClient: QueryClient, ...args: Args): Promise<void> => {
      if (useStore.getState().asking) return;
      seq += 1;
      const mine = seq;
      useStore.setState({ ...EMPTY, asking: true });
      try {
        const proposal = await request(...args);
        if (mine !== seq) return;
        useStore.setState({ ...EMPTY, proposal });
        announce(COACH_COPY.answered);
      } catch (e) {
        if (mine !== seq) return;
        useStore.setState({ ...EMPTY, error: toAppError(e) });
      } finally {
        refreshCoachStatus(queryClient);
      }
    },
  };
}
