import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { SessionBootstrap } from "./App";
import { useCoachStore } from "./features/coach/coachStore";
import { useOmniStore } from "./features/omni/omniStore";
import { useSessionStore } from "./features/shell/sessionStore";
import * as ipc from "./lib/ipc";
import { createQueryClient } from "./lib/queryClient";
import type { AccountBalances, SessionState } from "./lib/types";
import { PRO_MODE_STATE } from "./test/modeState";
import { useModeStore } from "./features/shell/modeStore";

const listeners = new Map<string, (event: { payload: unknown }) => void>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((name: string, cb: (event: { payload: unknown }) => void) => {
    listeners.set(name, cb);
    return Promise.resolve(() => listeners.delete(name));
  }),
}));

vi.mock("./lib/ipc", () => ({
  getBuildInfo: vi.fn(),
  getSessionState: vi.fn(),
  connectAccount: vi.fn(),
  setKeyFilePassphrase: vi.fn(),
  unlockKeyFile: vi.fn(),
  forgetKey: vi.fn(),
  selectAccount: vi.fn(),
  listAccounts: vi.fn(),
  getBalances: vi.fn(),
  getPositions: vi.fn(),
  getPortfolioHistory: vi.fn(),
  getExecutions: vi.fn(),
  getMarketStatus: vi.fn(),
  getSettings: vi.fn(),
  updateSettings: vi.fn(),
  listWatchlists: vi.fn(() => Promise.resolve([])),
  getWatchlist: vi.fn(),
  setQuoteSubscriptions: vi.fn(() => Promise.resolve()),
  getLiveTrading: vi.fn(() => Promise.resolve(false)),
  setLiveTrading: vi.fn(),
  getAvailableUpdate: vi.fn(() => Promise.resolve(null)),
  modeGet: vi.fn(),
  coachCancel: vi.fn(() => Promise.resolve()),
}));

const MOCK_BALANCES: AccountBalances = {
  account_id: 19816,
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
    asof: "2026-12-04",
    buying_power: "179451.20",
    equity: "124725.60",
    long_market_value: "25742.00",
    short_market_value: "3712.00",
  },
};

