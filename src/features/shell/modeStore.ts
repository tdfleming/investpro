// Guided/Pro mode and Practice/Real money in the UI (UI_SPEC §10.3, §10.11; IPC.md
// `commands/mode.rs`, `mode-changed`). Rust owns the state: the store (`modeState.ts`)
// only mirrors `mode_get` (on launch), the `ModeState` a mode command returns, and every
// `mode-changed`.
//
// Fails closed: until Rust has answered, SessionBootstrap shows "Starting InvestPro…"; if
// `mode_get` fails it shows an error with Retry, never the Pro shell. An unknown state
// counts as Guided. Rust enforces every rule itself (practice money can't reach the order
// endpoints at all), so the UI view is never the safety gate.
import { useEffect } from "react";
import { useNavigate } from "react-router-dom";
import { useTauriEvent } from "../../lib/events";
import { modeGet } from "../../lib/ipc";
import { useTicketStore } from "../orders/useTicketStore";
import { effectiveMode, homePath, useModeStore } from "./modeState";

export {
  effectiveMode,
  homePath,
  MODE_ERROR_MESSAGE,
  useGuidedPractice,
  useMode,
  useModeStore,
} from "./modeState";

/** Re-reads the state from Rust (e.g. after the Pro check changes `canTurnOnPro`). */
export async function refreshMode(): Promise<void> {
  const state = await modeGet();
  useModeStore.getState().setState(state);
}

/** Reads `mode_get` once (launch, Retry); a failure with no known state shows the error. */
function loadMode(isActive: () => boolean): void {
  // `.then` so a synchronous throw lands in the catch as well.
  void Promise.resolve()
    .then(() => modeGet())
    .then((state) => {
      if (isActive()) useModeStore.getState().setState(state);
    })
    .catch(() => {
      if (isActive()) useModeStore.getState().setError();
    });
}

/** Retry after `mode_get` failed (SessionBootstrap's error screen). */
export function retryMode(): void {
  useModeStore.getState().retry();
  loadMode(() => true);
}

/**
 * Mount once, inside the router (SessionBootstrap): reads `mode_get` on launch and applies
 * every `mode-changed` (IPC.md): drop order drafts, swap navigation, then route to the new
 * mode's home.
 */
export function useModeSync(): void {
  const navigate = useNavigate();

  useEffect(() => {
    let active = true;
    loadMode(() => active);
    return () => {
      active = false;
    };
  }, []);

  useTauriEvent("mode-changed", (next) => {
    // Rust dropped every preview token; drafts from the other mode don't carry over.
    useTicketStore.getState().reset();
    useModeStore.getState().setState(next);
    navigate(homePath(effectiveMode(next)), { replace: true });
  });
}
