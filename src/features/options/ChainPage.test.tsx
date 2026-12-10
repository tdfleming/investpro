import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useMarketDataUpdates } from "../../lib/events";
import { createQueryClient } from "../../lib/queryClient";
import type { MarketDataSnapshot, OptionChain, OptionsContract } from "../../lib/types";
import { flushQuoteSubscriptions } from "../../lib/useQuotes";
import {
  buildRows,
  ChainPage,
  chainSubscriptionIds,
  fmtExpiry,
  isItm,
  IV_WITHHELD_TEXT,
  NO_CONTRACTS_TEXT,
  NO_EXPIRIES_TEXT,
  VISIBLE_ROWS_DEBOUNCE_MS,
} from "./ChainPage";
import { useTicketStore } from "../orders/useTicketStore";
import { useSessionStore } from "../shell/sessionStore";
import type { Position } from "../../lib/types";
import { DIALOG_TITLE } from "./InstructionDialog";
import { unnamedControls } from "../../test/a11y";

type Listener = (event: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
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
const JAN = "2027-01-15";
const FEB = "2027-02-19";
const OSI_250C = "TSLA  270115C00250000";

function contract(
  id: string,
  symbol: string,
  type: "CALL" | "PUT",
  strike: string,
  expiry = JAN,
): OptionsContract {
  return {
    id,
    symbol,
    currency: "USD",
    exchange: "BATO",
    expiry,
    contract_type: type,
    strike_price: strike,
    multiplier: "100",
    exercise_style: "AMERICAN",
    listing_type: "STANDARD",
    is_liquidation_only: false,
    is_marginable: false,
    is_tradable: true,
    open_interest: 900,
    underlying_instrument_id: TSLA,
    underlying_instrument_type: "COMMON_STOCK",
  };
}

function snap(
  id: string,
  symbol: string,
  q: { bid?: string; ask?: string; last?: string; delta?: string; oi?: number },
): MarketDataSnapshot {
  return {
    instrument_id: id,
    symbol,
    session: { ohlv_applicable: true },
    last_quote: { bid: q.bid ?? null, ask: q.ask ?? null },
    last_trade: q.last ? { price: q.last, size: 1 } : null,
    open_interest: q.oi ?? null,
    greeks: q.delta
      ? {
          theo_price: "4.01",
          iv: "0",
          delta: q.delta,
          gamma: "0.01",
          theta: "-0.05",
          vega: "0.2",
          rho: "0.1",
          timestamp: "2026-12-04T20:00:00Z",
        }
      : null,
    short_sale_restricted: null,
  };
}

const JAN_CHAIN: OptionChain = {
  contracts: [
    contract("c240", "TSLA  270115C00240000", "CALL", "240"),
    contract("p240", "TSLA  270115P00240000", "PUT", "240"),
    contract("c250", OSI_250C, "CALL", "250.00"),
    contract("p250", "TSLA  270115P00250000", "PUT", "250"),
    contract("c260", "TSLA  270115C00260000", "CALL", "260"),
  ],
  snapshots: [
    snap("c240", "TSLA  270115C00240000", { bid: "10.10", ask: "10.30", last: "10.20" }),
    snap("c250", OSI_250C, { bid: "3.95", ask: "4.05", last: "4", delta: "0.4812", oi: 1850 }),
    snap("p250", "TSLA  270115P00250000", { bid: "6.40", ask: "6.60", delta: "-0.5188" }),
  ],
};

const FEB_CHAIN: OptionChain = {
  contracts: [
    contract("c300", "TSLA  270219C00300000", "CALL", "300", FEB),
    contract("p300", "TSLA  270219P00300000", "PUT", "300", FEB),
  ],
  snapshots: [],
};

function underlying(last: string): MarketDataSnapshot {
  return {
    instrument_id: TSLA,
    symbol: "TSLA",
    name: "Tesla, Inc.",
    session: { ohlv_applicable: true },
    last_quote: { bid: "247.45", ask: "247.55" },
    last_trade: { price: last, size: 50 },
    short_sale_restricted: false,
  };
}

function Writer() {
  useMarketDataUpdates();
  return null;
}

function renderPage() {
  const client = createQueryClient();
  return render(
    <QueryClientProvider client={client}>
      <Writer />
      <MemoryRouter initialEntries={[`/options/${TSLA}`]}>
        <Routes>
          <Route path="/options/:underlyingId" element={<ChainPage />} />
          <Route path="/instrument/:id" element={<p>Instrument page</p>} />
          <Route path="/orders" element={<p>Orders page</p>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

async function emit(snapshots: MarketDataSnapshot[]) {
  await act(async () => {
    listeners.get("market-data")?.({ payload: { at: new Date().toISOString(), snapshots } });
    await new Promise((r) => setTimeout(r, 0));
  });
}

function standardHandlers() {
  handlers = {
    get_option_expiries: () => Promise.resolve([JAN, FEB]),
    get_option_chain: (args) => Promise.resolve(args?.expiry === FEB ? FEB_CHAIN : JAN_CHAIN),
  };
}

function rowFor(strike: string): HTMLElement {
  const header = screen.getByRole("rowheader", { name: strike });
  const row = header.closest("tr");
  if (!row) throw new Error(`no row for ${strike}`);
  return row;
}

/** The six data cells + OSI cell of one side, in DOM order. */
function sideCells(row: HTMLElement, side: "call" | "put"): HTMLElement[] {
  const cells = Array.from(row.querySelectorAll("td"));
  return side === "call" ? cells.slice(0, 7) : cells.slice(7);
}

const READ_ONLY_COMMANDS = new Set([
  "get_option_expiries",
  "get_option_chain",
  "set_quote_subscriptions",
  "get_positions",
]);

describe("ChainPage", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
    standardHandlers();
  });

  it("shows skeleton rows while expiries load", () => {
    handlers.get_option_expiries = () => new Promise(() => {});
    renderPage();
    expect(screen.getByLabelText("Loading option chain")).toHaveAttribute("aria-busy", "true");
    expect(screen.getByRole("heading", { name: "Options chain" })).toBeInTheDocument();
  });

  it("shows the empty state with one action when there are no expiries", async () => {
    handlers.get_option_expiries = () => Promise.resolve([]);
    renderPage();
    expect(await screen.findByText(NO_EXPIRIES_TEXT)).toBeInTheDocument();
    await userEvent.click(screen.getByRole("button", { name: "Back to instrument" }));
    expect(screen.getByText("Instrument page")).toBeInTheDocument();
    expect(invoke).not.toHaveBeenCalledWith("get_option_chain", expect.anything());
  });

  it("shows the error with request ID and retries", async () => {
    let calls = 0;
    handlers.get_option_expiries = () => {
      calls += 1;
      return calls === 1
        ? Promise.reject({
            kind: "network",
            message: "Can't reach ClearStreet.",
            requestId: "r-42",
          })
        : Promise.resolve([JAN]);
    };
    renderPage();
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Can't reach ClearStreet.");
    expect(alert).toHaveTextContent("r-42");
    await userEvent.click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("rowheader", { name: "240.00" })).toBeInTheDocument();
  });

  it("shows a chain error and an empty chain", async () => {
    handlers.get_option_chain = (args) =>
      args?.expiry === JAN
        ? Promise.reject({ kind: "server", message: "ClearStreet had a problem." })
        : Promise.resolve({ contracts: [], snapshots: [] });
    renderPage();
    expect(await screen.findByRole("alert")).toHaveTextContent("ClearStreet had a problem.");

    await userEvent.click(screen.getByRole("button", { name: "Feb 19, 2027" }));
    expect(await screen.findByText(NO_CONTRACTS_TEXT)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Reload" })).toBeInTheDocument();
  });

  it("renders calls and puts by strike with BID/ASK/LAST/IV/DELTA/OI", async () => {
    renderPage();
    expect(await screen.findByRole("rowheader", { name: "250.00" })).toBeInTheDocument();
    expect(screen.getAllByTestId("chain-row")).toHaveLength(3);

    const headers = screen.getAllByRole("columnheader").map((h) => h.textContent);
    expect(headers).toEqual([
      "Calls",
      "Strike",
      "Puts",
      "Contract",
      "Bid",
      "Ask",
      "Last",
      "IV",
      "Delta",
      "OI",
      "Strike",
      "Bid",
      "Ask",
      "Last",
      "IV",
      "Delta",
      "OI",
      "Contract",
    ]);

    const row = rowFor("250.00");
    const call = sideCells(row, "call").map((c) => c.textContent);
    expect(call).toEqual([OSI_250C, "3.95", "4.05", "4.00", "—", "0.48", "1,850"]);
    const put = sideCells(row, "put").map((c) => c.textContent);
    // No snapshot OI → falls back to the contract's open_interest.
    expect(put).toEqual(["6.40", "6.60", "—", "—", "−0.52", "900", "TSLA  270115P00250000"]);

    // IV is withheld by the API (always "0"): never shown as a number.
    expect(sideCells(row, "call")[4]).toHaveAttribute("title", IV_WITHHELD_TEXT);

    // Strike 260 has no put: dashes, no buttons.
    const lonely = sideCells(rowFor("260.00"), "put");
    expect(lonely.every((c) => c.textContent === "—")).toBe(true);
    expect(within(rowFor("260.00")).queryAllByRole("button")).toHaveLength(0);
    // P7-05: every control on the populated screen has an accessible name.
    expect(unnamedControls()).toEqual([]);
  });

  it("subscribes the underlying and every contract under one owner", async () => {
    renderPage();
    await screen.findByRole("rowheader", { name: "250.00" });
    await act(async () => {
      await flushQuoteSubscriptions();
    });
    expect(invoke).toHaveBeenLastCalledWith("set_quote_subscriptions", {
      owner: `options:${TSLA}`,
      instrumentIds: [TSLA, "c240", "p240", "c250", "p250", "c260"],
    });
  });

  it("switches expiry tabs", async () => {
    renderPage();
    await screen.findByRole("rowheader", { name: "250.00" });
    const tabs = screen.getByRole("group", { name: "Expiry" });
    expect(within(tabs).getByRole("button", { name: "Jan 15, 2027" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    await userEvent.click(within(tabs).getByRole("button", { name: "Feb 19, 2027" }));
    expect(await screen.findByRole("rowheader", { name: "300.00" })).toBeInTheDocument();
    expect(screen.queryByRole("rowheader", { name: "250.00" })).not.toBeInTheDocument();
    expect(invoke).toHaveBeenCalledWith("get_option_chain", { underlyingId: TSLA, expiry: FEB });
    expect(within(tabs).getByRole("button", { name: "Feb 19, 2027" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
  });

  it("draws the expiry picker as a 40 px form control that never clips its dates", async () => {
    // N1-01 / UI_SPEC §5.6: size="md" group, nowrap labels, a non-shrinking wrapper with
    // room for its scrollbar below the buttons. 20+ expiries so the row overflows.
    const many = Array.from({ length: 24 }, (_, i) => {
      const month = String((i % 12) + 1).padStart(2, "0");
      return `${2027 + Math.floor(i / 12)}-${month}-15`;
    });
    handlers.get_option_expiries = () => Promise.resolve(many);
    renderPage();
    await screen.findByRole("rowheader", { name: "250.00" });

    const wrapper = screen.getByTestId("expiry-picker");
    for (const c of ["flex-none", "overflow-x-auto", "pb-2", "[scrollbar-gutter:stable]"]) {
      expect(wrapper).toHaveClass(c);
    }
    const group = within(wrapper).getByRole("group", { name: "Expiry" });
    const buttons = within(group).getAllByRole("button");
    expect(buttons).toHaveLength(24);
    for (const b of buttons) {
      // size="md": 36 px buttons, 14 px text (in a 40 px group), never the 24 px sm size.
      expect(b).toHaveClass("h-9", "text-[14px]");
      expect(b).not.toHaveClass("h-6");
      const label = b.querySelector("span");
      expect(label).toHaveClass("whitespace-nowrap");
    }
    expect(within(group).getByRole("button", { name: "Jan 15, 2027" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );

    // Keyboard selection unchanged: Tab to a date, Enter selects it.
    const dec = within(group).getByRole("button", { name: "Dec 15, 2027" });
    dec.focus();
    await userEvent.keyboard("{Enter}");
    expect(dec).toHaveAttribute("aria-pressed", "true");
    expect(within(group).getByRole("button", { name: "Jan 15, 2027" })).toHaveAttribute(
      "aria-pressed",
      "false",
    );
  });

  it("shades ITM cells from the underlying last price", async () => {
    renderPage();
    await screen.findByRole("rowheader", { name: "250.00" });
    // No underlying price yet: nothing is shaded.
    expect(document.querySelectorAll("[data-itm]")).toHaveLength(0);

    await emit([underlying("247.50")]);
    expect(screen.getByRole("heading", { name: "TSLA options" })).toBeInTheDocument();

    const itm = (strike: string, side: "call" | "put") =>
      sideCells(rowFor(strike), side).every((c) => c.dataset.itm === "true");
    const otm = (strike: string, side: "call" | "put") =>
      sideCells(rowFor(strike), side).every((c) => c.dataset.itm === undefined);

    expect(itm("240.00", "call")).toBe(true);
    expect(otm("240.00", "put")).toBe(true);
    expect(otm("250.00", "call")).toBe(true);
    expect(itm("250.00", "put")).toBe(true);
    expect(otm("260.00", "call")).toBe(true);
    expect(sideCells(rowFor("240.00"), "call")[1]).toHaveClass("bg-s2");

    // At the money (strike == last, "250.00" vs "250") is neither.
    await emit([underlying("250")]);
    expect(otm("250.00", "call")).toBe(true);
    expect(otm("250.00", "put")).toBe(true);
  });

  it("shows OSI symbols exactly, double space included", async () => {
    renderPage();
    await screen.findByRole("rowheader", { name: "250.00" });
    const osi = screen.getAllByTestId("osi").find((el) => el.textContent === OSI_250C);
    expect(osi).toBeDefined();
    expect(osi?.textContent).toBe("TSLA  270115C00250000");
    expect(osi?.textContent).toHaveLength(21);
    expect(osi?.textContent).not.toBe("TSLA 270115C00250000");
    expect(osi).toHaveStyle({ whiteSpace: "pre" });
    expect(osi).toHaveClass("font-num");
  });

  it("uses live poller prices over the chain's first snapshot", async () => {
    renderPage();
    await screen.findByRole("rowheader", { name: "250.00" });
    await emit([snap("c250", OSI_250C, { bid: "4.10", ask: "4.20", last: "4.15" })]);
    const call = sideCells(rowFor("250.00"), "call").map((c) => c.textContent);
    expect(call.slice(1, 4)).toEqual(["4.10", "4.20", "4.15"]);
  });

  it("opens the order ticket pre-filled on a price click and sends nothing", async () => {
    useTicketStore.getState().reset();
    renderPage();
    await screen.findByRole("rowheader", { name: "250.00" });
    // Accessible names collapse whitespace (ARIA name computation), so the query uses one
    // space; the aria-label attribute itself carries the exact OSI symbol.
    const bid = screen.getByRole("button", { name: "Sell TSLA 270115C00250000 at bid 3.95" });
    expect(bid).toHaveAttribute("aria-label", `Sell ${OSI_250C} at bid 3.95`);
    await userEvent.click(bid);

    // Hitting the bid sells at the bid; the OSI symbol keeps both spaces.
    expect(await screen.findByText("Orders page")).toBeInTheDocument();
    expect(useTicketStore.getState().prefill).toMatchObject({
      symbol: OSI_250C,
      instrumentId: "c250",
      side: "SELL",
      limitPrice: "3.95",
    });
    useTicketStore.getState().reset();

    // Only read-only commands were ever invoked.
    for (const [cmd] of invoke.mock.calls) {
      expect(READ_ONLY_COMMANDS.has(cmd)).toBe(true);
    }
  });

  it("offers Instruction… only on held long contracts and opens the dialog without sending", async () => {
    const held = (id: string, symbol: string, over: Partial<Position> = {}): Position => ({
      account_id: 19816,
      instrument_id: id,
      instrument_type: "OPTION",
      symbol,
      position_type: "LONG",
      quantity: "2",
      available_quantity: "2",
      market_value: "800.00",
      underlying_instrument_id: TSLA,
      ...over,
    });
    useSessionStore.getState().setSession({
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [19816],
      selectedAccountId: 19816,
    });
    handlers.get_positions = () =>
      Promise.resolve([
        held("c250", OSI_250C),
        // Short: no instruction button.
        held("p250", "TSLA  270115P00250000", { position_type: "SHORT", quantity: "-1" }),
      ]);
    try {
      renderPage();
      await screen.findByRole("rowheader", { name: "250.00" });
      // Accessible names collapse whitespace; one button only.
      const button = await screen.findByRole("button", {
        name: "Instruction for TSLA 270115C00250000",
      });
      expect(screen.getAllByRole("button", { name: /^Instruction for/ })).toHaveLength(1);
      await userEvent.click(button);
      const dialog = await screen.findByRole("dialog", { name: DIALOG_TITLE });
      expect(within(dialog).getByTestId("instruction-osi").textContent).toBe(OSI_250C);
      for (const [cmd] of invoke.mock.calls) {
        expect(READ_ONLY_COMMANDS.has(cmd)).toBe(true);
      }
    } finally {
      useSessionStore.getState().setSession(null);
    }
  });
});

describe("chain helpers", () => {
  it("groups by exact strike value, ascending", () => {
    const rows = buildRows([
      contract("c1000", "TSLA  270115C01000000", "CALL", "1000"),
      contract("p250", "TSLA  270115P00250000", "PUT", "250"),
      contract("c250", OSI_250C, "CALL", "250.00"),
      contract("c97", "TSLA  270115C00097500", "CALL", "97.5"),
    ]);
    // "250" and "250.00" are one strike; the row keeps the first spelling it saw.
    expect(rows.map((r) => [r.strike, r.call?.id, r.put?.id])).toEqual([
      ["97.5", "c97", undefined],
      ["250", "c250", "p250"],
      ["1000", "c1000", undefined],
    ]);
  });

  it("decides ITM with exact decimals, never text order", () => {
    expect(isItm("CALL", "240", "247.50")).toBe(true);
    expect(isItm("PUT", "240", "247.50")).toBe(false);
    // "1000" < "247.50" as text; as a number it is above, so the put is ITM.
    expect(isItm("PUT", "1000", "247.50")).toBe(true);
    expect(isItm("CALL", "1000", "247.50")).toBe(false);
    expect(isItm("CALL", "250.00", "250")).toBe(false);
    expect(isItm("PUT", "250.00", "250")).toBe(false);
    expect(isItm("CALL", "240", null)).toBe(false);
    expect(isItm("OTHER", "240", "247.50")).toBe(false);
  });

  it("formats expiry dates without a timezone shift", () => {
    expect(fmtExpiry("2027-01-15")).toBe("Jan 15, 2027");
    expect(fmtExpiry("2026-12-05")).toBe("Dec 5, 2026");
    expect(fmtExpiry("junk")).toBe("junk");
  });
});

/** Minimal IntersectionObserver the tests drive by hand. */
class FakeIntersectionObserver {
  static instances: FakeIntersectionObserver[] = [];
  readonly observed = new Set<Element>();
  private readonly callback: IntersectionObserverCallback;
  constructor(callback: IntersectionObserverCallback) {
    this.callback = callback;
    FakeIntersectionObserver.instances.push(this);
  }
  observe(el: Element) {
    this.observed.add(el);
  }
  unobserve(el: Element) {
    this.observed.delete(el);
  }
  disconnect() {
    this.observed.clear();
  }
  /** Reports each observed row as on screen when its strike is in `strikes`. */
  show(strikes: string[]) {
    const entries = [...this.observed].map(
      (target) =>
        ({
          target,
          isIntersecting: strikes.includes((target as HTMLElement).dataset.strike ?? ""),
        }) as unknown as IntersectionObserverEntry,
    );
    this.callback(entries, this as unknown as IntersectionObserver);
  }
}

describe("ChainPage visible-row subscriptions", () => {
  beforeEach(() => {
    invoke.mockClear();
    listeners.clear();
    standardHandlers();
    FakeIntersectionObserver.instances = [];
    vi.stubGlobal("IntersectionObserver", FakeIntersectionObserver);
    return () => {
      vi.unstubAllGlobals();
    };
  });

  function lastSubscription(): unknown {
    const calls = invoke.mock.calls.filter(([cmd]) => cmd === "set_quote_subscriptions");
    return calls[calls.length - 1]?.[1];
  }

  async function settle() {
    await act(async () => {
      await new Promise((r) => setTimeout(r, VISIBLE_ROWS_DEBOUNCE_MS + 50));
      await flushQuoteSubscriptions();
    });
  }

  it("subscribes only visible strikes and drops rows that scroll away", async () => {
    renderPage();
    await screen.findByRole("rowheader", { name: "250.00" });
    const io = FakeIntersectionObserver.instances[0];
    expect(io.observed.size).toBe(3);

    // Nothing reported yet: only the underlying.
    await settle();
    expect(lastSubscription()).toEqual({ owner: `options:${TSLA}`, instrumentIds: [TSLA] });

    act(() => io.show(["240", "250.00"]));
    await settle();
    expect(lastSubscription()).toEqual({
      owner: `options:${TSLA}`,
      instrumentIds: [TSLA, "c240", "p240", "c250", "p250"],
    });

    // Scroll: 240 leaves, 260 arrives.
    act(() => io.show(["250.00", "260"]));
    await settle();
    expect(lastSubscription()).toEqual({
      owner: `options:${TSLA}`,
      instrumentIds: [TSLA, "c250", "p250", "c260"],
    });
  });

  it("debounces rapid visibility changes into one update", async () => {
    renderPage();
    await screen.findByRole("rowheader", { name: "250.00" });
    const io = FakeIntersectionObserver.instances[0];
    await settle();
    const before = invoke.mock.calls.length;

    act(() => {
      io.show(["240"]);
      io.show(["250.00"]);
      io.show(["260"]);
    });
    await settle();
    const subs = invoke.mock.calls
      .slice(before)
      .filter(([cmd]) => cmd === "set_quote_subscriptions");
    expect(subs).toHaveLength(1);
    expect(subs[0][1]).toEqual({ owner: `options:${TSLA}`, instrumentIds: [TSLA, "c260"] });
  });
});

describe("chainSubscriptionIds", () => {
  const rows = buildRows(JAN_CHAIN.contracts);

  it("covers every row when visibility is unknown", () => {
    expect(chainSubscriptionIds(TSLA, rows, null)).toEqual([
      TSLA,
      "c240",
      "p240",
      "c250",
      "p250",
      "c260",
    ]);
  });

  it("covers only the visible strikes", () => {
    expect(chainSubscriptionIds(TSLA, rows, new Set(["260"]))).toEqual([TSLA, "c260"]);
    expect(chainSubscriptionIds(TSLA, rows, new Set())).toEqual([TSLA]);
    expect(chainSubscriptionIds("", rows, null)).toEqual([]);
  });
});