function renderApp(initialPath = "/", qc = createQueryClient()) {
  return render(
    <QueryClientProvider client={qc}>
      <MemoryRouter initialEntries={[initialPath]}>
        <SessionBootstrap />
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

describe("App session routing and screens", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    useSessionStore.getState().reset();
    // Rust's answer to `mode_get` for these Pro-screen tests (the shared setup default).
    vi.mocked(ipc.modeGet).mockResolvedValue(PRO_MODE_STATE);
    // Dashboard sections other than balances (P1-04) default to empty data.
    vi.mocked(ipc.getPositions).mockResolvedValue([]);
    vi.mocked(ipc.getPortfolioHistory).mockResolvedValue([]);
    vi.mocked(ipc.getExecutions).mockResolvedValue({ items: [] });
    vi.mocked(ipc.getBuildInfo).mockResolvedValue({
      version: "0.1.0",
      build: "mock",
      host: "localhost:4011",
    });
    vi.mocked(ipc.getMarketStatus).mockResolvedValue({
      market: "us_equities",
      market_name: "US Equities",
      date: "2026-12-04",
      timezone: "America/New_York",
      current_time: "2026-12-04T15:30:00Z",
      status: { is_open: true, day_type: "TRADING_DAY", current_session: "regular" },
      today_sessions: {
        regular: { open: "2026-12-04T14:30:00Z", close: "2026-12-04T21:00:00Z" },
      },
      next_sessions: {},
    });
  });

  // UI_SPEC §10.9: Rust keeps an answer running when the same account connects again, so the
  // dock must keep its Stop button. A real change ends it in both places.
  describe("a running coach answer and session changes", () => {
    const at = (selectedAccountId: number): SessionState => ({
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [19816, 22070],
      selectedAccountId,
    });

    async function running() {
      vi.mocked(ipc.getSessionState).mockResolvedValue(at(19816));
      vi.mocked(ipc.getBalances).mockResolvedValue(MOCK_BALANCES);
      renderApp("/");
      await screen.findByRole("heading", { name: "Portfolio" });
      const store = useCoachStore.getState();
      store.clearConversation();
      store.attach(store.begin({ kind: "ask", question: "Hi?" }), {
        requestId: "r1",
        conversationId: "c1",
      });
    }
    const change = (next: SessionState) =>
      act(async () => listeners.get("session-changed")?.({ payload: next }));

    it("the same account again: nothing is cleared or stopped", async () => {
      await running();
      await change({ ...at(19816), accountIds: [19816] } as SessionState);
      await change(at(19816));
      expect(useCoachStore.getState()).toMatchObject({
        conversationId: "c1",
        turns: [{ requestId: "r1", phase: "sending" }],
      });
      expect(ipc.coachCancel).not.toHaveBeenCalled();
    });

    it.each<[string, SessionState]>([
      ["another account", at(22070)],
      ["an expired key", { state: "expired" }],
      ["no key", { state: "no_key" }],
    ])("%s: stops the answer, then clears the dock", async (_, next) => {
      await running();
      await change(next);
      expect(ipc.coachCancel).toHaveBeenCalledExactlyOnceWith("r1");
      expect(useCoachStore.getState()).toMatchObject({ conversationId: null, turns: [] });
    });
  });

  it("routes fresh install (no_key) to Connect, connects, and shows Portfolio equity", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.getSessionState).mockResolvedValue({ state: "no_key" });
    const connected: SessionState = {
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [19816, 22070],
      selectedAccountId: 19816,
    };
    vi.mocked(ipc.connectAccount).mockResolvedValue(connected);
    vi.mocked(ipc.getBalances).mockResolvedValue(MOCK_BALANCES);

    renderApp("/");

    expect(
      await screen.findByRole("heading", { name: "Connect your ClearStreet account" }),
    ).toBeInTheDocument();
    expect(screen.getByText("MOCK BUILD")).toBeInTheDocument();

    await user.type(screen.getByLabelText("API key"), "any-mock-key");
    await user.click(screen.getByRole("button", { name: "Connect" }));

    expect(await screen.findByRole("heading", { name: "Portfolio" })).toBeInTheDocument();
    expect(await screen.findByText("$125,000.00")).toBeInTheDocument();
    expect(screen.getByText(/Account ••••9816 · Margin/)).toBeInTheDocument();
    expect(screen.getByText("Mock build: no real orders, sample data.")).toBeInTheDocument();

    // Accessibility smoke: every button has an accessible name.
    for (const btn of screen.getAllByRole("button")) {
      expect(btn).toHaveAccessibleName();
    }
  });

  it("Connect offers a way back only while a key is connected (P8-03 replace flow)", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.getSessionState).mockResolvedValue({
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [19816],
      selectedAccountId: 19816,
    });
    vi.mocked(ipc.getBalances).mockResolvedValue(MOCK_BALANCES);
    renderApp("/connect");
    await user.click(await screen.findByRole("button", { name: "Keep the current key" }));
    expect(await screen.findByRole("heading", { name: "Portfolio" })).toBeInTheDocument();
    expect(ipc.connectAccount).not.toHaveBeenCalled();
  });

  it("session-changed drops every Omni query and the dock state", async () => {
    vi.mocked(ipc.getSessionState).mockResolvedValue({ state: "no_key" });
    const qc = createQueryClient();
    qc.setQueryData(["omni", "turns", 19816], []);
    qc.setQueryData(["omni", "threads", 19816], []);
    qc.setQueryData(["unrelated"], 1);
    useOmniStore.setState({ open: true, threadId: "t-1" });
    renderApp("/connect", qc);
    await waitFor(() => expect(listeners.get("session-changed")).toBeDefined());
    act(() => listeners.get("session-changed")?.({ payload: { state: "locked" } }));
    expect(qc.getQueryCache().findAll({ queryKey: ["omni"] })).toHaveLength(0);
    expect(qc.getQueryData(["unrelated"])).toBe(1);
    expect(useOmniStore.getState()).toMatchObject({ open: false, threadId: null });
  });

  it("fails closed when mode_get fails: an error with Retry, never the Pro shell", async () => {
    const user = userEvent.setup();
    useModeStore.getState().reset();
    vi.mocked(ipc.getSessionState).mockResolvedValue({
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [19816],
      selectedAccountId: 19816,
    });
    vi.mocked(ipc.getBalances).mockResolvedValue(MOCK_BALANCES);
    vi.mocked(ipc.modeGet).mockRejectedValueOnce({ kind: "internal", message: "x" });
    renderApp("/portfolio");
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Couldn't read your mode (Guided or Pro). Try again.",
    );
    expect(screen.queryByRole("heading", { name: "Portfolio" })).not.toBeInTheDocument();
    expect(screen.queryByRole("navigation", { name: "Primary" })).not.toBeInTheDocument();
    // Retry reads it again; Rust says Pro now.
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("heading", { name: "Portfolio" })).toBeInTheDocument();
    expect(ipc.modeGet).toHaveBeenCalledTimes(2);
  });

  it("skips Connect when already connected on startup", async () => {
    vi.mocked(ipc.getSessionState).mockResolvedValue({
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [19816],
      selectedAccountId: 19816,
    });
    vi.mocked(ipc.getBalances).mockResolvedValue(MOCK_BALANCES);

    renderApp("/");

    expect(await screen.findByRole("heading", { name: "Portfolio" })).toBeInTheDocument();
    expect(await screen.findByText("$125,000.00")).toBeInTheDocument();
    // Single account hides the account picker (UI_SPEC §4).
    expect(screen.queryByLabelText("Account")).not.toBeInTheDocument();
  });

  it("routes locked Linux key file to Unlock and handles wrong passphrase and lockout", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.getSessionState).mockResolvedValue({ state: "locked" });
    vi.mocked(ipc.unlockKeyFile).mockRejectedValueOnce({
      kind: "validation",
      message: "Wrong passphrase. 4 tries left before a 30-second wait.",
      details: { triesLeft: "4" },
    });
    vi.mocked(ipc.unlockKeyFile).mockRejectedValueOnce({
      kind: "blocked",
      message: "Too many tries. Try again in 27 s.",
      details: { retryInSeconds: "27" },
    });

    renderApp("/");

    expect(await screen.findByRole("heading", { name: "Unlock your key" })).toBeInTheDocument();

    const input = screen.getByLabelText("Passphrase");
    await user.type(input, "bad-pass");
    await user.click(screen.getByRole("button", { name: "Unlock" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Wrong passphrase. 4 tries left before a 30-second wait.",
    );

    await user.click(screen.getByRole("button", { name: "Unlock" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Too many tries. Try again in 27 s.",
    );
    expect(input).toBeDisabled();
  });

  it("shows Portfolio error state with request ID and Retry button", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.getSessionState).mockResolvedValue({
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [19816],
      selectedAccountId: 19816,
    });
    vi.mocked(ipc.getBalances)
      .mockRejectedValueOnce({
        kind: "server",
        message: "ClearStreet had a problem. Try again in a moment.",
        requestId: "req-9988",
      })
      .mockResolvedValueOnce(MOCK_BALANCES);

    renderApp("/portfolio");

    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("ClearStreet had a problem. Try again in a moment.");
    expect(alert).toHaveTextContent("Request ID: req-9988");

    await user.click(screen.getByRole("button", { name: "Retry" }));
    await waitFor(() => {
      expect(screen.getByText("$125,000.00")).toBeInTheDocument();
    });
  });
});
