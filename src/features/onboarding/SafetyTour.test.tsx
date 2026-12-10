import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { SessionState, Settings } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";
import { SafetyTourHost } from "./SafetyTour";
import {
  BACK_LABEL,
  DONE_LABEL,
  NEXT_LABEL,
  REOPEN_NOTE,
  SETTINGS_BUTTON,
  SKIP_LABEL,
  TOUR_STEPS,
} from "./safetyTourCopy";
import { SafetyTourSetting } from "./SafetyTourSetting";
import { useSafetyTourStore } from "./safetyTourStore";

// Only the settings commands exist here: the tour must not reach any other IPC.
vi.mock("../../lib/ipc", () => ({
  getSettings: vi.fn(),
  updateSettings: vi.fn(),
}));

const SETTINGS: Settings = {
  density: "compact",
  defaultOrderType: "LIMIT",
  defaultTif: "DAY",
  notificationsAlerts: true,
  notificationsExpiry: true,
  trayMode: false,
  omniDockWidth: 460,
  safetyTourSeen: false,
};

const CONNECTED = { state: "connected" } as SessionState;
const NO_KEY = { state: "no_key" } as SessionState;

function renderTour() {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <SafetyTourSetting />
      <SafetyTourHost />
    </QueryClientProvider>,
  );
}

const FIRST = TOUR_STEPS[0]?.title ?? "";
const LAST = TOUR_STEPS[TOUR_STEPS.length - 1]?.title ?? "";

