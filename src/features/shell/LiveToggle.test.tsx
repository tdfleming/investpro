import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import type { AppError } from "../../lib/types";
import { LiveToggle } from "./LiveToggle";
import { useSessionStore } from "./sessionStore";

type LivePayload = { on: boolean };
let liveListener: ((e: { payload: LivePayload }) => void) | null = null;

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: (e: { payload: LivePayload }) => void) => {
    if (event === "live-trading-changed") liveListener = cb;
    return Promise.resolve(() => {
      if (event === "live-trading-changed") liveListener = null;
    });
  }),
}));

vi.mock("../../lib/ipc", () => ({
  getLiveTrading: vi.fn(),
  setLiveTrading: vi.fn(),
}));

const getLive = vi.mocked(ipc.getLiveTrading);
const setLive = vi.mocked(ipc.setLiveTrading);

function emitLive(on: boolean) {
  act(() => {
    liveListener?.({ payload: { on } });
  });
}

function connect() {
  useSessionStore.getState().setSession({
    state: "connected",
    host: "localhost:4011",
    build: "mock",
    accountIds: [19816],
    selectedAccountId: 19816,
  });
}

async function renderToggle() {
  render(<LiveToggle />);
  const button = screen.getByRole("button", { name: /live trading/i });
  await waitFor(() => expect(getLive).toHaveBeenCalled());
  await waitFor(() => expect(liveListener).not.toBeNull());
  return button;
}

describe("LiveToggle (UI_SPEC §6.1)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    liveListener = null;
    useSessionStore.getState().reset();
    connect();
    getLive.mockResolvedValue(false);
  });

  it("starts off with the off look", async () => {
    const button = await renderToggle();
    expect(button).toHaveTextContent("LIVE TRADING OFF");
    expect(button).toHaveAttribute("aria-pressed", "false");
    expect(button.className).toContain("bg-s2");
    expect(button.className).toContain("border-line");
    expect(button.className).toContain("text-text-2");
    expect(button.className).toContain("font-semibold");
    expect(button).toBeEnabled();
  });

  it("asks Rust to turn on and shows on only after live-trading-changed", async () => {
    let resolve: (v: boolean) => void = () => {};
    setLive.mockReturnValue(new Promise<boolean>((r) => (resolve = r)));
    const button = await renderToggle();

    await userEvent.click(button);
    expect(setLive).toHaveBeenCalledWith(true);
    // The native dialog is open: still off, and no second request while pending.
    expect(button).toHaveTextContent("LIVE TRADING OFF");
    expect(button).toBeDisabled();

    emitLive(true);
    await act(async () => resolve(true));
    expect(button).toHaveTextContent("LIVE TRADING ON");
    expect(button).toHaveAttribute("aria-pressed", "true");
    expect(button.className).toContain("bg-live-soft");
    expect(button.className).toContain("border-live");
    expect(button.className).toContain("text-live");
    expect(button.className).toContain("font-bold");
    expect(button).toBeEnabled();
  });

  it("stays off when the safe button is pressed or the dialog is dismissed", async () => {
    const cancelled: AppError = {
      kind: "cancelled_by_user",
      message: "Cancelled. Nothing was sent.",
    };
    setLive.mockRejectedValue(cancelled);
    const button = await renderToggle();

    await userEvent.click(button);
    await waitFor(() => expect(button).toBeEnabled());
    expect(button).toHaveTextContent("LIVE TRADING OFF");
    expect(button).toHaveAttribute("aria-pressed", "false");
    expect(screen.getByRole("status")).toHaveTextContent("");
    expect(button).not.toHaveAttribute("title");
  });

  it("does not turn on from the command result alone", async () => {
    setLive.mockResolvedValue(true);
    const button = await renderToggle();
    await userEvent.click(button);
    await waitFor(() => expect(button).toBeEnabled());
    expect(button).toHaveTextContent("LIVE TRADING OFF");
  });

  it("reports a blocked turn-on", async () => {
    const blocked: AppError = {
      kind: "blocked",
      message:
        "The account or connection changed while you were confirming. Live trading is still off.",
    };
    setLive.mockRejectedValue(blocked);
    const button = await renderToggle();
    await userEvent.click(button);
    await waitFor(() => expect(screen.getByRole("status")).toHaveTextContent(blocked.message));
    expect(button).toHaveTextContent("LIVE TRADING OFF");
  });

  it("turns off with set_live_trading(false)", async () => {
    getLive.mockResolvedValue(true);
    setLive.mockResolvedValue(false);
    const button = await renderToggle();
    await waitFor(() => expect(button).toHaveTextContent("LIVE TRADING ON"));

    await userEvent.click(button);
    expect(setLive).toHaveBeenCalledWith(false);
    emitLive(false);
    expect(button).toHaveTextContent("LIVE TRADING OFF");
  });

  it("follows Rust when it forces live trading off (401, account switch)", async () => {
    const button = await renderToggle();
    emitLive(true);
    expect(button).toHaveTextContent("LIVE TRADING ON");
    emitLive(false);
    expect(button).toHaveTextContent("LIVE TRADING OFF");
    expect(setLive).not.toHaveBeenCalled();
  });

  it("can't be turned on without a connected account", async () => {
    useSessionStore.getState().setSession({ state: "no_key" });
    const button = await renderToggle();
    expect(button).toBeDisabled();
    await userEvent.click(button);
    expect(setLive).not.toHaveBeenCalled();
  });
});
