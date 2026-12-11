// "Revisit why you bought it" answers, by instrument, in memory only. Each one costs money, so
// it is asked for only by the button; it is kept while the user moves around the app and
// dropped, with any reply still on its way, whenever the coach's memory is cleared (account,
// money, mode or session change, opt-out).
import type { QueryClient } from "@tanstack/react-query";
import { create } from "zustand";
import { coachThesisRevisit } from "../../lib/ipc";
import { toAppError, type AppError, type CoachAnswer } from "../../lib/types";
import { onCoachCleared } from "../coach/coachStore";
import { refreshCoachStatus } from "../coach/queries";

export type Revisit = { asking: boolean; answer: CoachAnswer | null; error: AppError | null };

type RevisitStore = {
  byInstrument: Record<string, Revisit>;
  /** Bumped on every clear; a reply for an older epoch is dropped. */
  epoch: number;
  set: (instrumentId: string, revisit: Revisit) => void;
  dismiss: (instrumentId: string) => void;
  clear: () => void;
};

export const useRevisitStore = create<RevisitStore>((set) => ({
  byInstrument: {},
  epoch: 0,
  set: (instrumentId, revisit) =>
    set((s) => ({ byInstrument: { ...s.byInstrument, [instrumentId]: revisit } })),
  dismiss: (instrumentId) =>
    set((s) => {
      const rest = { ...s.byInstrument };
      delete rest[instrumentId];
      return { byInstrument: rest };
    }),
  clear: () => set((s) => ({ byInstrument: {}, epoch: s.epoch + 1 })),
}));

onCoachCleared(() => useRevisitStore.getState().clear());

/** The button. Does nothing while this instrument's answer is on its way. */
export async function askRevisit(queryClient: QueryClient, instrumentId: string): Promise<void> {
  const store = useRevisitStore.getState();
  if (store.byInstrument[instrumentId]?.asking) return;
  const { epoch } = store;
  store.set(instrumentId, { asking: true, answer: null, error: null });
  let done: Revisit;
  try {
    done = { asking: false, answer: await coachThesisRevisit(instrumentId), error: null };
  } catch (e) {
    done = { asking: false, answer: null, error: toAppError(e) };
  }
  refreshCoachStatus(queryClient);
  if (useRevisitStore.getState().epoch === epoch)
    useRevisitStore.getState().set(instrumentId, done);
}