describe("SafetyTour", () => {
  beforeEach(() => {
    vi.mocked(ipc.getSettings).mockReset().mockResolvedValue(SETTINGS);
    vi.mocked(ipc.updateSettings)
      .mockReset()
      .mockResolvedValue({ ...SETTINGS, safetyTourSeen: true });
    useSafetyTourStore.getState().reset();
    useSessionStore.getState().reset();
    useSessionStore.getState().setSession(CONNECTED);
  });

  afterEach(() => {
    useSafetyTourStore.getState().reset();
    useSessionStore.getState().reset();
  });

  it("opens by itself on first connect, walks every step and saves seen on Done", async () => {
    const user = userEvent.setup();
    renderTour();

    const dialog = await screen.findByRole("dialog", { name: FIRST });
    expect(dialog).toHaveAttribute("aria-modal", "true");
    expect(screen.getByText(/Step 1 of 4/)).toBeInTheDocument();
    // Focus starts on the primary button; there is no Back on the first step.
    expect(screen.getByRole("button", { name: NEXT_LABEL })).toHaveFocus();
    expect(screen.queryByRole("button", { name: BACK_LABEL })).not.toBeInTheDocument();

    for (let i = 1; i < TOUR_STEPS.length; i++) {
      await user.click(screen.getByRole("button", { name: NEXT_LABEL }));
      expect(screen.getByRole("dialog", { name: TOUR_STEPS[i]?.title })).toBeInTheDocument();
      expect(screen.getByText(new RegExp(`Step ${i + 1} of 4`))).toBeInTheDocument();
    }
    expect(screen.getByText(REOPEN_NOTE)).toBeInTheDocument();
    expect(updateSettingsCalls()).toEqual([]);

    await user.click(screen.getByRole("button", { name: DONE_LABEL }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await waitFor(() => expect(updateSettingsCalls()).toEqual([{ safetyTourSeen: true }]));
  });

  it("Back returns to the previous step and keeps focus on a visible button", async () => {
    const user = userEvent.setup();
    renderTour();
    await screen.findByRole("dialog", { name: FIRST });
    await user.click(screen.getByRole("button", { name: NEXT_LABEL }));
    await user.click(screen.getByRole("button", { name: BACK_LABEL }));
    expect(screen.getByRole("dialog", { name: FIRST })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: NEXT_LABEL })).toHaveFocus();
  });

  it("does not open when the tour was already seen", async () => {
    vi.mocked(ipc.getSettings).mockResolvedValue({ ...SETTINGS, safetyTourSeen: true });
    renderTour();
    await waitFor(() => expect(ipc.getSettings).toHaveBeenCalled());
    // Let the query settle.
    await act(async () => {});
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("does not open before the session is connected, then opens once it is", async () => {
    useSessionStore.getState().setSession(NO_KEY);
    renderTour();
    await act(async () => {});
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(ipc.getSettings).not.toHaveBeenCalled();

    act(() => useSessionStore.getState().setSession(CONNECTED));
    expect(await screen.findByRole("dialog", { name: FIRST })).toBeInTheDocument();
  });

  it("does not open when settings can't be read", async () => {
    vi.mocked(ipc.getSettings).mockRejectedValue({ kind: "internal", message: "boom" });
    renderTour();
    await waitFor(() => expect(ipc.getSettings).toHaveBeenCalled());
    await act(async () => {});
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("Skip tour closes it and saves seen", async () => {
    const user = userEvent.setup();
    renderTour();
    await screen.findByRole("dialog", { name: FIRST });
    await user.click(screen.getByRole("button", { name: SKIP_LABEL }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await waitFor(() => expect(updateSettingsCalls()).toEqual([{ safetyTourSeen: true }]));
  });

  it("Esc skips it from any step and saves seen", async () => {
    const user = userEvent.setup();
    renderTour();
    await screen.findByRole("dialog", { name: FIRST });
    await user.click(screen.getByRole("button", { name: NEXT_LABEL }));
    await user.keyboard("{Escape}");
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    await waitFor(() => expect(updateSettingsCalls()).toEqual([{ safetyTourSeen: true }]));
  });

  it("traps Tab focus inside the dialog", async () => {
    const user = userEvent.setup();
    renderTour();
    await screen.findByRole("dialog", { name: FIRST });
    await user.click(screen.getByRole("button", { name: NEXT_LABEL }));
    const skip = screen.getByRole("button", { name: SKIP_LABEL });
    const back = screen.getByRole("button", { name: BACK_LABEL });
    const next = screen.getByRole("button", { name: NEXT_LABEL });
    next.focus();
    await user.tab();
    expect(skip).toHaveFocus();
    await user.tab();
    expect(back).toHaveFocus();
    await user.tab({ shift: true });
    await user.tab({ shift: true });
    expect(next).toHaveFocus();
    // The Settings button behind the modal is never reached.
    expect(screen.getByRole("button", { name: SETTINGS_BUTTON })).not.toHaveFocus();
  });

  it("stays closed for the rest of the run even if saving fails", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.updateSettings).mockRejectedValue({ kind: "internal", message: "disk" });
    renderTour();
    await screen.findByRole("dialog", { name: FIRST });
    await user.click(screen.getByRole("button", { name: SKIP_LABEL }));
    await waitFor(() => expect(ipc.updateSettings).toHaveBeenCalledTimes(1));
    await act(async () => {});
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
  });

  it("re-opens from Settings at step 1, restores focus, and writes nothing when already seen", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.getSettings).mockResolvedValue({ ...SETTINGS, safetyTourSeen: true });
    renderTour();
    await waitFor(() => expect(ipc.getSettings).toHaveBeenCalled());

    const reopen = screen.getByRole("button", { name: SETTINGS_BUTTON });
    await user.click(reopen);
    expect(await screen.findByRole("dialog", { name: FIRST })).toBeInTheDocument();
    for (let i = 1; i < TOUR_STEPS.length; i++) {
      await user.click(screen.getByRole("button", { name: NEXT_LABEL }));
    }
    expect(screen.getByRole("dialog", { name: LAST })).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: DONE_LABEL }));
    expect(screen.queryByRole("dialog")).not.toBeInTheDocument();
    expect(reopen).toHaveFocus();
    expect(ipc.updateSettings).not.toHaveBeenCalled();

    // A second re-open starts again at step 1.
    await user.click(reopen);
    expect(await screen.findByRole("dialog", { name: FIRST })).toBeInTheDocument();
  });
});

function updateSettingsCalls(): unknown[] {
  return vi.mocked(ipc.updateSettings).mock.calls.map((c) => c[0]);
}
