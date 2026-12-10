import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { useSessionStore } from "../shell/sessionStore";
import {
  availableLine,
  CHECK_BUTTON,
  INSTALL_BUTTON,
  INSTALL_CANCELLED,
  INSTALL_HINT,
  RELEASE_ONLY,
  UP_TO_DATE,
  UpdateSettings,
  versionLine,
} from "./UpdateSettings";

vi.mock("../../lib/ipc", () => ({
  checkForUpdate: vi.fn(),
  installUpdate: vi.fn(),
}));

const prod = () =>
  useSessionStore.getState().setBuildInfo({
    version: "0.1.0",
    build: "prod",
    host: "api.clearstreet.com",
  });

describe("UpdateSettings", () => {
  beforeEach(() => {
    vi.mocked(ipc.checkForUpdate).mockReset();
    vi.mocked(ipc.installUpdate).mockReset();
    useSessionStore.getState().reset();
  });

  it("shows the version and offers no check in the mock build", () => {
    useSessionStore.getState().setBuildInfo({
      version: "0.1.0",
      build: "mock",
      host: "localhost:4011",
    });
    render(<UpdateSettings />);
    expect(screen.getByText(versionLine("0.1.0", "mock"))).toBeInTheDocument();
    expect(screen.getByText(RELEASE_ONLY)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: CHECK_BUTTON })).not.toBeInTheDocument();
    expect(ipc.checkForUpdate).not.toHaveBeenCalled();
  });

  it("never checks by itself, and says when it is up to date", async () => {
    const user = userEvent.setup();
    prod();
    vi.mocked(ipc.checkForUpdate).mockResolvedValue({ available: false, currentVersion: "0.1.0" });
    render(<UpdateSettings />);
    expect(screen.getByText(versionLine("0.1.0", "prod"))).toBeInTheDocument();
    expect(ipc.checkForUpdate).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: CHECK_BUTTON }));
    expect(ipc.checkForUpdate).toHaveBeenCalledTimes(1);
    expect(await screen.findByText(UP_TO_DATE)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: INSTALL_BUTTON })).not.toBeInTheDocument();
    expect(ipc.installUpdate).not.toHaveBeenCalled();
  });

  it("shows an available update and installs only that version on click", async () => {
    const user = userEvent.setup();
    prod();
    vi.mocked(ipc.checkForUpdate).mockResolvedValue({
      available: true,
      currentVersion: "0.1.0",
      version: "0.2.0",
      notes: "Fixes.\n<b>not html</b>",
      date: "2026-12-20T00:00:00+00:00",
    });
    vi.mocked(ipc.installUpdate).mockReturnValue(new Promise(() => {}));
    render(<UpdateSettings />);
    await user.click(screen.getByRole("button", { name: CHECK_BUTTON }));
    expect(await screen.findByText(availableLine("0.2.0"))).toBeInTheDocument();
    expect(screen.getByText("2026-12-20")).toBeInTheDocument();
    // Notes are text, never HTML.
    expect(screen.getByText(/<b>not html<\/b>/)).toBeInTheDocument();
    const install = screen.getByRole("button", { name: INSTALL_BUTTON });
    expect(install).toHaveAccessibleDescription(INSTALL_HINT);
    expect(ipc.installUpdate).not.toHaveBeenCalled();
    await user.click(install);
    expect(ipc.installUpdate).toHaveBeenCalledWith("0.2.0");
    expect(install).toBeDisabled();
  });

  it("reports a declined dialog and a refusal from Rust", async () => {
    const user = userEvent.setup();
    prod();
    vi.mocked(ipc.checkForUpdate).mockResolvedValue({
      available: true,
      currentVersion: "0.1.0",
      version: "0.2.0",
    });
    vi.mocked(ipc.installUpdate)
      .mockRejectedValueOnce({ kind: "cancelled_by_user", message: "Cancelled. Nothing was sent." })
      .mockRejectedValueOnce({
        kind: "blocked",
        message:
          "An order change or option instruction is still being sent. Wait for it to finish, then install the update.",
      });
    render(<UpdateSettings />);
    await user.click(screen.getByRole("button", { name: CHECK_BUTTON }));
    await user.click(await screen.findByRole("button", { name: INSTALL_BUTTON }));
    expect(await screen.findByText(INSTALL_CANCELLED)).toBeInTheDocument();
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    await user.click(screen.getByRole("button", { name: INSTALL_BUTTON }));
    expect(await screen.findByRole("alert")).toHaveTextContent(/still being sent/);
    expect(screen.getByRole("button", { name: INSTALL_BUTTON })).toBeEnabled();
  });

  it("shows a failed check as an error", async () => {
    const user = userEvent.setup();
    prod();
    vi.mocked(ipc.checkForUpdate).mockRejectedValue({
      kind: "network",
      message: "Couldn't check for updates. Check your connection and try again.",
    });
    render(<UpdateSettings />);
    await user.click(screen.getByRole("button", { name: CHECK_BUTTON }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't check for updates.");
    expect(screen.getByRole("button", { name: CHECK_BUTTON })).toBeEnabled();
  });

  it("shows the launch check's offer without checking, and installs only on click (P8-04)", async () => {
    const user = userEvent.setup();
    prod();
    vi.mocked(ipc.installUpdate).mockReturnValue(new Promise(() => {}));
    const onChecked = vi.fn();
    vi.mocked(ipc.checkForUpdate).mockResolvedValue({ available: false, currentVersion: "0.1.0" });
    render(
      <UpdateSettings
        offered={{ available: true, currentVersion: "0.1.0", version: "0.2.0" }}
        onChecked={onChecked}
      />,
    );
    expect(screen.getByText(availableLine("0.2.0"))).toBeInTheDocument();
    expect(ipc.checkForUpdate).not.toHaveBeenCalled();
    expect(ipc.installUpdate).not.toHaveBeenCalled();
    await user.click(screen.getByRole("button", { name: INSTALL_BUTTON }));
    expect(ipc.installUpdate).toHaveBeenCalledWith("0.2.0");
  });

  it("reports manual check results so the status-bar notice follows them", async () => {
    const user = userEvent.setup();
    prod();
    const onChecked = vi.fn();
    vi.mocked(ipc.checkForUpdate).mockResolvedValue({ available: false, currentVersion: "0.1.0" });
    render(
      <UpdateSettings
        offered={{ available: true, currentVersion: "0.1.0", version: "0.2.0" }}
        onChecked={onChecked}
      />,
    );
    await user.click(screen.getByRole("button", { name: CHECK_BUTTON }));
    expect(await screen.findByText(UP_TO_DATE)).toBeInTheDocument();
    expect(onChecked).toHaveBeenCalledWith({ available: false, currentVersion: "0.1.0" });
    expect(screen.queryByText(availableLine("0.2.0"))).not.toBeInTheDocument();
  });
});
