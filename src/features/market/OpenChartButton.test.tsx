import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Instrument } from "../../lib/types";
import { instrumentPath } from "./instrument";
import { InstrumentPage } from "./InstrumentPage";

vi.mock("../../lib/ipc", () => ({
  getInstrument: vi.fn(),
  openChartWindow: vi.fn(),
  setQuoteSubscriptions: vi.fn(() => Promise.resolve()),
  listWatchlists: vi.fn(() => Promise.resolve([])),
  getResearch: vi.fn(() => Promise.resolve({ kind: "fundamentals", data: null })),
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

const getInstrument = vi.mocked(ipc.getInstrument);
const openChartWindow = vi.mocked(ipc.openChartWindow);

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
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("Open chart button", () => {
  beforeEach(() => {
    getInstrument.mockReset();
    openChartWindow.mockReset();
  });

  it("opens the chart window with the symbol and exchange", async () => {
    getInstrument.mockResolvedValue(instrument());
    openChartWindow.mockResolvedValue(undefined);
    const user = userEvent.setup();
    renderAt("/instrument/AAPL");

    const button = await screen.findByRole("button", { name: "Open chart" });
    expect(button).toBeEnabled();
    await user.click(button);
    expect(openChartWindow).toHaveBeenCalledTimes(1);
    expect(openChartWindow).toHaveBeenCalledWith("AAPL", "XNAS");
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("passes an option's OSI symbol exactly (Rust opens the underlying)", async () => {
    const osi = "TSLA  270115C00250000";
    getInstrument.mockResolvedValue(
      instrument({ id: osi, symbol: osi, instrument_type: "OPTION", venue: "BATO" }),
    );
    openChartWindow.mockResolvedValue(undefined);
    const user = userEvent.setup();
    renderAt(instrumentPath(osi));

    await user.click(await screen.findByRole("button", { name: "Open chart" }));
    expect(openChartWindow).toHaveBeenCalledWith(osi, "BATO");
  });

  it("shows the error if the window can't be opened", async () => {
    getInstrument.mockResolvedValue(instrument());
    openChartWindow.mockRejectedValue({
      kind: "internal",
      message: "Couldn't open the chart window.",
    });
    const user = userEvent.setup();
    renderAt("/instrument/AAPL");

    await user.click(await screen.findByRole("button", { name: "Open chart" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Couldn't open the chart window.");
    expect(screen.getByRole("button", { name: "Open chart" })).toBeEnabled();
  });
});
