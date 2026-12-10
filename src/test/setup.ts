import "@testing-library/jest-dom/vitest";
import { afterEach, beforeEach } from "vitest";
import { cleanup } from "@testing-library/react";
import { useModeStore } from "../features/shell/modeState";
import { PRO_MODE_STATE } from "./modeState";

// The mode store fails closed (an unknown mode is Guided, a failed `mode_get` shows an
// error), so tests of the Pro screens start from Rust's Pro answer, as the app does after
// `mode_get`. Guided tests set their own state (or `reset()` to exercise the launch read).
beforeEach(() => {
  useModeStore.getState().setState(PRO_MODE_STATE);
});

afterEach(() => {
  cleanup();
  useModeStore.getState().reset();
});
