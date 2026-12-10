import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { snapshotKey, type MarketStatusEvent } from "../../lib/events";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { EconomicEvent, MarketDataSnapshot, MarketHoursDetail } from "../../lib/types";
import { flushQuoteSubscriptions } from "../../lib/useQuotes";
import { unnamedControls } from "../../test/a11y";
import { instrument, news } from "../research/testData";
import { MARKETS_QUOTES_OWNER } from "./IndexQuotes";
import { MarketsPage } from "./MarketsPage";

let marketListener: ((e: { payload: MarketStatusEvent }) => void) | null = null;

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: (e: { payload: MarketStatusEvent }) => void) => {
    if (event === "market-status") marketListener = cb;
    return Promise.resolve(() => {
      if (event === "market-status") marketListener = null;
    });
  }),
}));

vi.mock("../../lib/ipc", () => ({
  getMarketStatus: vi.fn(),
  getEconomicEvents: vi.fn(),
  getInstrument: vi.fn(),
  setQuoteSubscriptions: vi.fn(() => Promise.resolve()),
  getNews: vi.fn(),
  openNewsLink: vi.fn(),
}));

const getMarketStatus = vi.mocked(ipc.getMarketStatus);
const getEconomicEvents = vi.mocked(ipc.getEconomicEvents);
const getInstrument = vi.mocked(ipc.getInstrument);
const setQuoteSubscriptions = vi.mocked(ipc.setQuoteSubscriptions);
const getNews = vi.mocked(ipc.getNews);

const IDS: Record<string, string> = {
  SPY: "11111111-1111-4111-8111-111111111111",
  QQQ: "22222222-2222-4222-8222-222222222222",
  DIA: "33333333-3333-4333-8333-333333333333",
  IWM: "44444444-4444-4444-8444-444444444444",
};

// Thu 2026-12-10, 10:00 EST, regular session open.
const HOURS: MarketHoursDetail = {
  market: "us_equities",
  market_name: "US Equities",
  date: "2026-12-10",
  timezone: "America/New_York",
  current_time: "2026-12-10T15:00:00Z",
  status: { is_open: true, day_type: "TRADING_DAY", current_session: "regular" },
  today_sessions: {
    pre_market: { open: "2026-12-10T09:00:00Z", close: "2026-12-10T14:30:00Z" },
    regular: { open: "2026-12-10T14:30:00Z", close: "2026-12-10T21:00:00Z" },
    after_hours: { open: "2026-12-10T21:00:00Z", close: "2026-12-11T01:00:00Z" },
  },
  next_sessions: {
    pre_market: { open: "2026-12-11T09:00:00Z", close: "2026-12-11T14:30:00Z" },
    regular: { open: "2026-12-11T14:30:00Z", close: "2026-12-11T18:00:00Z" },
  },
};

function event(overrides: Partial<EconomicEvent> = {}): EconomicEvent {
  return {
    timestamp: "2026-12-11T13:30:00Z",
    name: "Nonfarm Payrolls",
    country: "US",
    currency: "USD",
    impact: "HIGH",
    unit: "K",
    actual: null,
    estimate: "215",
    previous: "-7",
    change: null,
    change_percentage: null,
    ...overrides,
  };
}

function snapshot(id: string, symbol: string): MarketDataSnapshot {
  return {
    instrument_id: id,
    symbol,
    session: {
      ohlv_applicable: true,
      previous_close: "600.00",
      change: "-3.1",
      change_percent: "-0.5167",
    },
    last_trade: { price: "596.9000", size: 100 },
  } as MarketDataSnapshot;
}

function renderPage(client: QueryClient = createQueryClient()) {
  const utils = render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <MarketsPage />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { ...utils, client };
}

function card(name: string) {
  return screen.getByRole("region", { name });
}

