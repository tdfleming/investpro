import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes, useParams } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createQueryClient } from "../../lib/queryClient";
import type { OptionPositionRow, OptionPositions, Position } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { useSessionStore } from "../shell/sessionStore";
import { DIALOG_TITLE } from "./InstructionDialog";
import { LIST_TITLE } from "./InstructionsList";
import {
  daysText,
  NO_OPTION_POSITIONS_TEXT,
  OptionsPage,
  POSITIONS_TITLE,
  PRICES_UNAVAILABLE_TITLE,
  SEARCH_LABEL,
  UNPRICED_LABEL,
  UPCOMING_EMPTY_TEXT,
  UPCOMING_TITLE,
} from "./OptionsPage";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

type Handler = (args: Record<string, unknown> | undefined) => Promise<unknown>;
let handlers: Record<string, Handler> = {};
const invoke = vi.fn((cmd: string, args?: Record<string, unknown>) => {
  const h = handlers[cmd];
  return h ? h(args) : Promise.resolve(undefined);
});
vi.mock("@tauri-apps/api/core", () => ({
  invoke: (cmd: string, args?: Record<string, unknown>) => invoke(cmd, args),
}));

const TSLA = "d4d5d6d7-e4e5-f4f5-a4a5-a6a7a8a9aaab";
const ITM_CALL = "TSLA  261211C00245000";
const SHORT_PUT = "TSLA  261214P00250000";
const LATER_CALL = "TSLA  270115C00250000";
/** Accessible names collapse runs of spaces; the DOM text and aria-label stay exact. */
const an = (s: string) => s.replace(/\s+/g, " ");

function position(id: string, symbol: string, qty: string, long: boolean): Position {
  return {
    account_id: 19816,
    instrument_id: id,
    instrument_type: "OPTION",
    symbol,
    position_type: long ? "LONG" : "SHORT",
    quantity: qty,
    available_quantity: qty,
    market_value: "800.00",
    avg_price: "3.50",
    instrument_price: "4.00",
    unrealized_pnl: "100.00",
    unrealized_pnl_pct: "14.2857",
    underlying_instrument_id: TSLA,
    underlying_instrument_type: "COMMON_STOCK",
  };
}

function row(p: Position, r: Partial<Omit<OptionPositionRow, "position">> = {}): OptionPositionRow {
  return {
    position: p,
    expiry: null,
    optionType: null,
    strike: null,
    daysToExpiry: null,
    upcoming: false,
    underlyingPrice: null,
    moneyness: null,
    unpriced: false,
    ...r,
  };
}

const DATA: OptionPositions = {
  today: "2026-12-09",
  pricesUnavailable: false,
  positions: [
    row(position("c245", ITM_CALL, "2", true), {
      expiry: "2026-12-11",
      optionType: "CALL",
      strike: "245.000",
      daysToExpiry: 2,
      upcoming: true,
      underlyingPrice: "247.50",
      moneyness: "ITM",
    }),
    row(position("p250", SHORT_PUT, "-1", false), {
      expiry: "2026-12-14",
      optionType: "PUT",
      strike: "250.000",
      daysToExpiry: 5,
      upcoming: true,
      underlyingPrice: "247.50",
      moneyness: "ITM",
    }),
    row(position("c250", LATER_CALL, "1", true), {
      expiry: "2027-01-15",
      optionType: "CALL",
      strike: "250.000",
      daysToExpiry: 37,
    }),
  ],
};

const READ_ONLY_COMMANDS = new Set([
  "get_option_positions",
  "list_option_instructions",
  "search_instruments",
]);

function ChainStub() {
  const { underlyingId } = useParams();
  return <p>Chain for {underlyingId}</p>;
}

