import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { usePositionUpdates } from "../../lib/events";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type {
  AccountBalances,
  Execution,
  PortfolioHistorySegment,
  Position,
} from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";
import { historySeries, historySummary } from "./HistoryChart";
import { PortfolioPage } from "./PortfolioPage";
import { EMPTY_POSITIONS_TEXT, positionKind } from "./PositionsTable";
import { NO_WATCHLIST_TEXT } from "./RightRail";
import { buyingPowerSub, dayPnlSub } from "./Tiles";
import { DIALOG_TITLE } from "../options/InstructionDialog";
import { unnamedControls } from "../../test/a11y";

type Listener = (event: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

vi.mock("../../lib/ipc", () => ({
  getBalances: vi.fn(),
  getPositions: vi.fn(),
  computeExposure: vi.fn(() => Promise.resolve({ gross: "0", net: "0", long: "0", short: "0" })),
  getPortfolioHistory: vi.fn(),
  getExecutions: vi.fn(),
  listWatchlists: vi.fn(() => Promise.resolve([])),
  getWatchlist: vi.fn(),
  getSettings: vi.fn(),
  updateSettings: vi.fn(),
  setQuoteSubscriptions: vi.fn(() => Promise.resolve()),
  submitOptionInstruction: vi.fn(),
}));

const ACCOUNT = 19816;

function balances(overrides: Partial<AccountBalances> = {}): AccountBalances {
  return {
    account_id: ACCOUNT,
    buying_power: "180000.00",
    currency: "USD",
    current_session: "intraday",
    daily_change: "274.40",
    daily_pnl: "274.40",
    daily_realized_pnl: "0.00",
    daily_unrealized_pnl: "274.40",
    equity: "125000.00",
    long_market_value: "26014.40",
    margin_type: "REG_T",
    multiplier: "2",
    open_order_adjustment: "0.00",
    settled_cash: "102665.60",
    short_market_value: "3680.00",
    trade_cash: "102665.60",
    unrealized_pnl: "1594.40",
    unsettled_credits: "0.00",
    unsettled_debits: "0.00",
    withdrawable_cash: "90000.00",
    sod: {
      buying_power: "179451.20",
      equity: "124725.60",
      long_market_value: "25742.00",
      short_market_value: "3712.00",
    },
    margin_details: {
      initial_margin_excess: "0",
      initial_margin_requirement: "0",
      maintenance_margin_excess: "0",
      maintenance_margin_requirement: "0",
      overnight_margin_excess: "0",
      overnight_margin_requirement: "0",
      usage: { total: "100000.00", used: "5000.00" },
    },
    ...overrides,
  };
}

const STOCK: Position = {
  account_id: ACCOUNT,
  instrument_id: "inst-aapl",
  instrument_type: "COMMON_STOCK",
  symbol: "AAPL",
  position_type: "LONG",
  quantity: "120",
  available_quantity: "120",
  market_value: "25497.60",
  avg_price: "198.1000",
  instrument_price: "212.4800",
  daily_unrealized_pnl: "-123.45",
  daily_unrealized_pnl_pct: "-0.48",
  unrealized_pnl: "1725.60",
  unrealized_pnl_pct: "7.26",
};

const SHORT_PUT: Position = {
  account_id: ACCOUNT,
  instrument_id: "inst-tsla-p",
  instrument_type: "OPTION",
  symbol: "TSLA  250117P00190000",
  position_type: "SHORT",
  quantity: "-2",
  available_quantity: "-2",
  market_value: "-640.00",
  avg_price: "4.1000",
  instrument_price: "3.2000",
};

const HISTORY: PortfolioHistorySegment[] = [
  {
    date: "2026-11-30",
    sod_equity: "120000.00",
    eod_equity: "121000.00",
    realized_pnl: "0",
    unrealized_pnl: "0",
  },
  {
    date: "2026-12-01",
    sod_equity: "121000.00",
    eod_equity: "119500.00",
    realized_pnl: "0",
    unrealized_pnl: "0",
  },
  {
    date: "2026-12-04",
    sod_equity: "119500.00",
    eod_equity: "125000.00",
    realized_pnl: "0",
    unrealized_pnl: "0",
  },
];

const FILL: Execution = {
  id: "ex-1",
  order_id: "ord-1",
  symbol: "AAPL",
  side: "BUY",
  quantity: "20",
  price: "211.0500",
  transaction_time: "2026-12-04T15:42:17Z",
  venue: "NSDQ",
};

function connect() {
  useSessionStore.getState().setSession({
    state: "connected",
    host: "localhost:4011",
    build: "mock",
    accountIds: [ACCOUNT],
    selectedAccountId: ACCOUNT,
  });
}

function LiveUpdates() {
  usePositionUpdates();
  return null;
}

function renderPage() {
  const client = createQueryClient();
  const utils = render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/portfolio"]}>
        <LiveUpdates />
        <Routes>
          <Route path="/portfolio" element={<PortfolioPage />} />
          <Route path="/instrument/:id" element={<p>Instrument page</p>} />
          <Route path="/markets" element={<p>Markets page</p>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { client, ...utils };
}

const never = <T,>() => new Promise<T>(() => {});

describe("PortfolioPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    listeners.clear();
    useSessionStore.getState().reset();
    connect();
  });

  it("shows skeletons while loading", () => {
    vi.mocked(ipc.getBalances).mockReturnValue(never());
    vi.mocked(ipc.getPositions).mockReturnValue(never());
    vi.mocked(ipc.getPortfolioHistory).mockReturnValue(never());
    vi.mocked(ipc.getExecutions).mockReturnValue(never());

    renderPage();

    expect(screen.getByRole("heading", { name: "Portfolio" })).toBeInTheDocument();
    expect(screen.getByTestId("tiles-loading")).toBeInTheDocument();
    expect(screen.getByTestId("history-loading")).toBeInTheDocument();
    expect(screen.getByTestId("positions-loading")).toBeInTheDocument();
    expect(screen.getByTestId("fills-loading")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("shows empty states and the watchlist placeholder", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.getBalances).mockResolvedValue(balances());
    vi.mocked(ipc.getPositions).mockResolvedValue([]);
    vi.mocked(ipc.getPortfolioHistory).mockResolvedValue([]);
    vi.mocked(ipc.getExecutions).mockResolvedValue({ items: [] });

    renderPage();

    expect(await screen.findByText(EMPTY_POSITIONS_TEXT)).toBeInTheDocument();
    expect(await screen.findByText(NO_WATCHLIST_TEXT)).toBeInTheDocument();
    expect(screen.getByText("No recent fills.")).toBeInTheDocument();
    expect(
      await screen.findByText("No portfolio history for this period yet."),
    ).toBeInTheDocument();
    expect(screen.queryByRole("table")).toBeNull();

    await user.click(screen.getByRole("button", { name: "Browse markets" }));
    expect(screen.getByText("Markets page")).toBeInTheDocument();
  });

  it("shows error states with request ID and retries", async () => {
    const user = userEvent.setup();
    const err = {
      kind: "server",
      message: "ClearStreet had a problem. Try again in a moment.",
      requestId: "req-42",
    };
    vi.mocked(ipc.getBalances).mockRejectedValueOnce(err).mockResolvedValue(balances());
    vi.mocked(ipc.getPositions).mockRejectedValueOnce(err).mockResolvedValue([STOCK]);
    vi.mocked(ipc.getPortfolioHistory).mockRejectedValueOnce(err).mockResolvedValue(HISTORY);
    vi.mocked(ipc.getExecutions).mockRejectedValueOnce(err).mockResolvedValue({ items: [] });

    renderPage();

    await waitFor(() => expect(screen.getAllByRole("alert")).toHaveLength(4));
    for (const alert of screen.getAllByRole("alert")) {
      expect(alert).toHaveTextContent("ClearStreet had a problem. Try again in a moment.");
      expect(alert).toHaveTextContent("Request ID: req-42");
    }

    for (const retry of screen.getAllByRole("button", { name: "Retry" })) {
      await user.click(retry);
    }
    expect(await screen.findByText("$125,000.00")).toBeInTheDocument();
    expect(await screen.findByRole("table", { name: "Positions" })).toBeInTheDocument();
    await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  });

  it("renders tiles, chart, positions and fills when populated", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.getBalances).mockResolvedValue(balances());
    vi.mocked(ipc.getPositions).mockResolvedValue([STOCK, SHORT_PUT]);
    vi.mocked(ipc.getPortfolioHistory).mockResolvedValue(HISTORY);
    vi.mocked(ipc.getExecutions).mockResolvedValue({ items: [FILL] });

    renderPage();

    // Tiles
    expect(await screen.findByText("$125,000.00")).toBeInTheDocument();
    expect(screen.getByText("+$274.40")).toBeInTheDocument();
    expect(screen.getByText("+0.22% today")).toBeInTheDocument();
    expect(screen.getByText("$180,000.00")).toBeInTheDocument();
    expect(screen.getByText("Reg T · 2× margin")).toBeInTheDocument();
    expect(screen.getByText("$5,000.00")).toBeInTheDocument();
    expect(screen.getByText("of $100,000.00")).toBeInTheDocument();

    // Chart: labelled image with a text summary
    const chart = await screen.findByRole("img");
    expect(chart).toHaveAccessibleName(
      "Portfolio value past month: from $120,000.00 on 2026-11-30 to $125,000.00 on 2026-12-04. High $125,000.00 on 2026-12-04, low $119,500.00 on 2026-12-01.",
    );
    expect(ipc.getPortfolioHistory).toHaveBeenCalledWith("1M");

    // Positions
    const table = screen.getByRole("table", { name: "Positions" });
    const rows = within(table).getAllByRole("row");
    expect(rows).toHaveLength(3);
    expect(within(rows[1]).getByText("Stock")).toBeInTheDocument();
    expect(within(rows[1]).getByText("212.48")).toBeInTheDocument();
    expect(within(rows[1]).getByText("+$1,725.60")).toBeInTheDocument();
    expect(within(rows[1]).getByText("(+7.26%)")).toBeInTheDocument();
    // OSI symbol is shown verbatim (two spaces kept), short qty in amber.
    const osi = within(rows[2]).getByText("TSLA  250117P00190000", { normalizer: (s) => s });
    expect(osi).toHaveClass("whitespace-pre");
    expect(within(rows[2]).getByText("Put")).toBeInTheDocument();
    expect(within(rows[2]).getByText("−2")).toHaveClass("text-live");

    // Recent fills
    expect(screen.getByText("BUY")).toHaveClass("text-gain");
    expect(screen.getByText("211.05")).toBeInTheDocument();

    // Row click opens the instrument page
    await user.click(rows[1]);
    expect(screen.getByText("Instrument page")).toBeInTheDocument();
    // P7-05: every control on the populated screen has an accessible name.
    expect(unnamedControls()).toEqual([]);
  });

  it("offers Instruction… on long option rows only; it opens the dialog, not the row", async () => {
    const user = userEvent.setup();
    const longCall: Position = {
      ...SHORT_PUT,
      instrument_id: "inst-tsla-c",
      symbol: "TSLA  250117C00190000",
      position_type: "LONG",
      quantity: "3",
      available_quantity: "3",
      market_value: "960.00",
    };
    vi.mocked(ipc.getBalances).mockResolvedValue(balances());
    vi.mocked(ipc.getPositions).mockResolvedValue([STOCK, SHORT_PUT, longCall]);
    vi.mocked(ipc.getPortfolioHistory).mockResolvedValue(HISTORY);
    vi.mocked(ipc.getExecutions).mockResolvedValue({ items: [] });

    renderPage();
    const button = await screen.findByRole("button", {
      name: "Instruction for TSLA 250117C00190000",
    });
    expect(screen.getAllByRole("button", { name: /^Instruction for/ })).toHaveLength(1);
    await user.click(button);
    const dialog = await screen.findByRole("dialog", { name: DIALOG_TITLE });
    expect(within(dialog).getByTestId("instruction-osi").textContent).toBe("TSLA  250117C00190000");
    expect(screen.queryByText("Instrument page")).toBeNull();
    expect(ipc.submitOptionInstruction).not.toHaveBeenCalled();
  });

  it("switches the history range with the keyboard-reachable segmented control", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.getBalances).mockResolvedValue(balances());
    vi.mocked(ipc.getPositions).mockResolvedValue([]);
    vi.mocked(ipc.getPortfolioHistory).mockResolvedValue(HISTORY);
    vi.mocked(ipc.getExecutions).mockResolvedValue({ items: [] });

    renderPage();
    await screen.findByRole("img");

    const group = screen.getByRole("group", { name: "History range" });
    const ytd = within(group).getByRole("button", { name: "YTD" });
    ytd.focus();
    await user.keyboard("{Enter}");

    expect(ytd).toHaveAttribute("aria-pressed", "true");
    await waitFor(() => expect(ipc.getPortfolioHistory).toHaveBeenCalledWith("YTD"));
    await waitFor(() =>
      expect(screen.getByRole("img")).toHaveAccessibleName(/^Portfolio value year to date/),
    );
  });

  it("updates live from position-update events through the shared cache hook", async () => {
    vi.mocked(ipc.getBalances).mockResolvedValue(balances());
    vi.mocked(ipc.getPositions).mockResolvedValue([STOCK]);
    vi.mocked(ipc.getPortfolioHistory).mockResolvedValue(HISTORY);
    vi.mocked(ipc.getExecutions).mockResolvedValue({ items: [] });

    renderPage();
    expect(await screen.findByText("$125,000.00")).toBeInTheDocument();
    expect(await screen.findByText("212.48")).toBeInTheDocument();

    const cb = listeners.get("position-update");
    expect(cb).toBeDefined();
    act(() => {
      cb?.({
        payload: {
          at: "2026-12-04T15:45:00Z",
          balances: balances({ equity: "125500.25", daily_pnl: "-10.00" }),
          positions: [{ ...STOCK, instrument_price: "215.0000" }],
        },
      });
    });

    expect(await screen.findByText("$125,500.25")).toBeInTheDocument();
    expect(screen.getByText("−$10.00")).toBeInTheDocument();
    expect(screen.getByText("215.00")).toBeInTheDocument();
    expect(screen.queryByText("212.48")).toBeNull();
    // Served from the cache: no extra fetches.
    expect(ipc.getBalances).toHaveBeenCalledTimes(1);
    expect(ipc.getPositions).toHaveBeenCalledTimes(1);
  });
});

