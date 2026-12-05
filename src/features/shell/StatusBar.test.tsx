import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PollerHealthEvent } from "../../lib/events";
import type { SessionState } from "../../lib/types";
import { intervalFor, isDegraded, mergeHealth } from "./pollerStatus";
import { StatusBar } from "./StatusBar";
import { useSessionStore } from "./sessionStore";

type Listener = (e: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

const NOW = new Date("2026-12-07T15:00:00Z");

const connected: SessionState = {
  state: "connected",
  host: "localhost:4011",
  build: "mock",
  accountIds: [19816],
  selectedAccountId: 19816,
};

async function emit(event: string, payload: unknown) {
  await act(async () => {
    listeners.get(event)?.({ payload });
  });
}

function health(over: Partial<PollerHealthEvent>): PollerHealthEvent {
  return { poller: "portfolio", state: "ok", ...over };
}

describe("pollerStatus helpers", () => {
  it("keeps the last good time when a failed run has none", () => {
    const ok = mergeHealth({}, health({ lastOkAt: "2026-12-07T14:59:50Z" }));
    const failed = mergeHealth(ok, health({ state: "backing_off", message: "offline" }));
    expect(failed.portfolio).toEqual({
      poller: "portfolio",
      state: "backing_off",
      message: "offline",
      lastOkAt: "2026-12-07T14:59:50Z",
    });
    expect(isDegraded(failed)).toBe(true);
    expect(isDegraded(ok)).toBe(false);
  });

  it("uses the open pace only once the market is known to be open", () => {
    expect(intervalFor("portfolio", true)).toBe(10_000);
    expect(intervalFor("portfolio", false)).toBe(300_000);
    expect(intervalFor("portfolio", null)).toBe(300_000);
  });
});

describe("StatusBar", () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: false });
    vi.setSystemTime(NOW);
    listeners.clear();
    useSessionStore.setState({ session: connected });
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("shows dashes until a poller reports", () => {
    render(<StatusBar />);
    expect(screen.getByText("Quotes —")).toBeInTheDocument();
    expect(screen.getByText("Portfolio —")).toBeInTheDocument();
    expect(screen.getByText("Orders —")).toBeInTheDocument();
    expect(screen.getByText("Connected")).toBeInTheDocument();
  });

  it("shows the portfolio age from poller-health", async () => {
    render(<StatusBar />);
    await emit("market-status", { at: NOW.toISOString(), isOpen: true, session: "regular" });
    await emit("poller-health", health({ lastOkAt: "2026-12-07T14:59:54Z" }));
    expect(screen.getByText("Portfolio · 6s ago")).toBeInTheDocument();
  });

  it("flags a stale poller in amber after 3× its interval", async () => {
    render(<StatusBar />);
    await emit("market-status", { at: NOW.toISOString(), isOpen: true, session: "regular" });
    await emit("poller-health", health({ lastOkAt: "2026-12-07T14:59:19Z" }));
    const el = screen.getByText("Portfolio stale · 41s");
    expect(el).toHaveAttribute("data-stale", "true");
  });

  it("turns the dot amber while a poller is backing off", async () => {
    render(<StatusBar />);
    await emit("poller-health", health({ lastOkAt: "2026-12-07T14:59:54Z" }));
    await emit("poller-health", health({ state: "backing_off", message: "offline" }));
    expect(screen.getByText("Connection degraded")).toBeInTheDocument();
    // The age of the data on screen is still shown.
    expect(screen.getByText("Portfolio · 6s ago")).toBeInTheDocument();
  });

  it("says paused when pollers are paused", async () => {
    render(<StatusBar />);
    await emit("poller-health", health({ state: "paused" }));
    expect(screen.getByText("Portfolio paused")).toBeInTheDocument();
  });
});
