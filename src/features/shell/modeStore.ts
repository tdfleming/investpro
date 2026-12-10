// Guided/Pro mode and Practice/Real money in the UI (UI_SPEC §10.3, §10.11; IPC.md
// `commands/mode.rs`, `mode-changed`). Rust owns the state: the store only mirrors
// `mode_get` (on launch), the `ModeState` a mode command returns, and every `mode-changed`.
//
// Until Rust has answered (or when `mode_get` fails) the UI behaves exactly like Pro mode
// (0.1.2). Rust enforces every Guided rule itself, so the UI view is never the safety gate.
import { useEffect, useRef } from "react";
import { useNavigate } from "react-router-dom";
import { create } from "zustand";
import { useTauriEvent } from "../../lib/events";
import { modeGet } from "../../lib/ipc";
import type { Mode, ModeState } from "../../lib/types";

type ModeStatus = "loading" | "ready" | "error";

type ModeStore = {
  state: ModeState | null;
  status: ModeStatus;
  setState: (state: ModeState) => void;
  setError: () => void;
  reset: () => void;
};

export const useModeStore = create<ModeStore>((set) => ({
  state: null,
  status: "loading",
  setState: (state) => set({ state, status: "ready" }),
  setError: () => set({ status: "error" }),
  reset: () => set({ state: null, status: "loading" }),
}));

/** Guided only when Rust says so; anything else (unknown, failed read) is Pro. */
export function effectiveMode(state: ModeState | null): Mode {
  return state?.mode === "guided" ? "guided" : "pro";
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

/** Re-reads the state from Rust (e.g. after the Pro check changes `canTurnOnPro`). */
export async function refreshMode(): Promise<void> {
  const state = await modeGet();
  useModeStore.getState().setState(state);
}

/**
 * Mount once, inside the router (SessionBootstrap): reads `mode_get` on launch and applies
 * every `mode-changed` (IPC.md): swap navigation, then route to the new mode's home.
 */
export function useModeSync(): void {
  const navigate = useNavigate();
  const setState = useModeStore((s) => s.setState);
  const setError = useModeStore((s) => s.setError);
  // An event that arrives before the launch read wins over the (older) read.
  const heardEvent = useRef(false);

  useEffect(() => {
    let active = true;
    // `.then` so a synchronous throw lands in the catch as well.
    void Promise.resolve()
      .then(() => modeGet())
      .then((state) => {
        if (active && !heardEvent.current) setState(state);
      })
      .catch(() => {
        if (active && !heardEvent.current) setError();
      });
    return () => {
      active = false;
    };
  }, [setState, setError]);

  useTauriEvent("mode-changed", (next) => {
    // No Guided stores exist yet (N1-08+ reset theirs here).
    heardEvent.current = true;
    setState(next);
    navigate(homePath(effectiveMode(next)), { replace: true });
  });
}
