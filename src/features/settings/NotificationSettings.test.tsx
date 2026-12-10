import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Settings } from "../../lib/types";
import {
  ALERTS_LABEL,
  EXPIRY_HINT,
  EXPIRY_LABEL,
  NotificationSettings,
  TRAY_HINT,
  TRAY_LABEL,
} from "./NotificationSettings";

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
  safetyTourSeen: true,
};

describe("NotificationSettings", () => {
  beforeEach(() => {
    vi.mocked(ipc.getSettings).mockReset().mockResolvedValue(SETTINGS);
    vi.mocked(ipc.updateSettings).mockReset();
  });

  it("toggles tray mode and alert notifications through update_settings", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.updateSettings)
      .mockResolvedValueOnce({ ...SETTINGS, trayMode: true })
      .mockResolvedValueOnce({ ...SETTINGS, trayMode: true, notificationsAlerts: false });
    render(
      <QueryClientProvider client={createQueryClient()}>
        <NotificationSettings />
      </QueryClientProvider>,
    );

    const tray = await screen.findByRole("checkbox", { name: TRAY_LABEL });
    expect(tray).not.toBeChecked();
    expect(tray).toHaveAccessibleDescription(TRAY_HINT);
    await user.click(tray);
    expect(ipc.updateSettings).toHaveBeenCalledWith({ trayMode: true });
    await waitFor(() => expect(tray).toBeChecked());

    const alerts = screen.getByRole("checkbox", { name: ALERTS_LABEL });
    expect(alerts).toBeChecked();
    await user.click(alerts);
    expect(ipc.updateSettings).toHaveBeenLastCalledWith({ notificationsAlerts: false });
    await waitFor(() => expect(alerts).not.toBeChecked());
  });

  it("toggles expiry-day reminders (P6-05) through update_settings", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.updateSettings).mockResolvedValueOnce({
      ...SETTINGS,
      notificationsExpiry: false,
    });
    render(
      <QueryClientProvider client={createQueryClient()}>
        <NotificationSettings />
      </QueryClientProvider>,
    );
    const expiry = await screen.findByRole("checkbox", { name: EXPIRY_LABEL });
    expect(expiry).toBeChecked();
    expect(expiry).toHaveAccessibleDescription(EXPIRY_HINT);
    await user.click(expiry);
    expect(ipc.updateSettings).toHaveBeenCalledWith({ notificationsExpiry: false });
    await waitFor(() => expect(expiry).not.toBeChecked());
  });
});