function renderPage() {
  const client = createQueryClient();
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/options"]}>
        <Routes>
          <Route path="/options" element={<OptionsPage />} />
          <Route path="/options/:underlyingId" element={<ChainStub />} />
          <Route path="/instrument/:id" element={<p>Instrument page</p>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

function card(title: string): HTMLElement {
  return screen.getByRole("region", { name: title });
}

describe("OptionsPage", () => {
  beforeEach(() => {
    invoke.mockClear();
    handlers = {
      get_option_positions: () => Promise.resolve(DATA),
      list_option_instructions: () => Promise.resolve({ remote: [], localRejected: [] }),
    };
    useSessionStore.getState().setSession({
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [19816],
      selectedAccountId: 19816,
    });
  });
  afterEach(() => {
    useSessionStore.getState().setSession(null);
  });

  it("shows skeleton rows while loading", () => {
    handlers.get_option_positions = () => new Promise(() => {});
    renderPage();
    expect(screen.getByRole("heading", { level: 1, name: "Options" })).toBeInTheDocument();
    expect(screen.getByTestId("upcoming-loading")).toBeInTheDocument();
    expect(screen.getByTestId("option-positions-loading")).toBeInTheDocument();
  });

  it("flags upcoming expiries from Rust's moneyness and lists every held contract exactly", async () => {
    renderPage();
    const upcoming = card(UPCOMING_TITLE);
    await within(upcoming).findByText(ITM_CALL, { normalizer: (s) => s });
    const upTable = within(upcoming).getByRole("table", { name: UPCOMING_TITLE });
    // Only the two contracts expiring within 7 days.
    expect(within(upTable).getAllByRole("row")).toHaveLength(3);
    expect(within(upTable).queryByText(LATER_CALL, { normalizer: (s) => s })).toBeNull();
    expect(within(upTable).getAllByText("ITM")).toHaveLength(2);
    expect(within(upTable).getByText("In 2 days")).toBeInTheDocument();
    expect(within(upTable).getByText("Dec 11, 2026")).toBeInTheDocument();
    expect(within(upTable).getAllByText("247.50")).toHaveLength(2);

    const held = within(card(POSITIONS_TITLE)).getByRole("table", { name: POSITIONS_TITLE });
    expect(within(held).getAllByRole("row")).toHaveLength(4);
    for (const osi of [ITM_CALL, SHORT_PUT, LATER_CALL]) {
      const el = within(held).getByText(osi, { normalizer: (s) => s });
      expect(el.textContent).toBe(osi);
      expect(el.className).toContain("whitespace-pre");
      expect(el.className).toContain("font-num");
    }
    expect(within(held).getAllByText("250.00")).toHaveLength(2);
    expect(within(held).getByText("Jan 15, 2027")).toBeInTheDocument();
    // Long contracts get the instruction button; the short put doesn't.
    expect(
      within(held).getByRole("button", { name: `Instruction for ${an(ITM_CALL)}` }),
    ).toBeVisible();
    expect(
      within(held).getByRole("button", { name: `Instruction for ${an(LATER_CALL)}` }),
    ).toBeVisible();
    expect(
      within(held).queryByRole("button", { name: `Instruction for ${an(SHORT_PUT)}` }),
    ).toBeNull();

    expect(screen.getByRole("region", { name: LIST_TITLE })).toBeInTheDocument();
    expect(unnamedControls(document.body)).toEqual([]);
  });

  it("opens the existing instruction dialog and sends nothing by itself", async () => {
    const user = userEvent.setup();
    renderPage();
    const held = await screen.findByRole("table", { name: POSITIONS_TITLE });
    await user.click(within(held).getByRole("button", { name: `Instruction for ${an(ITM_CALL)}` }));
    expect(await screen.findByRole("dialog", { name: DIALOG_TITLE })).toBeInTheDocument();
    // The click didn't also open the row.
    expect(screen.queryByText(/Chain for/)).toBeNull();
    for (const [cmd] of invoke.mock.calls) expect(READ_ONLY_COMMANDS).toContain(cmd);
  });

  it("row click opens the underlying's option chain", async () => {
    const user = userEvent.setup();
    renderPage();
    const held = await screen.findByRole("table", { name: POSITIONS_TITLE });
    await user.click(
      within(held).getByRole("row", { name: `${an(LATER_CALL)}, open option chain` }),
    );
    expect(await screen.findByText(`Chain for ${TSLA}`)).toBeInTheDocument();
  });

  it("underlying search navigates to /options/:underlyingId", async () => {
    handlers.search_instruments = () =>
      Promise.resolve([
        {
          id: TSLA,
          symbol: "TSLA",
          name: "Tesla, Inc.",
          instrument_type: "COMMON_STOCK",
          venue: "XNAS",
          country_of_issue: "US",
          currency: "USD",
        },
      ]);
    const user = userEvent.setup();
    renderPage();
    await user.type(screen.getByRole("combobox", { name: SEARCH_LABEL }), "TSLA");
    const list = await screen.findByRole("listbox", { name: "Search results" });
    await user.click(within(list).getAllByRole("option")[0]);
    expect(await screen.findByText(`Chain for ${TSLA}`)).toBeInTheDocument();
  });

  it("empty: no option positions", async () => {
    handlers.get_option_positions = () =>
      Promise.resolve({ today: "2026-12-09", positions: [], pricesUnavailable: false });
    renderPage();
    expect(await screen.findByText(NO_OPTION_POSITIONS_TEXT)).toBeInTheDocument();
    expect(screen.getByText(UPCOMING_EMPTY_TEXT)).toBeInTheDocument();
  });

  it("says when underlying prices are missing instead of implying out of the money", async () => {
    handlers.get_option_positions = () =>
      Promise.resolve({
        ...DATA,
        pricesUnavailable: true,
        positions: DATA.positions.map((r) => ({
          ...r,
          moneyness: null,
          underlyingPrice: null,
          unpriced: r.upcoming,
        })),
      });
    renderPage();
    expect(await screen.findByText(PRICES_UNAVAILABLE_TITLE)).toBeInTheDocument();
    const table = within(card(UPCOMING_TITLE)).getByRole("table");
    expect(within(table).getAllByText(UNPRICED_LABEL)).toHaveLength(2);
  });

  it("an unpriced row gets its own badge and the callout; a priced far-OTM row shows —", async () => {
    const FAR_OTM = "TSLA  261211C00400000";
    const NO_UNDERLYING = "TSLA  261211C00240000";
    handlers.get_option_positions = () =>
      Promise.resolve({
        today: "2026-12-09",
        pricesUnavailable: false,
        positions: [
          row(position("c400", FAR_OTM, "1", true), {
            expiry: "2026-12-11",
            optionType: "CALL",
            strike: "400.000",
            daysToExpiry: 2,
            upcoming: true,
            underlyingPrice: "247.50",
          }),
          row(
            { ...position("c240", NO_UNDERLYING, "1", true), underlying_instrument_id: null },
            {
              expiry: "2026-12-11",
              optionType: "CALL",
              strike: "240.000",
              daysToExpiry: 2,
              upcoming: true,
              unpriced: true,
            },
          ),
        ],
      });
    renderPage();
    expect(await screen.findByText(PRICES_UNAVAILABLE_TITLE)).toBeInTheDocument();
    const rows = within(within(card(UPCOMING_TITLE)).getByRole("table")).getAllByRole("row");
    const rowFor = (osi: string) => {
      const r = rows.find((tr) => tr.textContent?.includes(osi));
      if (!r) throw new Error(`no row for ${osi}`);
      return r;
    };
    expect(within(rowFor(NO_UNDERLYING)).getByText(UNPRICED_LABEL)).toBeInTheDocument();
    expect(within(rowFor(FAR_OTM)).queryByText(UNPRICED_LABEL)).toBeNull();
    expect(within(rowFor(FAR_OTM)).getAllByText("—").length).toBeGreaterThan(0);
  });

  it("error: message, request ID and Retry", async () => {
    let calls = 0;
    handlers.get_option_positions = () => {
      calls += 1;
      return Promise.reject({
        kind: "network",
        message: "Couldn't reach ClearStreet.",
        requestId: "req-9",
      });
    };
    const user = userEvent.setup();
    renderPage();
    const upcoming = card(UPCOMING_TITLE);
    expect(await within(upcoming).findByText("Couldn't reach ClearStreet.")).toBeInTheDocument();
    expect(within(upcoming).getByText("req-9")).toBeInTheDocument();
    const before = calls;
    await user.click(within(upcoming).getByRole("button", { name: "Retry" }));
    await waitFor(() => expect(calls).toBeGreaterThan(before));
  });
});

describe("daysText", () => {
  it("reads Rust's New York day count", () => {
    expect(daysText(null)).toBe("");
    expect(daysText(-1)).toBe("Expired");
    expect(daysText(0)).toBe("Today");
    expect(daysText(1)).toBe("Tomorrow");
    expect(daysText(7)).toBe("In 7 days");
  });
});
