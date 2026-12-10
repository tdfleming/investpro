import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { snapshotKey } from "../../lib/events";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import { flushQuoteSubscriptions } from "../../lib/useQuotes";
import {
  AAPL_ID,
  AAPL_ITEM,
  ENTRIES,
  TSLA_CALL_ID,
  TSLA_CALL_OSI,
  detail,
  instrument,
  item,
  snap,
} from "./testData";
import { NO_SYMBOLS_TEXT, NO_WATCHLISTS_TEXT, WatchlistsPage } from "./WatchlistsPage";
import { unnamedControls } from "../../test/a11y";

vi.mock("../../lib/ipc", () => ({
  listWatchlists: vi.fn(),
  getWatchlist: vi.fn(),
  createWatchlist: vi.fn(),
  deleteWatchlist: vi.fn(),
  addWatchlistItem: vi.fn(),
  removeWatchlistItem: vi.fn(),
  searchInstruments: vi.fn(),
  setQuoteSubscriptions: vi.fn(() => Promise.resolve()),
}));

const m = {
  list: vi.mocked(ipc.listWatchlists),
  get: vi.mocked(ipc.getWatchlist),
  create: vi.mocked(ipc.createWatchlist),
  del: vi.mocked(ipc.deleteWatchlist),
  add: vi.mocked(ipc.addWatchlistItem),
  remove: vi.mocked(ipc.removeWatchlistItem),
  search: vi.mocked(ipc.searchInstruments),
};

function Location() {
  const loc = useLocation();
  return <p data-testid="location">{loc.pathname}</p>;
}

function renderAt(path: string) {
  const client = createQueryClient();
  const utils = render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[path]}>
        <Location />
        <Routes>
          <Route path="/watchlists" element={<WatchlistsPage />} />
          <Route path="/watchlists/:id" element={<WatchlistsPage />} />
          <Route path="/instrument/:id" element={<p>Instrument page</p>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { client, ...utils };
}

const location = () => screen.getByTestId("location").textContent;