describe("exposure tiles (P8-06)", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    listeners.clear();
    useSessionStore.getState().reset();
    connect();
    vi.mocked(ipc.getBalances).mockResolvedValue(balances());
    vi.mocked(ipc.getPortfolioHistory).mockResolvedValue(HISTORY);
    vi.mocked(ipc.getExecutions).mockResolvedValue({ items: [] });
  });

  it("shows Rust's gross, net, long and short figures for the loaded positions", async () => {
    vi.mocked(ipc.getPositions).mockResolvedValue([STOCK, SHORT_PUT]);
    vi.mocked(ipc.computeExposure).mockResolvedValue({
      gross: "26137.6",
      net: "-24857.6",
      long: "640",
      short: "25497.6",
    });
    renderPage();
    const section = await screen.findByRole("region", { name: "Exposure" });
    expect(await within(section).findByText("$26,137.60")).toBeInTheDocument();
    expect(within(section).getByText("−$24,857.60")).toBeInTheDocument();
    expect(within(section).getByText("$640.00")).toBeInTheDocument();
    expect(within(section).getByText("$25,497.60")).toBeInTheDocument();
    expect(within(section).getByText("Gross exposure")).toBeInTheDocument();
    expect(within(section).getByText("Long − short")).toBeInTheDocument();
    expect(ipc.computeExposure).toHaveBeenCalledWith([STOCK, SHORT_PUT]);
  });

  it("recomputes when a position-update arrives", async () => {
    vi.mocked(ipc.getPositions).mockResolvedValue([STOCK]);
    vi.mocked(ipc.computeExposure)
      .mockResolvedValueOnce({ gross: "100", net: "100", long: "100", short: "0" })
      .mockResolvedValue({ gross: "250", net: "250", long: "250", short: "0" });
    renderPage();
    const section = await screen.findByRole("region", { name: "Exposure" });
    expect(await within(section).findAllByText("$100.00")).toHaveLength(3);
    const moved = { ...STOCK, market_value: "250.00" };
    act(() => {
      listeners.get("position-update")?.({
        payload: { at: "2026-12-04T15:45:00Z", balances: balances(), positions: [moved] },
      });
    });
    expect(await within(section).findAllByText("$250.00")).toHaveLength(3);
    expect(ipc.computeExposure).toHaveBeenLastCalledWith([moved]);
  });

  it("an empty portfolio shows zeros", async () => {
    vi.mocked(ipc.getPositions).mockResolvedValue([]);
    vi.mocked(ipc.computeExposure).mockResolvedValue({
      gross: "0",
      net: "0",
      long: "0",
      short: "0",
    });
    renderPage();
    const section = await screen.findByRole("region", { name: "Exposure" });
    expect(await within(section).findAllByText("$0.00")).toHaveLength(4);
  });

  it("shows a compute error with Retry", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.getPositions).mockResolvedValue([STOCK]);
    vi.mocked(ipc.computeExposure)
      .mockRejectedValueOnce({
        kind: "internal",
        message: "Something went wrong inside InvestPro. This is a bug; please report it.",
      })
      .mockResolvedValue({ gross: "1", net: "1", long: "1", short: "0" });
    renderPage();
    const section = await screen.findByRole("region", { name: "Exposure" });
    await within(section).findByRole("alert");
    await user.click(within(section).getByRole("button", { name: "Retry" }));
    expect(await within(section).findAllByText("$1.00")).toHaveLength(3);
  });
});