describe("MarketsPage", () => {
  beforeEach(() => {
    getMarketStatus.mockReset().mockResolvedValue(HOURS);
    // Rust returns them sorted by time.
    getEconomicEvents.mockReset().mockResolvedValue([
      event({
        timestamp: "2026-12-10T13:30:00Z",
        name: "CPI m/m",
        unit: "%",
        actual: "0.30",
        estimate: "0.30",
        previous: "0.20",
      }),
      event(),
      event({
        timestamp: "2026-12-11T15:00:00Z",
        name: "UoM Consumer Sentiment",
        impact: "MEDIUM",
        unit: null,
        estimate: "52.1",
        previous: "51.8",
        actual: null,
      }),
    ]);
    getInstrument
      .mockReset()
      .mockImplementation((sym) =>
        Promise.resolve(instrument({ id: IDS[sym] ?? sym, symbol: sym, name: `${sym} ETF` })),
      );
    setQuoteSubscriptions.mockClear();
    getNews.mockReset().mockResolvedValue({ items: [news()] });
  });

  it("shows loading states for every panel", () => {
    getMarketStatus.mockReturnValue(new Promise(() => {}));
    getEconomicEvents.mockReturnValue(new Promise(() => {}));
    getInstrument.mockReturnValue(new Promise(() => {}));
    getNews.mockReturnValue(new Promise(() => {}));
    renderPage();
    expect(screen.getByRole("heading", { level: 1, name: "Markets" })).toBeInTheDocument();
    expect(screen.getByLabelText("Loading market hours")).toHaveAttribute("aria-busy", "true");
    expect(screen.getByLabelText("Loading economic calendar")).toHaveAttribute("aria-busy", "true");
    expect(screen.getByLabelText("Loading news")).toBeInTheDocument();
    const tiles = within(screen.getByRole("list", { name: "Index ETF quotes" })).getAllByRole(
      "listitem",
    );
    expect(tiles).toHaveLength(4);
    tiles.forEach((t) => expect(t).toHaveAttribute("aria-busy", "true"));
  });

  it("shows market status and today's and the next sessions in ET", async () => {
    renderPage();
    const hours = card("Market hours");
    expect(await within(hours).findByText("Market open · closes 16:00 ET")).toBeInTheDocument();
    expect(within(hours).getByText("Today · Thu, Dec 10")).toBeInTheDocument();
    // Pre-market is the same both days.
    expect(within(hours).getAllByText("04:00–09:30 ET")).toHaveLength(2);
    expect(within(hours).getByText("16:00–20:00 ET")).toBeInTheDocument();
    expect(within(hours).getByText("Next trading day · Fri, Dec 11")).toBeInTheDocument();
    expect(within(hours).getByText("09:30–13:00 ET")).toBeInTheDocument();
  });

  it("follows market-status events and re-reads the schedule when the session changes", async () => {
    renderPage();
    const hours = card("Market hours");
    await within(hours).findByText("Market open · closes 16:00 ET");
    expect(getMarketStatus).toHaveBeenCalledTimes(1);
    act(() => {
      marketListener?.({
        payload: { at: "2026-12-10T21:05:00Z", isOpen: true, session: "after_hours" },
      });
    });
    expect(within(hours).getByRole("status")).toHaveTextContent("After hours");
    await waitFor(() => expect(getMarketStatus).toHaveBeenCalledTimes(2));
  });

  it("shows holidays and days without sessions", async () => {
    getMarketStatus.mockResolvedValue({
      ...HOURS,
      status: { is_open: false, day_type: "HOLIDAY", current_session: null },
      today_sessions: {},
    });
    renderPage();
    const hours = card("Market hours");
    expect(await within(hours).findByText("Holiday")).toBeInTheDocument();
    expect(within(hours).getByText("No trading today.")).toBeInTheDocument();
  });

  it("lists economic events by New York day with figures as sent", async () => {
    renderPage();
    const cal = card("Economic calendar");
    const table = await within(cal).findByRole("table");
    expect(getEconomicEvents).toHaveBeenCalledWith();
    const groups = within(table).getAllByRole("rowgroup").slice(1); // after <thead>
    expect(groups).toHaveLength(2);
    expect(within(groups[0]).getByText("Thu, Dec 10").tagName).toBe("TH");
    const cpi = within(groups[0]).getByRole("row", { name: /CPI m\/m/ });
    expect(within(cpi).getByText("08:30")).toBeInTheDocument();
    expect(within(cpi).getAllByText("0.30%")).toHaveLength(2);
    expect(within(cpi).getByText("0.20%")).toBeInTheDocument();
    expect(within(cpi).getByText("High")).toBeInTheDocument();
    const nfp = within(groups[1]).getByRole("row", { name: /Nonfarm Payrolls/ });
    expect(within(nfp).getByText("215K")).toBeInTheDocument();
    expect(within(nfp).getByText("−7K")).toBeInTheDocument();
    expect(within(nfp).getByText("—")).toBeInTheDocument(); // no actual yet
    const uom = within(groups[1]).getByRole("row", { name: /UoM Consumer Sentiment/ });
    expect(within(uom).getByText("Medium")).toBeInTheDocument();
    expect(within(uom).getByText("52.1")).toBeInTheDocument();
  });

  it("shows the calendar's empty and error states", async () => {
    getEconomicEvents.mockResolvedValueOnce([]);
    const { unmount } = renderPage();
    expect(
      await within(card("Economic calendar")).findByText(
        "No US economic events in the next 7 days.",
      ),
    ).toBeInTheDocument();
    unmount();

    getEconomicEvents.mockRejectedValueOnce({
      kind: "server",
      message: "ClearStreet is having trouble. Try again in a minute.",
      requestId: "req-econ-1",
    });
    renderPage();
    const cal = card("Economic calendar");
    expect(await within(cal).findByRole("alert")).toHaveTextContent(
      "ClearStreet is having trouble",
    );
    expect(within(cal).getByText("req-econ-1")).toBeInTheDocument();
    getEconomicEvents.mockResolvedValueOnce([event()]);
    await userEvent.setup().click(within(cal).getByRole("button", { name: "Retry" }));
    expect(await within(cal).findByText("Nonfarm Payrolls")).toBeInTheDocument();
  });

  it("subscribes the four ETF tiles by UUID, shows live quotes and unsubscribes on leave", async () => {
    const { client, unmount } = renderPage();
    for (const sym of ["SPY", "QQQ", "DIA", "IWM"]) {
      expect(getInstrument).toHaveBeenCalledWith(sym);
    }
    await waitFor(() =>
      expect(setQuoteSubscriptions).toHaveBeenLastCalledWith(MARKETS_QUOTES_OWNER, [
        IDS.SPY,
        IDS.QQQ,
        IDS.DIA,
        IDS.IWM,
      ]),
    );
    act(() => {
      client.setQueryData(snapshotKey(IDS.SPY), snapshot(IDS.SPY, "SPY"));
    });
    const spy = screen.getByRole("link", { name: "SPY: open the instrument page" });
    expect(spy).toHaveAttribute("href", `/instrument/${IDS.SPY}`);
    await waitFor(() => expect(within(spy).getByText("596.90")).toBeInTheDocument());
    expect(within(spy).getByText("−3.10")).toBeInTheDocument();
    expect(within(spy).getByText("(−0.52%)")).toBeInTheDocument();
    expect(spy.closest("li")).not.toHaveAttribute("aria-busy");
    expect(
      screen.getByRole("link", { name: "QQQ: open the instrument page" }).closest("li"),
    ).toHaveAttribute("aria-busy", "true");

    unmount();
    await flushQuoteSubscriptions();
    expect(setQuoteSubscriptions).toHaveBeenLastCalledWith(MARKETS_QUOTES_OWNER, []);
  });

  it("shows an error and 'Quote unavailable' when a symbol can't be looked up", async () => {
    getInstrument.mockImplementation((sym) =>
      sym === "DIA"
        ? Promise.reject({ kind: "network", message: "Couldn't reach ClearStreet." })
        : Promise.resolve(instrument({ id: IDS[sym] ?? sym, symbol: sym })),
    );
    renderPage();
    const quotes = card("Index ETFs");
    expect(await within(quotes).findByRole("alert")).toHaveTextContent(
      "Couldn't reach ClearStreet.",
    );
    expect(within(quotes).getByText("Quote unavailable.")).toBeInTheDocument();
    await waitFor(() =>
      expect(setQuoteSubscriptions).toHaveBeenLastCalledWith(MARKETS_QUOTES_OWNER, [
        IDS.SPY,
        IDS.QQQ,
        IDS.IWM,
      ]),
    );
  });

  it("shows general headlines (no symbol filter) and their empty state", async () => {
    const { unmount } = renderPage();
    const headlines = card("Top headlines");
    expect(await within(headlines).findByRole("list", { name: "News" })).toBeInTheDocument();
    expect(getNews).toHaveBeenCalledWith({ instrumentIds: [] });
    unmount();

    getNews.mockResolvedValue({ items: [] });
    renderPage();
    expect(
      await within(card("Top headlines")).findByText("No headlines right now."),
    ).toBeInTheDocument();
  });

  it("every control has an accessible name", async () => {
    const { container } = renderPage();
    await screen.findByText("Nonfarm Payrolls");
    await screen.findByRole("link", { name: "IWM: open the instrument page" });
    expect(unnamedControls(container)).toEqual([]);
  });
});
