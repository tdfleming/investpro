// Shared `ModeState` fixtures for tests (IPC.md `ModeState`).
import type { ModeState } from "../lib/types";

/** Pro mode as Rust reports it: the default every test starts from (src/test/setup.ts). */
export const PRO_MODE_STATE: ModeState = {
  mode: "pro",
  money: "real",
  proUnlockedAt: "2026-12-10T15:00:00Z",
  canTurnOnPro: true,
  proBlockers: [],
  epoch: 0,
};
