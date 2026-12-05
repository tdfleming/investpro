import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { snapshotKey, useMarketDataUpdates } from "./events";
import { createQueryClient } from "./queryClient";
import type { MarketDataSnapshot } from "./types";
import { flushQuoteSubscriptions, useQuotes } from "./useQuotes";

type Listener = (event: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

const invoke = vi.fn<(...args: unknown[]) => Promise<unknown>>(() => Promise.resolve(undefined));
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

function snap(id: string, last: string): MarketDataSnapshot {
  return {
    instrument_id: id,
    symbol: id,
    session: { ohlv_applicable: true, change: "1.00", change_percent: "0.5000" },
    last_quote: { bid: "1.00", bid_size: 1, ask: "1.01", ask_size: 2 },
    last_trade: { price: last, size: 100 },
    short_sale_restricted: false,
  };
}

function Probe({ owner, ids }: { owner: string; ids: string[] }) {
  const quotes = useQuotes(owner, ids);
  return (
    <ul>
      {quotes.map((q) => (
        <li key={q.instrumentId} data-testid={`q-${q.instrumentId}`}>
          {q.snapshot?.last_trade?.price ?? "none"}|{q.updatedAt ?? "-"}
        </li>
      ))}
    </ul>
  );
}

function Writer() {
  useMarketDataUpdates();
  return null;
}

function subscriptionCalls(): unknown[] {
  return invoke.mock.calls.filter((c) => c[0] === "set_quote_subscriptions").map((c) => c[1]);
}

/** TanStack Query batches observer notifications onto a macrotask. */
const tick = () => new Promise((r) => setTimeout(r, 0));

async function settle() {
  await act(async () => {
    await flushQuoteSubscriptions();
  });
}

describe("useQuotes", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
  });

  it("registers on mount, re-registers on id change, unregisters on unmount", async () => {
    const client = createQueryClient();
    const { rerender, unmount } = render(
      <QueryClientProvider client={client}>
        <Probe owner="instrument:A" ids={["A"]} />
      </QueryClientProvider>,
    );
    await settle();
    expect(subscriptionCalls()).toEqual([{ owner: "instrument:A", instrumentIds: ["A"] }]);

    // A new array with the same ids does not re-register.
    rerender(
      <QueryClientProvider client={client}>
        <Probe owner="instrument:A" ids={["A"]} />
      </QueryClientProvider>,
    );
    await settle();
    expect(subscriptionCalls()).toHaveLength(1);

    // Changing ids replaces them directly (no empty-list gap in between).
    rerender(
      <QueryClientProvider client={client}>
        <Probe owner="instrument:A" ids={["A", "TSLA  270115C00250000"]} />
      </QueryClientProvider>,
    );
    await settle();
    expect(subscriptionCalls()).toEqual([
      { owner: "instrument:A", instrumentIds: ["A"] },
      { owner: "instrument:A", instrumentIds: ["A", "TSLA  270115C00250000"] },
    ]);

    unmount();
    await settle();
    expect(subscriptionCalls()).toHaveLength(3);
    expect(subscriptionCalls()[2]).toEqual({ owner: "instrument:A", instrumentIds: [] });
  });

  it("unregisters the old owner when the owner changes", async () => {
    const client = createQueryClient();
    const { rerender } = render(
      <QueryClientProvider client={client}>
        <Probe owner="watchlist:1" ids={["A"]} />
      </QueryClientProvider>,
    );
    await settle();
    rerender(
      <QueryClientProvider client={client}>
        <Probe owner="watchlist:2" ids={["A"]} />
      </QueryClientProvider>,
    );
    await settle();
    expect(subscriptionCalls()).toEqual([
      { owner: "watchlist:1", instrumentIds: ["A"] },
      { owner: "watchlist:1", instrumentIds: [] },
      { owner: "watchlist:2", instrumentIds: ["A"] },
    ]);
  });

  it("returns snapshots written to the cache by market-data events", async () => {
    const client = createQueryClient();
    render(
      <QueryClientProvider client={client}>
        <Writer />
        <Probe owner="watchlist:1" ids={["A", "B"]} />
      </QueryClientProvider>,
    );
    await settle();
    expect(screen.getByTestId("q-A").textContent).toBe("none|-");

    await act(async () => {
      listeners.get("market-data")?.({
        payload: { at: "2026-12-05T15:00:00.000Z", snapshots: [snap("A", "210.12")] },
      });
      await tick();
    });
    expect(screen.getByTestId("q-A").textContent).toBe("210.12|2026-12-05T15:00:00.000Z");
    expect(screen.getByTestId("q-B").textContent).toBe("none|-");
    expect(client.getQueryData(snapshotKey("A"))).toEqual(snap("A", "210.12"));

    await act(async () => {
      listeners.get("market-data")?.({
        payload: {
          at: "2026-12-05T15:00:03.000Z",
          snapshots: [snap("A", "210.50"), snap("B", "48.0100")],
        },
      });
      await tick();
    });
    expect(screen.getByTestId("q-A").textContent).toBe("210.50|2026-12-05T15:00:03.000Z");
    // Strings pass through untouched (no float conversion).
    expect(screen.getByTestId("q-B").textContent).toBe("48.0100|2026-12-05T15:00:03.000Z");
  });
});
