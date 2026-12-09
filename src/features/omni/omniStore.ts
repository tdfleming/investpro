// Omni dock UI state (docs/UI_SPEC.md §5.8). Server data lives in the TanStack Query cache
// (see queries.ts); this is only what the dock shows.
import { create } from "zustand";

/** `chat`: threads and messages (or the not-entitled panel). `consent`: the consent screen. */
export type OmniView = "chat" | "consent";

type OmniStore = {
  open: boolean;
  view: OmniView;
  /** null = a new thread (created by the first send). */
  threadId: string | null;
  setOpen: (open: boolean) => void;
  toggle: () => void;
  showConsent: () => void;
  showChat: () => void;
  selectThread: (threadId: string | null) => void;
  reset: () => void;
};

const INITIAL = { open: false, view: "chat" as OmniView, threadId: null as string | null };

export const useOmniStore = create<OmniStore>((set) => ({
  ...INITIAL,
  setOpen: (open) => set({ open }),
  toggle: () => set((s) => ({ open: !s.open })),
  showConsent: () => set({ open: true, view: "consent" }),
  showChat: () => set({ view: "chat" }),
  selectThread: (threadId) => set({ threadId }),
  reset: () => set({ ...INITIAL }),
}));
