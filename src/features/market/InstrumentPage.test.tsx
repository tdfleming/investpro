import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Instrument } from "../../lib/types";
import { useTicketStore } from "../orders/useTicketStore";
import { instrumentBadges, instrumentPath } from "./instrument";
import { InstrumentPage } from "./InstrumentPage";

vi.mock("../../lib/ipc", () => ({
  getInstrument: vi.fn(),
  setQuoteSubscriptions: vi.fn(() => Promise.resolve()),
  listWatchlists: vi.fn(() => Promise.resolve([])),
  addWatchlistItem: vi.fn(() => Promise.resolve()),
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

function renderAt(path: string) {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/instrument/:id" element={<InstrumentPage />} />
          <Route path="/orders" element={<p>Orders page</p>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("InstrumentPage", () => {
  // Braces matter: a returned function would be run (and awaited) as teardown.
  beforeEach(() => {
    getInstrument.mockReset();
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
    expect(screen.getByText("XNAS")).toBeInTheDocument();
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
