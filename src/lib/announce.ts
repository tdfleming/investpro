// The app's one polite live region (UI_SPEC §9): order status changes (and, later, alert
// fires) are announced through it. The Shell mounts <LiveRegion />; anything can call
// announce().
import { create } from "zustand";

type AnnounceStore = {
  message: string;
  /** Bumped on every announce so repeating the same text is still re-read. */
  seq: number;
  announce: (message: string) => void;
};

export const useAnnounceStore = create<AnnounceStore>((set) => ({
  message: "",
  seq: 0,
  announce: (message) => set((s) => ({ message, seq: s.seq + 1 })),
}));

/** Queues `message` for screen readers (polite). Empty strings are ignored. */
export function announce(message: string): void {
  if (message.trim() === "") return;
  useAnnounceStore.getState().announce(message);
}
