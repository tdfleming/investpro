import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { MarketStatusEvent } from "../../lib/events";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import { MarketStatus, formatMarketStatus } from "./MarketStatus";
import { useSessionStore } from "./sessionStore";

let marketListener: ((e: { payload: MarketStatusEvent }) => void) | null = null;

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: (e: { payload: MarketStatusEvent }) => void) => {
    if (event === "market-status") {
      marketListener = cb;
    }
    return Promise.resolve(() => {
      if (event === "market-status") marketListener = null;
    });
  }),
}));

vi.mock("../../lib/ipc", () => ({
  getMarketStatus: vi.fn(),
}));

describe("formatMarketStatus (UI_SPEC §4 four states)", () => {
  it("formats regular open with ET close time", () => {
    const out = formatMarketStatus({
      at: "2025-10-15T18:30:45Z",
      isOpen: true,
      session: "regular",
      // 16:00 EDT = 20:00 UTC
      nextChange: "2025-10-15T20:00:00Z",
    });
    expect(out.label).toBe("Market open · closes 16:00 ET");
    expect(out.dotClass).toContain("bg-gain");
  });

  it("formats closed with ET weekday and open time", () => {
    const out = formatMarketStatus({
      at: "2025-10-18T16:00:00Z",
      isOpen: false,
      session: null,
      // Mon 2025-10-20 09:30 EDT = 13:30 UTC
      nextChange: "2025-10-20T13:30:00Z",
    });
    expect(out.label).toBe("Market closed · opens Mon 09:30 ET");
    expect(out.dotClass).toContain("border-muted");
  });

  it("formats pre-market and after-hours with live dot", () => {
    const pre = formatMarketStatus({
      at: "2025-10-15T11:00:00Z",
      isOpen: true,
      session: "pre_market",
    });
    expect(pre.label).toBe("Pre-market");
    expect(pre.dotClass).toContain("bg-live");

    const after = formatMarketStatus({
      at: "2025-10-15T21:00:00Z",
      isOpen: true,
      session: "after_hours",
    });
    expect(after.label).toBe("After hours");
    expect(after.dotClass).toContain("bg-live");
  });
});

describe("MarketStatus component", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    marketListener = null;
    useSessionStore.getState().reset();
    useSessionStore.getState().setSession({
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [19816],
      selectedAccountId: 19816,
    });
  });

  it("renders initial get_market_status and updates live from market-status events", async () => {
    vi.mocked(ipc.getMarketStatus).mockResolvedValue({
      market: "us_equities",
      market_name: "US Equities",
      date: "2025-10-15",
      timezone: "America/New_York",
      current_time: "2025-10-15T18:30:45Z",
      status: { is_open: true, day_type: "TRADING_DAY", current_session: "regular" },
      today_sessions: {
        regular: { open: "2025-10-15T13:30:00Z", close: "2025-10-15T20:00:00Z" },
      },
      next_sessions: {},
    });

    render(
      <QueryClientProvider client={createQueryClient()}>
        <MarketStatus />
      </QueryClientProvider>,
    );

    expect(await screen.findByText("Market open · closes 16:00 ET")).toBeInTheDocument();

    act(() => {
      marketListener?.({
        payload: {
          at: "2025-10-15T20:05:00Z",
          isOpen: true,
          session: "after_hours",
          nextChange: "2025-10-16T00:00:00Z",
        },
      });
    });

    expect(screen.getByText("After hours")).toBeInTheDocument();
  });
});