describe("dashboard helpers", () => {
  it("builds the buying power and day P&L sub-lines", () => {
    expect(buyingPowerSub(balances())).toBe("Reg T · 2× margin");
    expect(buyingPowerSub(balances({ margin_type: "NONE", multiplier: null }))).toBe(
      "Cash account",
    );
    expect(buyingPowerSub(balances({ margin_type: "PORTFOLIO_MARGIN", multiplier: null }))).toBe(
      "Portfolio margin",
    );
    expect(dayPnlSub(balances({ daily_pnl: "-1247.26" }))).toBe("−1.00% today");
    expect(dayPnlSub(balances({ sod: { ...balances().sod, equity: "0" } }))).toBeNull();
  });

  it("derives position kind, keeping OSI parsing exact", () => {
    expect(positionKind(STOCK)).toBe("Stock");
    expect(positionKind(SHORT_PUT)).toBe("Put");
    expect(positionKind({ ...SHORT_PUT, symbol: "TSLA  250117C00190000" })).toBe("Call");
    expect(positionKind({ ...SHORT_PUT, symbol: "weird" })).toBe("Option");
  });

  it("starts the series at the first segment's sod equity so 1D draws a line", () => {
    const one = [HISTORY[2]];
    expect(historySeries(one)).toEqual([
      { date: "2026-12-04", value: "119500.00" },
      { date: "2026-12-04", value: "125000.00" },
    ]);
    expect(historySummary(historySeries(one), "1D")).toMatch(
      /^Portfolio value today: from \$119,500.00/,
    );
    expect(historySeries([])).toEqual([]);
  });
});
