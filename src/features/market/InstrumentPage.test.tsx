import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Instrument } from "../../lib/types";
import { useTicketStore } from "../orders/useTicketStore";
import { useModeStore } from "../shell/modeStore";
import { borrowLine, instrumentBadges, instrumentPath } from "./instrument";
import { InstrumentPage } from "./InstrumentPage";

vi.mock("../../lib/ipc", () => ({
  getInstrument: vi.fn(),
  getBorrowRate: vi.fn(() => Promise.resolve(null)),
  setQuoteSubscriptions: vi.fn(() => Promise.resolve()),
  listWatchlists: vi.fn(() => Promise.resolve([])),
  addWatchlistItem: vi.fn(() => Promise.resolve()),
  getResearch: vi.fn(() => Promise.resolve({ kind: "fundamentals", data: null })),
  getNews: vi.fn(() => Promise.resolve({ items: [] })),
  openNewsLink: vi.fn(() => Promise.resolve()),
  // The Guided cards (their own tests: guided/*.test.tsx). Nothing here may ask the coach.
  guidedBroadFunds: vi.fn(() => Promise.resolve([])),
  guidedInstrumentFit: vi.fn(() => new Promise(() => {})),
  coachStatus: vi.fn(() => Promise.reject(new Error("off"))),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

const getInstrument = vi.mocked(ipc.getInstrument);

function instrument(overrides: Partial<Instrument> = {}): Instrument {
  return {
    id: "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b",
    symbol: "AAPL",
    name: "Apple Inc.",
    instrument_type: "COMMON_STOCK",
    venue: "XNAS",
    country_of_issue: "US",
    currency: "USD",
    is_tradable: true,
    is_fractionable: true,
    is_marginable: true,
    is_liquidation_only: false,
    is_new_issue: false,
    is_ptp: false,
    is_threshold_security: false,
    is_short_prohibited: false,
    easy_to_borrow: true,
    shortable_attribute: "EASY_TO_BORROW",
    previous_close: "208.10",
    tick_rules: [],
    ...overrides,
  };
}

/** Shows where the Guided Buy / Sell went (path + query). */
function TradeProbe() {
  const loc = useLocation();
  return <p>Trade page {loc.pathname + loc.search}</p>;
}

function renderAt(path: string) {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/instrument/:id" element={<InstrumentPage />} />
          <Route path="/orders" element={<p>Orders page</p>} />
          <Route path="/trade/:instrumentId" element={<TradeProbe />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("InstrumentPage", () => {
  // Braces matter: a returned function would be run (and awaited) as teardown.
  beforeEach(() => {
    getInstrument.mockReset();
    vi.mocked(ipc.getBorrowRate).mockReset().mockResolvedValue(null);
    vi.mocked(ipc.listWatchlists).mockResolvedValue([]);
    vi.mocked(ipc.addWatchlistItem).mockReset().mockResolvedValue(undefined);
  });

  it("shows a skeleton while loading", () => {
    getInstrument.mockReturnValue(new Promise(() => {}));
    const { container } = renderAt("/instrument/abc");
    expect(container.querySelectorAll("[data-skeleton]").length).toBeGreaterThan(0);
    expect(screen.getByRole("heading", { name: "Loading instrument" })).toBeInTheDocument();
  });

  it("shows the header with symbol, name, exchange and badges", async () => {
    getInstrument.mockResolvedValue(instrument());
    renderAt("/instrument/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");

    const title = await screen.findByRole("heading", { level: 1, name: "AAPL" });
    expect(title.className).toContain("font-num");
    expect(title.className).toContain("whitespace-pre");
    expect(screen.getByText("Apple Inc.")).toBeInTheDocument();
    // Friendly exchange name, not the raw MIC.
    expect(screen.getByText("NASDAQ")).toBeInTheDocument();
    expect(screen.queryByText("XNAS")).not.toBeInTheDocument();
    const badges = within(screen.getByRole("list", { name: "Attributes" })).getAllByRole(
      "listitem",
    );
    expect(badges.map((b) => b.textContent)).toEqual([
      "EASY TO BORROW",
      "MARGINABLE",
      "FRACTIONABLE",
    ]);
    expect(getInstrument).toHaveBeenCalledWith("0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");
    // Live quote block subscribes by the instrument's UUID; skeleton until a snapshot.
    expect(within(screen.getByTestId("quote-block")).getByLabelText("Quote")).toHaveAttribute(
      "aria-busy",
      "true",
    );
    expect(vi.mocked(ipc.setQuoteSubscriptions)).toHaveBeenCalledWith(
      "instrument:0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b",
      ["0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b"],
    );
    expect(screen.getByRole("button", { name: "Buy" })).toBeEnabled();
    expect(screen.getByRole("button", { name: "Option chain" })).toBeEnabled();
  });

  it("Buy / Sell open the order ticket pre-filled", async () => {
    useTicketStore.getState().reset();
    getInstrument.mockResolvedValue(instrument());
    renderAt("/instrument/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");
    await userEvent.click(await screen.findByRole("button", { name: "Sell" }));
    expect(await screen.findByText("Orders page")).toBeInTheDocument();
    expect(useTicketStore.getState().prefill).toMatchObject({
      symbol: "AAPL",
      instrumentId: "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b",
      side: "SELL",
    });
    useTicketStore.getState().reset();
  });

  it("B / S open the ticket as Buy / Sell when focus is not in an input (UI_SPEC §8)", async () => {
    useTicketStore.getState().reset();
    getInstrument.mockResolvedValue(instrument());
    const user = userEvent.setup();
    renderAt("/instrument/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");
    await screen.findByRole("button", { name: "Buy" });
    await user.keyboard("b");
    expect(await screen.findByText("Orders page")).toBeInTheDocument();
    expect(useTicketStore.getState().prefill).toMatchObject({ symbol: "AAPL", side: "BUY" });
    useTicketStore.getState().reset();
  });

  it("Guided mode: Buy / Sell and B / S open the Guided trade, never the Pro ticket", async () => {
    useTicketStore.getState().reset();
    useModeStore.getState().setState({
      mode: "guided",
      money: "real",
      canTurnOnPro: false,
      proBlockers: ["plan_not_accepted", "check_not_passed"],
      epoch: 0,
    });
    getInstrument.mockResolvedValue(instrument());
    const user = userEvent.setup();
    const { unmount } = renderAt("/instrument/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");
    await user.click(await screen.findByRole("button", { name: "Buy" }));
    expect(
      await screen.findByText("Trade page /trade/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b?side=buy"),
    ).toBeInTheDocument();
    unmount();

    renderAt("/instrument/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");
    await screen.findByRole("button", { name: "Sell" });
    // UI_SPEC §10.5: Pro-only ways out of the page are hidden.
    expect(screen.queryByRole("button", { name: "Option chain" })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Research" })).not.toBeInTheDocument();
    expect(screen.queryByRole("link", { name: /^All research/ })).not.toBeInTheDocument();
    await user.keyboard("s");
    expect(
      await screen.findByText("Trade page /trade/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b?side=sell"),
    ).toBeInTheDocument();
    expect(useTicketStore.getState().prefill).toBeNull();
    expect(useTicketStore.getState().batch).toEqual([]);
    expect(screen.queryByText("Orders page")).not.toBeInTheDocument();
  });

  it("Guided mode: options, OSI symbols and OTC stocks are view-only (no Buy / Sell, B / S inert)", async () => {
    const user = userEvent.setup();
    const cases: Partial<Instrument>[] = [
      { instrument_type: "OPTION", symbol: "AAPL  261218C00200000" },
      { instrument_type: "COMMON_STOCK", symbol: "AAPL  261218C00200000" },
      { venue: "OTCM", symbol: "ABCD" },
    ];
    for (const overrides of cases) {
      useTicketStore.getState().reset();
      useModeStore.getState().setState({
        mode: "guided",
        money: "real",
        canTurnOnPro: false,
        proBlockers: ["plan_not_accepted", "check_not_passed"],
        epoch: 0,
      });
      getInstrument.mockResolvedValue(instrument(overrides));
      const { unmount } = renderAt("/instrument/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");
      expect(await screen.findByTestId("guided-view-only")).toHaveTextContent(
        "Not available in Guided mode",
      );
      expect(screen.queryByRole("button", { name: "Buy" })).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: "Sell" })).not.toBeInTheDocument();
      await user.keyboard("b");
      await user.keyboard("s");
      expect(screen.queryByText(/Trade page/)).not.toBeInTheDocument();
      expect(screen.queryByText("Orders page")).not.toBeInTheDocument();
      expect(useTicketStore.getState().prefill).toBeNull();
      unmount();
    }
    // Pro mode is unchanged: an option still has Buy / Sell (the Pro ticket).
    useModeStore.getState().setState({
      mode: "pro",
      money: "real",
      canTurnOnPro: true,
      proBlockers: [],
      epoch: 1,
    });
    getInstrument.mockResolvedValue(
      instrument({ instrument_type: "OPTION", symbol: "AAPL  261218C00200000" }),
    );
    renderAt("/instrument/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");
    expect(await screen.findByRole("button", { name: "Buy" })).toBeInTheDocument();
    expect(screen.queryByTestId("guided-view-only")).not.toBeInTheDocument();
    // Leave the store as the previous test did, for the tests below.
    useModeStore.getState().setState({
      mode: "guided",
      money: "real",
      canTurnOnPro: false,
      proBlockers: ["plan_not_accepted", "check_not_passed"],
      epoch: 0,
    });
  });

  it("B / S do nothing while typing in an input or with a modifier", async () => {
    useTicketStore.getState().reset();
    getInstrument.mockResolvedValue(instrument());
    const user = userEvent.setup();
    renderAt("/instrument/0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");
    await screen.findByRole("button", { name: "Buy" });
    const input = document.createElement("input");
    document.body.appendChild(input);
    input.focus();
    await user.keyboard("bs");
    await user.keyboard("{Meta>}s{/Meta}{Control>}b{/Control}");
    input.blur();
    await user.keyboard("{Shift>}S{/Shift}");
    expect(useTicketStore.getState().prefill).toBeNull();
    expect(screen.queryByText("Orders page")).not.toBeInTheDocument();
    input.remove();
  });

  it("shows NYSE American as AMEX and an unknown MIC as given", async () => {
    getInstrument.mockResolvedValueOnce(instrument({ venue: "XASE" }));
    const { unmount } = renderAt("/instrument/AAPL");
    expect(await screen.findByText("AMEX")).toBeInTheDocument();
    unmount();
    getInstrument.mockResolvedValueOnce(instrument({ venue: "XLON" }));
    renderAt("/instrument/AAPL");
    expect(await screen.findByText("XLON")).toBeInTheDocument();
  });

  it("shows the borrow rate for an easy-to-borrow stock", async () => {
    getInstrument.mockResolvedValue(instrument());
    vi.mocked(ipc.getBorrowRate).mockResolvedValue("0.25");
    renderAt("/instrument/AAPL");
    expect(await screen.findByText("Easy to borrow · borrow rate 0.25%")).toBeInTheDocument();
    expect(ipc.getBorrowRate).toHaveBeenCalledWith("0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");
  });

  it("omits the rate part when there is no borrow rate", async () => {
    getInstrument.mockResolvedValue(instrument({ shortable_attribute: "HARD_TO_BORROW" }));
    renderAt("/instrument/AAPL");
    await screen.findByRole("heading", { level: 1, name: "AAPL" });
    expect(await screen.findByTestId("borrow-line")).toHaveTextContent(/^Hard to borrow$/);
  });

  it("shows no borrow line or rate call when not shortable or unknown", async () => {
    getInstrument.mockResolvedValueOnce(instrument({ shortable_attribute: "NOT_SHORTABLE" }));
    const { unmount } = renderAt("/instrument/AAPL");
    await screen.findByRole("heading", { level: 1, name: "AAPL" });
    expect(screen.queryByTestId("borrow-line")).not.toBeInTheDocument();
    unmount();
    getInstrument.mockResolvedValueOnce(instrument({ shortable_attribute: null }));
    renderAt("/instrument/AAPL");
    await screen.findByRole("heading", { level: 1, name: "AAPL" });
    expect(screen.queryByTestId("borrow-line")).not.toBeInTheDocument();
    expect(ipc.getBorrowRate).not.toHaveBeenCalled();
  });

  it("keeps an OSI symbol from the URL exact, both spaces included", async () => {
    const osi = "TSLA  270115C00250000";
    getInstrument.mockResolvedValue(
      instrument({
        id: osi,
        symbol: osi,
        instrument_type: "OPTION",
        is_marginable: false,
        is_fractionable: false,
        shortable_attribute: "NOT_SHORTABLE",
      }),
    );
    renderAt(instrumentPath(osi));
    expect(await screen.findByText("NOT SHORTABLE")).toBeInTheDocument();
    const title = screen.getByRole("heading", { level: 1 });
    expect(title.textContent).toBe(osi);
    expect(getInstrument).toHaveBeenCalledWith(osi);
    expect(screen.queryByRole("button", { name: "Option chain" })).not.toBeInTheDocument();
  });

  it("shows the error with request ID and retries", async () => {
    getInstrument.mockRejectedValueOnce({
      kind: "api",
      message: "Instrument not found",
      requestId: "rid-404",
    });
    getInstrument.mockResolvedValueOnce(instrument());
    const user = userEvent.setup();
    renderAt("/instrument/NOPE");

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Instrument not found");
    expect(alert).toHaveTextContent("rid-404");
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("heading", { level: 1, name: "AAPL" })).toBeInTheDocument();
  });

  it("has Overview, News and Events tabs keyed by the instrument UUID", async () => {
    const id = "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b";
    getInstrument.mockResolvedValue(instrument());
    vi.mocked(ipc.getResearch).mockResolvedValue({ kind: "fundamentals", data: null });
    vi.mocked(ipc.getNews).mockResolvedValue({
      items: [
        {
          instruments: [{ instrument_id: id, name: "Apple Inc.", symbol: "AAPL" }],
          news_type: "NEWS",
          published_at: "2025-10-31T14:30:00Z",
          publisher: "Reuters",
          site: "reuters.com",
          text: null,
          title: "Apple announces new hardware lineup",
          url: "https://example.com/news/1",
        },
      ],
    });
    const user = userEvent.setup();
    // Opened by ticker: research and news still use the UUID.
    renderAt("/instrument/AAPL");

    const tabs = await screen.findByRole("tablist", { name: "Instrument details" });
    expect(
      within(tabs)
        .getAllByRole("tab")
        .map((t) => t.textContent),
    ).toEqual(["Overview", "News", "Events"]);
    expect(
      await screen.findByText("ClearStreet has no fundamentals for this instrument."),
    ).toBeInTheDocument();
    expect(vi.mocked(ipc.getResearch)).toHaveBeenCalledWith(id, "fundamentals");

    await user.click(within(tabs).getByRole("tab", { name: "News" }));
    expect(
      await screen.findByRole("button", { name: /Apple announces new hardware lineup/ }),
    ).toBeInTheDocument();
    expect(vi.mocked(ipc.getNews)).toHaveBeenCalledWith({ instrumentIds: [id] });
  });
});

describe("borrowLine", () => {
  it("formats the percent string without parsing it to a number", () => {
    expect(borrowLine(instrument(), "0.25")).toBe("Easy to borrow · borrow rate 0.25%");
    expect(borrowLine(instrument(), "0.1250")).toBe("Easy to borrow · borrow rate 0.125%");
    expect(borrowLine(instrument(), "12")).toBe("Easy to borrow · borrow rate 12.00%");
    expect(borrowLine(instrument(), null)).toBe("Easy to borrow");
    expect(borrowLine(instrument(), "n/a")).toBe("Easy to borrow");
  });

  it("is null when the stock isn't shortable", () => {
    expect(borrowLine(instrument({ is_short_prohibited: true }), "0.25")).toBeNull();
    expect(borrowLine(instrument({ shortable_attribute: "NOT_SHORTABLE" }), "0.25")).toBeNull();
    expect(borrowLine(instrument({ shortable_attribute: null }), "0.25")).toBeNull();
    expect(borrowLine(instrument({ instrument_type: "OPTION" }), "0.25")).toBeNull();
  });
});

describe("instrumentBadges", () => {
  it("maps shortability per UI_SPEC §5.5", () => {
    const labels = (o: Partial<Instrument>) => instrumentBadges(instrument(o)).map((b) => b.label);
    expect(
      labels({
        shortable_attribute: "HARD_TO_BORROW",
        is_marginable: false,
        is_fractionable: false,
      }),
    ).toEqual(["HARD TO BORROW"]);
    expect(labels({ is_short_prohibited: true })[0]).toBe("NOT SHORTABLE");
    expect(labels({ shortable_attribute: null, is_marginable: false })).toEqual(["FRACTIONABLE"]);
    expect(instrumentBadges(instrument())[0].tone).toBe("gain");
  });

  it("disables Add to watchlist until a watchlist exists", async () => {
    getInstrument.mockResolvedValue(instrument());
    renderAt("/instrument/AAPL");
    const button = await screen.findByRole("button", { name: "Add to watchlist" });
    expect(button).toBeDisabled();
  });

  it("adds the instrument by UUID to the chosen watchlist", async () => {
    getInstrument.mockResolvedValue(instrument());
    vi.mocked(ipc.listWatchlists).mockResolvedValue([
      { id: "w1", name: "Tech", created_at: "2026-01-01T00:00:00Z" },
      { id: "w2", name: "Energy", created_at: "2026-01-02T00:00:00Z" },
    ]);
    const user = userEvent.setup();
    renderAt("/instrument/AAPL");
    const select = await screen.findByRole("combobox", { name: "Watchlist" });
    await user.selectOptions(select, "w2");
    await user.click(screen.getByRole("button", { name: "Add to watchlist" }));
    expect(ipc.addWatchlistItem).toHaveBeenCalledWith("w2", "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b");
    expect(await screen.findByRole("status")).toHaveTextContent("Added to Energy.");
  });
});
