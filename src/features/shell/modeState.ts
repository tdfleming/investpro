// The mode store itself (no IPC, no events), so it can be imported anywhere, including the
// shared test setup. `modeStore.ts` adds the Rust sync and re-exports everything here.
//
// Fails closed: an unknown state counts as Guided, and a failed `mode_get` is an error
// status (SessionBootstrap shows Retry), never Pro. Replies carry `epoch` (bumped by every
// committed change in Rust): a reply older than the state already shown is ignored.
import { create } from "zustand";
import type { Mode, ModeState } from "../../lib/types";

/** Shown instead of any screen when `mode_get` fails (SessionBootstrap, UI_SPEC §10.1). */
export const MODE_ERROR_MESSAGE = "Couldn't read your mode (Guided or Pro). Try again.";

type ModeStatus = "loading" | "ready" | "error";

type ModeStore = {
  state: ModeState | null;
  status: ModeStatus;
  /** Applies `state` unless it is older (lower `epoch`) than the one shown. */
  setState: (state: ModeState) => void;
  setError: () => void;
  /** Back to "loading" (Retry after an error). */
  retry: () => void;
  reset: () => void;
};

export const useModeStore = create<ModeStore>((set) => ({
  state: null,
  status: "loading",
  setState: (next) =>
    set((s) => (s.state && next.epoch < s.state.epoch ? {} : { state: next, status: "ready" })),
  // A read that fails after a state is known keeps that state.
  setError: () => set((s) => (s.state ? {} : { status: "error" })),
  retry: () => set((s) => (s.state ? {} : { status: "loading" })),
  reset: () => set({ state: null, status: "loading" }),
}));

/** Pro only when Rust says so; anything else (unknown, failed read) is Guided. */
export function effectiveMode(state: ModeState | null): Mode {
  return state?.mode === "pro" ? "pro" : "guided";
}

/** The default route of a mode: `/today` in Guided, `/portfolio` in Pro. */
export function homePath(mode: Mode): string {
  return mode === "guided" ? "/today" : "/portfolio";
}

export function useMode(): Mode {
  return useModeStore((s) => effectiveMode(s.state));
}

/** True only in Guided mode with practice money (Practice nav item and route). */
export function useGuidedPractice(): boolean {
  return useModeStore((s) => s.state?.mode === "guided" && s.state.money === "practice");
}
