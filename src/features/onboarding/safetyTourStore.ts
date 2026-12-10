// Safety tour UI state (UI_SPEC §6.4). Whether the tour was ever finished lives in Settings
// (`safetyTourSeen`); this only tracks the open dialog and whether it was already closed in
// this run of the app (so a failed save can't make it pop up again until the next launch).
import { create } from "zustand";

type SafetyTourStore = {
  open: boolean;
  /** Closed (finished or skipped) at least once since the app started. */
  closedThisRun: boolean;
  show: () => void;
  close: () => void;
  reset: () => void;
};

export const useSafetyTourStore = create<SafetyTourStore>((set) => ({
  open: false,
  closedThisRun: false,
  show: () => set({ open: true }),
  close: () => set({ open: false, closedThisRun: true }),
  reset: () => set({ open: false, closedThisRun: false }),
}));
