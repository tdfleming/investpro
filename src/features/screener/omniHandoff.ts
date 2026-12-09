// Omni OPEN_SCREENER hand-off (SAFETY.md §6): navigate to /screeners with the action's
// filters loaded but NOT run. The payload travels in the router's location state; the
// screener page maps it against the catalog (`loadScreener`) and shows what it ignored.
// No IPC here: opening a screener sends nothing.

export const SCREENERS_PATH = "/screeners";

export type OmniScreenerState = { omniScreener: unknown };

/** Location state for `navigate("/screeners", { state })`. */
export function omniScreenerState(action: unknown): OmniScreenerState {
  return { omniScreener: action };
}

/** The Omni payload carried by a location state, if any. */
export function readOmniScreener(state: unknown): { found: boolean; action: unknown } {
  if (typeof state === "object" && state !== null && "omniScreener" in state) {
    return { found: true, action: (state as OmniScreenerState).omniScreener };
  }
  return { found: false, action: undefined };
}
