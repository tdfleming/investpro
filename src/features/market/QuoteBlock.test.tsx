import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useMarketDataUpdates } from "../../lib/events";
import { createQueryClient } from "../../lib/queryClient";
import type { MarketDataSnapshot } from "../../lib/types";
import { flushQuoteSubscriptions } from "../../lib/useQuotes";
import { QuoteBlock } from "./QuoteBlock";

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

const AAPL = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";

function aapl(last: string, change: string): MarketDataSnapshot {
  return {
    instrument_id: AAPL,
    symbol: "AAPL",
    name: "Apple Inc.",
    cumulative_volume: 12345678,
    last_quote: { bid: "210.10", bid_size: 200, ask: "210.14", ask_size: 1500 },
    last_trade: { price: last, size: 100 },
    session: {
      ohlv_applicable: true,
      previous_close: "208.10",
      change,
      change_percent: "0.9707",
      cumulative_volume: 12345678,
    },
    short_sale_restricted: false,
  };
}

function Writer() {
  useMarketDataUpdates();
  return null;
}

function renderBlock() {
  const client = createQueryClient();
  return render(
    <QueryClientProvider client={client}>
      <Writer />
      <QuoteBlock instrumentId={AAPL} marketOpen={true} />
    </QueryClientProvider>,
  );
}

async function emit(snapshot: MarketDataSnapshot) {
  await act(async () => {
    listeners.get("market-data")?.({
      payload: { at: new Date().toISOString(), snapshots: [snapshot] },
    });
    // TanStack Query batches observer notifications onto a macrotask.
    await new Promise((r) => setTimeout(r, 0));
  });
}

describe("QuoteBlock", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
  });

  it("subscribes as instrument:<id> and shows a skeleton until the first quote", async () => {
    renderBlock();
    await act(async () => {
      await flushQuoteSubscriptions();
    });
    expect(invoke).toHaveBeenCalledWith("set_quote_subscriptions", {
      owner: `instrument:${AAPL}`,
      instrumentIds: [AAPL],
    });
    expect(screen.getByRole("region", { name: "Quote" })).toHaveAttribute("aria-busy", "true");
  });

  it("renders the quote and updates live on each market-data event", async () => {
    renderBlock();
    await act(async () => {
      await flushQuoteSubscriptions();
    });

    await emit(aapl("210.1200", "2.02"));
    expect(screen.getByTestId("quote-last")).toHaveTextContent("210.12");
    expect(screen.getByText("+2.02")).toBeInTheDocument();
    expect(screen.getByText("(+0.97%)")).toBeInTheDocument();
    expect(screen.getByText("Bid").nextSibling).toHaveTextContent("210.10 × 200");
    expect(screen.getByText("Ask").nextSibling).toHaveTextContent("210.14 × 1,500");
    expect(screen.getByText("Volume").nextSibling).toHaveTextContent("12,345,678");
    expect(screen.getByText("Prev close").nextSibling).toHaveTextContent("208.10");
    expect(screen.getByText(/^ClearStreet · /)).toBeInTheDocument();

    await emit(aapl("207.5000", "-0.60"));
    expect(screen.getByTestId("quote-last")).toHaveTextContent("207.50");
    expect(screen.getByText("−0.60")).toBeInTheDocument();
  });

  it("unsubscribes when the page goes away", async () => {
    const { unmount } = renderBlock();
    await act(async () => {
      await flushQuoteSubscriptions();
    });
    unmount();
    await flushQuoteSubscriptions();
    expect(invoke).toHaveBeenLastCalledWith("set_quote_subscriptions", {
      owner: `instrument:${AAPL}`,
      instrumentIds: [],
    });
  });
});
