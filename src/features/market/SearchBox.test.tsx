import { QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useParams } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { InstrumentCore } from "../../lib/types";
import { noMatchesText, SEARCH_DEBOUNCE_MS, SearchBox, searchShortcutLabel } from "./SearchBox";

vi.mock("../../lib/ipc", () => ({
  searchInstruments: vi.fn(),
}));

const search = vi.mocked(ipc.searchInstruments);

function inst(
  id: string,
  symbol: string,
  name: string,
  type: InstrumentCore["instrument_type"] = "COMMON_STOCK",
): InstrumentCore {
  return {
    id,
    symbol,
    name,
    instrument_type: type,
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
    tick_rules: [],
  };
}

const AAPL = inst("id-aapl", "AAPL", "Apple Inc.");
const AAPU = inst("id-aapu", "AAPU", "Direxion Daily AAPL Bull 2X");
const OSI = inst("id-osi", "AAPL  261217C00250000", "AAPL Dec 17 2026 250 Call", "OPTION");

function InstrumentStub() {
  const { id } = useParams();
  return <p data-testid="instrument-route">{id}</p>;
}

function renderSearch() {
  const client = createQueryClient();
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/portfolio"]}>
        <SearchBox />
        <button type="button">Elsewhere</button>
        <Routes>
          <Route path="/portfolio" element={<p>Portfolio</p>} />
          <Route path="/instrument/:id" element={<InstrumentStub />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

function setup() {
  return userEvent.setup({ advanceTimers: (ms) => vi.advanceTimersByTime(ms) });
}

async function flushDebounce() {
  await act(async () => {
    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS);
  });
}

describe("SearchBox", () => {
  beforeEach(() => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    search.mockReset();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("debounces typing by 200 ms and sends one search with the exact text", async () => {
    search.mockResolvedValue([AAPL]);
    // A clock that only moves when told, so the window is measured exactly.
    vi.useFakeTimers();
    renderSearch();
    const box = screen.getByRole("combobox", { name: "Search symbols" });

    fireEvent.change(box, { target: { value: "A" } });
    fireEvent.change(box, { target: { value: "AA" } });
    fireEvent.change(box, { target: { value: "AAPL  26" } });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS - 1);
    });
    expect(search).not.toHaveBeenCalled();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(1);
    });
    expect(search).toHaveBeenCalledTimes(1);
    expect(search).toHaveBeenCalledWith("AAPL  26");
  });

  it("shows symbol, name and type for up to 20 results; OSI symbols are kept exact", async () => {
    const many = Array.from({ length: 25 }, (_, i) => inst(`id-${i}`, `S${i}`, `Name ${i}`));
    search.mockResolvedValue([OSI, ...many]);
    const user = setup();
    renderSearch();
    await user.type(screen.getByRole("combobox"), "AAPL");
    await flushDebounce();

    const list = await screen.findByRole("listbox", { name: "Search results" });
    const options = within(list).getAllByRole("option");
    expect(options).toHaveLength(20);
    const first = options[0];
    const symbol = within(first).getByText("AAPL  261217C00250000", { normalizer: (s) => s });
    expect(symbol.textContent).toBe("AAPL  261217C00250000");
    expect(symbol.className).toContain("whitespace-pre");
    expect(symbol.className).toContain("font-num");
    expect(within(first).getByText("AAPL Dec 17 2026 250 Call")).toBeInTheDocument();
    expect(within(first).getByText("Option")).toBeInTheDocument();
    expect(within(options[1]).getByText("Stock")).toBeInTheDocument();
  });

  it("is keyboard navigable: arrows move, Enter opens /instrument/:id", async () => {
    search.mockResolvedValue([AAPL, AAPU]);
    const user = setup();
    renderSearch();
    const box = screen.getByRole("combobox");
    await user.type(box, "aap");
    await flushDebounce();
    await screen.findAllByRole("option");

    expect(box).toHaveAttribute("aria-expanded", "true");
    const [first, second] = screen.getAllByRole("option");
    expect(first).toHaveAttribute("aria-selected", "true");
    expect(box).toHaveAttribute("aria-activedescendant", first.id);

    await user.keyboard("{ArrowDown}");
    expect(second).toHaveAttribute("aria-selected", "true");
    expect(box).toHaveAttribute("aria-activedescendant", second.id);
    await user.keyboard("{ArrowDown}"); // wraps
    expect(first).toHaveAttribute("aria-selected", "true");
    await user.keyboard("{ArrowUp}"); // wraps back
    expect(second).toHaveAttribute("aria-selected", "true");

    await user.keyboard("{Enter}");
    expect(screen.getByTestId("instrument-route")).toHaveTextContent("id-aapu");
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(box).toHaveValue("");
  });

  it("Escape closes the popover", async () => {
    search.mockResolvedValue([AAPL]);
    const user = setup();
    renderSearch();
    const box = screen.getByRole("combobox");
    await user.type(box, "aapl");
    await flushDebounce();
    await screen.findByRole("listbox");

    await user.keyboard("{Escape}");
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
    expect(box).toHaveAttribute("aria-expanded", "false");
    expect(box).toHaveValue("aapl");
    // A second Escape clears the text.
    await user.keyboard("{Escape}");
    expect(box).toHaveValue("");
  });

  it("clicking a result opens it", async () => {
    search.mockResolvedValue([AAPL]);
    const user = setup();
    renderSearch();
    await user.type(screen.getByRole("combobox"), "apple");
    await flushDebounce();
    await user.click(await screen.findByRole("option"));
    expect(screen.getByTestId("instrument-route")).toHaveTextContent("id-aapl");
  });

  it("⌘K and Ctrl+K focus the search from anywhere", async () => {
    const user = setup();
    renderSearch();
    const box = screen.getByRole("combobox");
    await user.click(screen.getByRole("button", { name: "Elsewhere" }));
    expect(box).not.toHaveFocus();

    await user.keyboard("{Meta>}k{/Meta}");
    expect(box).toHaveFocus();

    await user.click(screen.getByRole("button", { name: "Elsewhere" }));
    await user.keyboard("{Control>}k{/Control}");
    expect(box).toHaveFocus();
  });

  it("⌘K leaves focus alone while an in-window modal dialog is open (P7-05)", async () => {
    const user = setup();
    renderSearch();
    const box = screen.getByRole("combobox");
    const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
    await user.click(elsewhere);
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "dialog");
    dialog.setAttribute("aria-modal", "true");
    document.body.appendChild(dialog);
    await user.keyboard("{Meta>}k{/Meta}");
    expect(box).not.toHaveFocus();
    expect(elsewhere).toHaveFocus();
    dialog.remove();
  });

  it("shows the empty state when nothing matches", async () => {
    search.mockResolvedValue([]);
    const user = setup();
    renderSearch();
    await user.type(screen.getByRole("combobox"), "zzzz");
    await flushDebounce();
    expect(await screen.findByText(noMatchesText("zzzz"))).toBeInTheDocument();
    // Enter with no results does nothing.
    await user.keyboard("{Enter}");
    expect(screen.getByText("Portfolio")).toBeInTheDocument();
  });

  it("shows the error with request ID and retries", async () => {
    search.mockRejectedValueOnce({
      kind: "rate_limited",
      message: "ClearStreet is rate limiting requests. Wait a moment, then try again.",
      requestId: "rid-9",
    });
    search.mockResolvedValueOnce([AAPL]);
    const user = setup();
    renderSearch();
    await user.type(screen.getByRole("combobox"), "aapl");
    await flushDebounce();

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("ClearStreet is rate limiting requests.");
    expect(alert).toHaveTextContent("rid-9");
    await user.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("option")).toHaveTextContent("AAPL");
    expect(search).toHaveBeenCalledTimes(2);
  });

  it("does not search for blank input", async () => {
    const user = setup();
    renderSearch();
    await user.type(screen.getByRole("combobox"), "   ");
    await flushDebounce();
    expect(search).not.toHaveBeenCalled();
    expect(screen.queryByRole("listbox")).not.toBeInTheDocument();
  });

  it("labels the shortcut per platform", () => {
    expect(searchShortcutLabel(true)).toBe("⌘K");
    expect(searchShortcutLabel(false)).toBe("Ctrl+K");
  });
});