describe("WatchlistsPage", () => {
  beforeEach(() => {
    for (const fn of Object.values(m)) fn.mockReset();
    vi.mocked(ipc.setQuoteSubscriptions).mockClear();
    m.list.mockResolvedValue(ENTRIES);
    m.get.mockImplementation((id: string) =>
      Promise.resolve(detail({ id, name: ENTRIES.find((e) => e.id === id)?.name ?? "Tech" })),
    );
  });

  it("shows skeletons while loading", () => {
    m.list.mockReturnValue(new Promise(() => {}));
    renderAt("/watchlists");
    expect(screen.getByRole("heading", { level: 1, name: "Watchlists" })).toBeInTheDocument();
    expect(screen.getByTestId("watchlists-loading")).toBeInTheDocument();
  });

  it("shows the empty state when there are no watchlists", async () => {
    m.list.mockResolvedValue([]);
    renderAt("/watchlists");
    expect(await screen.findByText(NO_WATCHLISTS_TEXT)).toBeInTheDocument();
    expect(m.get).not.toHaveBeenCalled();
  });

  it("shows the list error with request ID and retries", async () => {
    const user = userEvent.setup();
    m.list
      .mockRejectedValueOnce({
        kind: "network",
        message: "Couldn't reach ClearStreet.",
        requestId: "rid-1",
      })
      .mockResolvedValue(ENTRIES);
    renderAt("/watchlists");
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn't reach ClearStreet.");
    expect(alert).toHaveTextContent("rid-1");
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("link", { name: "Energy" })).toBeInTheDocument();
  });

  it("shows a watchlist error (e.g. deleted elsewhere) with Retry", async () => {
    m.get.mockRejectedValue({ kind: "api", message: "Watchlist not found", requestId: "rid-404" });
    renderAt("/watchlists/w2");
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Watchlist not found");
    expect(alert).toHaveTextContent("rid-404");
    expect(m.get).toHaveBeenCalledWith("w2");
  });

  it("shows the first watchlist's table with live quotes and exact OSI symbols", async () => {
    const { client } = renderAt("/watchlists");
    const table = await screen.findByRole("table", { name: "Watchlist Tech" });
    expect(m.get).toHaveBeenCalledWith("w1");
    expect(screen.getByRole("link", { name: "Tech" })).toHaveAttribute("aria-current", "page");

    const headers = within(table)
      .getAllByRole("columnheader")
      .map((h) => h.textContent);
    expect(headers).toEqual(["Symbol", "Last", "Chg", "Chg %", "Bid", "Ask", "Volume", "Actions"]);

    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows).toHaveLength(2);
    const osi = within(rows[1]).getByRole("link");
    expect(osi.textContent).toBe(TSLA_CALL_OSI);
    expect(osi.className).toContain("whitespace-pre");
    expect(osi.className).toContain("font-num");
    expect(within(rows[0]).getByRole("button", { name: "Trade AAPL" })).toBeDisabled();

    await act(async () => {
      await flushQuoteSubscriptions();
    });
    expect(ipc.setQuoteSubscriptions).toHaveBeenCalledWith("watchlist:w1", [AAPL_ID, TSLA_CALL_ID]);

    act(() => {
      client.setQueryData(snapshotKey(AAPL_ID), snap(AAPL_ID, "212.4800", "0.9707"));
    });
    await waitFor(() => expect(rows[0]).toHaveTextContent("212.48"));
    expect(rows[0]).toHaveTextContent("+2.04");
    expect(rows[0]).toHaveTextContent("+0.97%");
    expect(rows[0]).toHaveTextContent("212.40");
    expect(rows[0]).toHaveTextContent("212.52");
    expect(rows[0]).toHaveTextContent("51,234,567");
    // P7-05: every control on the populated screen has an accessible name.
    expect(unnamedControls()).toEqual([]);
  });

  it("shows a dash for an item without instrument detail", async () => {
    m.get.mockResolvedValue(detail({ items: [item("i9", null)] }));
    renderAt("/watchlists/w1");
    const table = await screen.findByRole("table", { name: "Watchlist Tech" });
    const row = within(table).getAllByRole("row")[1];
    expect(within(row).getAllByRole("cell")[0]).toHaveTextContent("—");
  });

  it("shows the empty state for a watchlist with no symbols", async () => {
    m.get.mockResolvedValue(detail({ items: [] }));
    renderAt("/watchlists/w1");
    expect(await screen.findByText(NO_SYMBOLS_TEXT)).toBeInTheDocument();
  });

  it("creates a watchlist and opens it", async () => {
    const user = userEvent.setup();
    const created = { id: "w3", name: "Growth", created_at: "2026-02-01T00:00:00Z" };
    m.create.mockResolvedValue(created);
    renderAt("/watchlists");
    await screen.findByRole("table", { name: "Watchlist Tech" });

    const create = screen.getByRole("button", { name: "Create" });
    expect(create).toBeDisabled();
    m.list.mockResolvedValue([...ENTRIES, created]);
    m.get.mockResolvedValue({ ...created, items: [] });
    await user.type(screen.getByLabelText("New watchlist"), "Growth");
    await user.click(create);

    expect(m.create).toHaveBeenCalledWith("Growth");
    await waitFor(() => expect(location()).toBe("/watchlists/w3"));
    expect(await screen.findByRole("link", { name: "Growth" })).toHaveAttribute(
      "aria-current",
      "page",
    );
    expect(m.get).toHaveBeenCalledWith("w3");
    expect(screen.getByLabelText("New watchlist")).toHaveValue("");
  });

  it("shows a create validation error on the name field", async () => {
    const user = userEvent.setup();
    m.create.mockRejectedValue({
      kind: "validation",
      message: "Some fields need attention.",
      details: { name: "Use at most 64 characters." },
    });
    renderAt("/watchlists");
    await user.type(await screen.findByLabelText("New watchlist"), "x");
    await user.click(screen.getByRole("button", { name: "Create" }));
    expect(await screen.findByText("Use at most 64 characters.")).toBeInTheDocument();
    expect(screen.getByLabelText("New watchlist")).toHaveAttribute("aria-invalid", "true");
  });

  it("deletes a watchlist after Rust's confirm and returns to the list", async () => {
    const user = userEvent.setup();
    m.del.mockResolvedValue(undefined);
    renderAt("/watchlists/w2");
    await screen.findByRole("table");
    m.list.mockResolvedValue([ENTRIES[0]]);
    await user.click(screen.getByRole("button", { name: "Delete watchlist" }));
    expect(m.del).toHaveBeenCalledWith("w2");
    await waitFor(() => expect(location()).toBe("/watchlists"));
    await waitFor(() => expect(screen.queryByRole("link", { name: "Energy" })).toBeNull());
  });

  it("does nothing when the user keeps the watchlist in the native dialog", async () => {
    const user = userEvent.setup();
    m.del.mockRejectedValue({ kind: "cancelled_by_user", message: "Cancelled. Nothing was sent." });
    renderAt("/watchlists/w1");
    await screen.findByRole("table");
    await user.click(screen.getByRole("button", { name: "Delete watchlist" }));
    expect(m.del).toHaveBeenCalledWith("w1");
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Delete watchlist" })).toBeEnabled(),
    );
    expect(screen.queryByRole("alert")).toBeNull();
    expect(location()).toBe("/watchlists/w1");
  });

  it("shows a delete error", async () => {
    const user = userEvent.setup();
    m.del.mockRejectedValue({ kind: "api", message: "Watchlist not found", requestId: "rid-d" });
    renderAt("/watchlists/w1");
    await screen.findByRole("table");
    await user.click(screen.getByRole("button", { name: "Delete watchlist" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Watchlist not found");
    expect(alert).toHaveTextContent("rid-d");
  });

  it("adds a symbol from the search by its instrument id", async () => {
    const user = userEvent.setup();
    const tsla = instrument({ id: "tsla-id", symbol: "TSLA", name: "Tesla, Inc." });
    m.search.mockResolvedValue([tsla]);
    m.add.mockResolvedValue(undefined);
    renderAt("/watchlists/w1");
    await screen.findByRole("table");

    m.get.mockResolvedValue(detail({ items: [AAPL_ITEM, item("i3", tsla)] }));
    await user.type(screen.getByRole("combobox", { name: "Add symbol" }), "TS");
    await user.click(await screen.findByRole("option", { name: /TSLA/ }));

    expect(m.search).toHaveBeenCalledWith("TS");
    expect(m.add).toHaveBeenCalledWith("w1", "tsla-id");
    expect(await screen.findByRole("link", { name: "TSLA" })).toBeInTheDocument();
    // Picking a result adds it; it doesn't navigate away.
    expect(location()).toBe("/watchlists/w1");
  });

  it("shows an add error such as a duplicate", async () => {
    const user = userEvent.setup();
    m.search.mockResolvedValue([instrument()]);
    m.add.mockRejectedValue({
      kind: "api",
      message: "That symbol is already in this watchlist.",
      requestId: "rid-409",
    });
    renderAt("/watchlists/w1");
    await screen.findByRole("table");
    await user.type(screen.getByRole("combobox", { name: "Add symbol" }), "AA");
    await user.click(await screen.findByRole("option", { name: /AAPL/ }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("That symbol is already in this watchlist.");
    expect(alert).toHaveTextContent("rid-409");
  });

  it("removes a symbol", async () => {
    const user = userEvent.setup();
    m.remove.mockResolvedValue(undefined);
    renderAt("/watchlists/w1");
    const table = await screen.findByRole("table");
    m.get.mockResolvedValue(detail({ items: [detail().items[1]] }));
    await user.click(within(table).getByRole("button", { name: "Remove AAPL" }));
    expect(m.remove).toHaveBeenCalledWith("w1", "i1");
    await waitFor(() => expect(screen.queryByRole("link", { name: "AAPL" })).toBeNull());
  });
});
