// What Discover shows below the ideas. In memory, so "Back" from a company page finds the
// same list; dropped with the coach's suggestions, since a list may come from one.
import { create } from "zustand";
import { coachNlScreener } from "../../lib/ipc";
import type { ScreenerSort } from "../../lib/types";
import { onCoachCleared } from "../coach/coachStore";
import { createSuggestion } from "../coach/suggestion";
import type { PlainFilter } from "./ideas";

export const searchSuggestion = createSuggestion((text: string) => coachNlScreener(text));

export type Shown =
  | { kind: "funds" }
  | { kind: "search"; title: string; filters: PlainFilter[]; sorts: ScreenerSort[] };

/** `seq` changes on every press, so the results take focus again. */
type DiscoverStore = { shown: Shown | null; seq: number; show: (shown: Shown) => void };

export const useDiscoverStore = create<DiscoverStore>((set) => ({
  shown: null,
  seq: 0,
  show: (shown) => set((s) => ({ shown, seq: s.seq + 1 })),
}));

onCoachCleared(() => useDiscoverStore.setState({ shown: null }));
