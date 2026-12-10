import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { snapshotKey } from "../../lib/events";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Settings } from "../../lib/types";
import { flushQuoteSubscriptions } from "../../lib/useQuotes";
import {
  AAPL_ID,
  ENTRIES,
  TSLA_CALL_ID,
  TSLA_CALL_OSI,
  detail,
  instrument,
  item,
  snap,
} from "../watchlists/testData";
import { NO_WATCHLIST_TEXT, RAIL_WATCHLIST_ROWS, RightRail, noSymbolsInText } from "./RightRail";
import { unnamedControls } from "../../test/a11y";

vi.mock("../../lib/ipc", () => ({
  getExecutions: vi.fn(() => Promise.resolve({ items: [] })),
  listWatchlists: vi.fn(),
  getWatchlist: vi.fn(),
  getSettings: vi.fn(),
  updateSettings: vi.fn(),
  setQuoteSubscriptions: vi.fn(() => Promise.resolve()),
}));

const SETTINGS: Settings = {
  density: "compact",
  defaultOrderType: "LIMIT",
  defaultTif: "DAY",
  notificationsAlerts: true,
  notificationsExpiry: true,
  trayMode: false,
  omniDockWidth: 460,
  safetyTourSeen: true,
};

/** getWatchlist answering per id from ENTRIES. */
function detailsById(id: string) {
  const entry = ENTRIES.find((w) => w.id === id) ?? ENTRIES[0];
  return Promise.resolve(detail({ ...entry }));
}

function renderRail() {
  const client = createQueryClient();
  const utils = render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/portfolio"]}>
        <Routes>
          <Route path="/portfolio" element={<RightRail accountId={19816} enabled />} />
          <Route path="/watchlists/:id" element={<p>Watchlist page</p>} />
          <Route path="/watchlists" element={<p>Watchlists page</p>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { client, ...utils };
}

describe("RightRail watchlist", () => {
  beforeEach(() => {
    vi.mocked(ipc.listWatchlists).mockReset();
    vi.mocked(ipc.getWatchlist).mockReset();
    vi.mocked(ipc.getSettings).mockReset().mockResolvedValue(SETTINGS);
    vi.mocked(ipc.updateSettings)
      .mockReset()
      .mockImplementation((patch) => Promise.resolve({ ...SETTINGS, ...patch }));
    vi.mocked(ipc.setQuoteSubscriptions).mockClear();
  });

  it("opens on the saved watchlist and saves a new choice", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.listWatchlists).mockResolvedValue(ENTRIES);
    vi.mocked(ipc.getWatchlist).mockImplementation(detailsById);
    vi.mocked(ipc.getSettings).mockResolvedValue({ ...SETTINGS, railWatchlistId: "w2" });
    renderRail();

    expect(await screen.findByRole("list", { name: "Watchlist Energy" })).toBeInTheDocument();
    const select = screen.getByRole("combobox", { name: "Choose watchlist" });
    expect(select).toHaveValue("w2");
    expect(ipc.getWatchlist).not.toHaveBeenCalledWith("w1");

    await user.selectOptions(select, "w1");
    expect(await screen.findByRole("list", { name: "Watchlist Tech" })).toBeInTheDocument();
    expect(ipc.updateSettings).toHaveBeenCalledWith({ railWatchlistId: "w1" });
    expect(screen.getByRole("link", { name: "View all" })).toHaveAttribute(
      "href",
      "/watchlists/w1",
    );
  });

  it("falls back to the first watchlist when the saved one was deleted", async () => {
    vi.mocked(ipc.listWatchlists).mockResolvedValue(ENTRIES);
    vi.mocked(ipc.getWatchlist).mockImplementation(detailsById);
    vi.mocked(ipc.getSettings).mockResolvedValue({ ...SETTINGS, railWatchlistId: "gone" });
    renderRail();
    expect(await screen.findByRole("list", { name: "Watchlist Tech" })).toBeInTheDocument();
    expect(screen.getByRole("combobox", { name: "Choose watchlist" })).toHaveValue("w1");
    expect(ipc.updateSettings).not.toHaveBeenCalled();
  });

  it("falls back to the first watchlist when settings can't be read", async () => {
    vi.mocked(ipc.listWatchlists).mockResolvedValue(ENTRIES);
    vi.mocked(ipc.getWatchlist).mockImplementation(detailsById);
    vi.mocked(ipc.getSettings).mockRejectedValue({ kind: "internal", message: "nope" });
    renderRail();
    expect(await screen.findByRole("list", { name: "Watchlist Tech" })).toBeInTheDocument();
  });

  it("shows no picker and reads no settings with a single watchlist", async () => {
    vi.mocked(ipc.listWatchlists).mockResolvedValue([ENTRIES[0]]);
    vi.mocked(ipc.getWatchlist).mockImplementation(detailsById);
    renderRail();
    expect(await screen.findByRole("list", { name: "Watchlist Tech" })).toBeInTheDocument();
    expect(screen.queryByRole("combobox")).not.toBeInTheDocument();
    expect(screen.getByText("Tech")).toBeInTheDocument();
    expect(ipc.getSettings).not.toHaveBeenCalled();
  });

  it("shows a skeleton while loading", () => {
    vi.mocked(ipc.listWatchlists).mockReturnValue(new Promise(() => {}));
    renderRail();
    expect(screen.getByTestId("rail-watchlist-loading")).toBeInTheDocument();
  });

  it("shows the empty state with a link to watchlists", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.listWatchlists).mockResolvedValue([]);
    renderRail();
    expect(await screen.findByText(NO_WATCHLIST_TEXT)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Go to watchlists" }));
    expect(screen.getByText("Watchlists page")).toBeInTheDocument();
  });

  it("shows an error with request ID and retries", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.listWatchlists)
      .mockRejectedValueOnce({
        kind: "server",
        message: "ClearStreet had a problem.",
        requestId: "rid-9",
      })
      .mockResolvedValue([]);
    renderRail();
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("rid-9");
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByText(NO_WATCHLIST_TEXT)).toBeInTheDocument();
  });

  it("shows the first watchlist with live quotes and exact OSI symbols", async () => {
    vi.mocked(ipc.listWatchlists).mockResolvedValue(ENTRIES);
    vi.mocked(ipc.getWatchlist).mockResolvedValue(detail());
    const { client } = renderRail();

    const list = await screen.findByRole("list", { name: "Watchlist Tech" });
    expect(ipc.getWatchlist).toHaveBeenCalledWith("w1");
    const rows = within(list).getAllByRole("listitem");
    expect(rows).toHaveLength(2);
    const osi = within(rows[1]).getByRole("link");
    expect(osi.textContent).toBe(TSLA_CALL_OSI);
    expect(osi.className).toContain("whitespace-pre");
    expect(osi.className).toContain("font-num");

    await act(async () => {
      await flushQuoteSubscriptions();
    });
    expect(ipc.setQuoteSubscriptions).toHaveBeenCalledWith("dashboard-watchlist:w1", [
      AAPL_ID,
      TSLA_CALL_ID,
    ]);

    act(() => {
      client.setQueryData(snapshotKey(AAPL_ID), snap(AAPL_ID, "212.4800", "0.9707"));
    });
    await waitFor(() => expect(rows[0]).toHaveTextContent("212.48"));
    expect(rows[0]).toHaveTextContent("+0.97%");
    expect(rows[1]).toHaveTextContent("—");
    expect(screen.getByRole("link", { name: "View all" })).toHaveAttribute(
      "href",
      "/watchlists/w1",
    );
    // P7-05: every control on the populated screen has an accessible name.
    expect(unnamedControls()).toEqual([]);
  });

  it(`shows at most ${RAIL_WATCHLIST_ROWS} rows`, async () => {
    const items = Array.from({ length: 12 }, (_, i) =>
      item(`i${i}`, instrument({ id: `id-${i}`, symbol: `SYM${i}` })),
    );
    vi.mocked(ipc.listWatchlists).mockResolvedValue(ENTRIES);
    vi.mocked(ipc.getWatchlist).mockResolvedValue(detail({ items }));
    renderRail();
    const list = await screen.findByRole("list", { name: "Watchlist Tech" });
    expect(within(list).getAllByRole("listitem")).toHaveLength(RAIL_WATCHLIST_ROWS);
  });

  it("says so when the first watchlist has no symbols", async () => {
    vi.mocked(ipc.listWatchlists).mockResolvedValue(ENTRIES);
    vi.mocked(ipc.getWatchlist).mockResolvedValue(detail({ items: [] }));
    renderRail();
    expect(await screen.findByText(noSymbolsInText("Tech"))).toBeInTheDocument();
  });
});
