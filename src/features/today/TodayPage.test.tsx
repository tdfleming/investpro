// N1-09: Today (UI_SPEC §10.3): each card's four data states, reason phrasing on screen,
// the `plan-health` cache update, the coach "Set up" state (the rest of the brief card is in
// BriefCard.test.tsx) and the "Finish your plan" card.
import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { usePlanHealthUpdates } from "../../lib/events";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type {
  AccountBalances,
  BroadFund,
  CurrentPlans,
  Instrument,
  ModeState,
  PlanHealth,
  PlanVersion,
  Position,
} from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { COACH_COPY } from "../coach/copy";
import { NEW } from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";
import { TODAY_COPY } from "./copy";
import { TodayPage } from "./TodayPage";

type Listener = (event: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

vi.mock("../../lib/ipc", () => ({
  coachStatus: vi.fn(() => Promise.resolve(NEW)),
  planHealth: vi.fn(),
  planGet: vi.fn(),
  guidedBroadFunds: vi.fn(),
  getBalances: vi.fn(),
  getPositions: vi.fn(),
  getInstrument: vi.fn(),
  getResearch: vi.fn(),
  learnGlossary: vi.fn(() => Promise.resolve([])),
  paperGetAccount: vi.fn(),
  paperGetPositions: vi.fn(),
}));

const ACCOUNT = 19816;
const AAPL_ID = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";
const VTI_ID = "2f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5d";

const GUIDED_REAL: ModeState = {
  mode: "guided",
  money: "real",
  canTurnOnPro: false,
  proBlockers: ["plan_not_accepted", "check_not_passed"],
  epoch: 0,
};

const FUNDS: BroadFund[] = [
  {
    symbol: "VTI",
    instrumentId: VTI_ID,
    name: "Vanguard Total Stock Market ETF",
    whatItIs: "about 3,600 US companies in one fund",
  },
];

const BALANCES = { account_id: ACCOUNT, equity: "100000.00" } as AccountBalances;

const POSITIONS: Position[] = [
  {
    account_id: ACCOUNT,
    instrument_id: AAPL_ID,
    instrument_type: "COMMON_STOCK",
    symbol: "AAPL",
    position_type: "LONG",
    quantity: "70",
    available_quantity: "70",
    market_value: "14200.00",
    unrealized_pnl: "1725.60",
    unrealized_pnl_pct: "7.26",
  },
  {
    account_id: ACCOUNT,
    instrument_id: VTI_ID,
    instrument_type: "COMMON_STOCK",
    symbol: "VTI",
    position_type: "LONG",
    quantity: "200",
    available_quantity: "200",
    market_value: "52000.00",
    unrealized_pnl: "-310.00",
    unrealized_pnl_pct: "-0.59",
  },
  {
    account_id: ACCOUNT,
    instrument_id: "cash-usd",
    instrument_type: "CASH",
    symbol: "USD",
    position_type: "LONG",
    quantity: "33800",
    available_quantity: "33800",
    market_value: "33800.00",
  },
];

const PLAN: PlanVersion = {
  version: 1,
  status: "accepted",
  createdAt: "2026-12-01T10:00:00Z",
  acceptedAt: "2026-12-01T10:00:00Z",
  title: "My plan",
  summary: "Mostly broad funds.",
  targetMix: { corePct: "70", companiesPct: "20", cashPct: "10" },
  limits: { positionLimitPct: "10", hardCeilingPct: "35", coolOffOverPct: "20", driftBandPct: "5" },
  reviewEvery: "quarter",
  wontDo: ["margin", "shorts", "options", "day_trading", "otc"],
  source: "template",
};
const WITH_PLAN: CurrentPlans = { accepted: PLAN, draft: null };
const NO_PLAN: CurrentPlans = { accepted: null, draft: null };

function health(overrides: Partial<PlanHealth> = {}): PlanHealth {
  return {
    at: new Date().toISOString(),
    status: "needs_attention",
    reasons: [
      {
        kind: "position_over_limit",
        severity: "warn",
        instrumentId: AAPL_ID,
        symbol: "AAPL",
        figures: { weightPct: "14.2", limitPct: "10", ceilingPct: "35" },
      },
      {
        kind: "drift",
        severity: "info",
        figures: { bucket: "core", nowPct: "52.0", targetPct: "70", bandPct: "5" },
      },
      {
        kind: "cash_high",
        severity: "info",
        figures: { nowPct: "33.8", targetPct: "10", bandPct: "5" },
      },
      {
        kind: "big_move",
        severity: "info",
        instrumentId: VTI_ID,
        symbol: "VTI",
        figures: { changePct: "-6.1" },
      },
    ],
    mix: { corePct: "52.0", companiesPct: "14.2", cashPct: "33.8" },
    money: "real",
    ...overrides,
  };
}

const never = <T,>() => new Promise<T>(() => {});
const ERROR = { kind: "network", message: "Can't reach ClearStreet.", requestId: "req-42" };

function connect() {
  useSessionStore.getState().setSession({
    state: "connected",
    host: "localhost:4011",
    build: "mock",
    accountIds: [ACCOUNT],
    selectedAccountId: ACCOUNT,
  });
}

const currentMoney = () => useModeStore.getState().state?.money;

function LiveUpdates() {
  usePlanHealthUpdates(currentMoney);
  return null;
}

function renderPage() {
  const client = createQueryClient();
  const utils = render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/today"]}>
        <LiveUpdates />
        <Routes>
          <Route path="/today" element={<TodayPage />} />
          <Route path="/plan" element={<p>Plan page</p>} />
          <Route path="/discover" element={<p>Discover page</p>} />
          <Route path="/holdings" element={<p>Holdings page</p>} />
          <Route path="/coach/consent" element={<p>Coach consent page</p>} />
          <Route path="/instrument/:id" element={<p>Instrument page</p>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { client, ...utils };
}

function card(name: string): HTMLElement {
  return screen.getByRole("region", { name });
}

function happyPath() {
  vi.mocked(ipc.planHealth).mockResolvedValue(health());
  vi.mocked(ipc.planGet).mockResolvedValue(WITH_PLAN);
  vi.mocked(ipc.guidedBroadFunds).mockResolvedValue(FUNDS);
  vi.mocked(ipc.getBalances).mockResolvedValue(BALANCES);
  vi.mocked(ipc.getPositions).mockResolvedValue(POSITIONS);
  vi.mocked(ipc.getInstrument).mockImplementation((id: string) =>
    Promise.resolve({ id, symbol: "AAPL", name: "Apple Inc." } as Instrument),
  );
  vi.mocked(ipc.getResearch).mockResolvedValue({
    kind: "fundamentals",
    data: { sector: "Technology" },
  } as Awaited<ReturnType<typeof ipc.getResearch>>);
}

describe("TodayPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    listeners.clear();
    useSessionStore.getState().reset();
    useModeStore.getState().setState(GUIDED_REAL);
    connect();
  });

  it("loading: skeletons in every data card", () => {
    vi.mocked(ipc.planHealth).mockReturnValue(never());
    vi.mocked(ipc.planGet).mockReturnValue(never());
    vi.mocked(ipc.guidedBroadFunds).mockReturnValue(never());
    vi.mocked(ipc.getBalances).mockReturnValue(never());
    vi.mocked(ipc.getPositions).mockReturnValue(never());

    renderPage();

    expect(screen.getByRole("heading", { name: "Today", level: 1 })).toBeInTheDocument();
    expect(screen.getByTestId("health-loading")).toBeInTheDocument();
    expect(screen.getByTestId("attention-loading")).toBeInTheDocument();
    expect(screen.getByTestId("holdings-loading")).toBeInTheDocument();
    expect(screen.getByTestId("plan-loading")).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });

  it("data: health title, reasons phrased exactly, mix bar, holdings table", async () => {
    happyPath();
    const { container } = renderPage();

    expect(await screen.findByTestId("health-title")).toHaveTextContent("Needs your attention");
    const healthCard = card(TODAY_COPY.health.cardTitle);
    // Up to three reasons on the card, most important first.
    await within(healthCard).findByText(
      "Apple Inc. (AAPL) is 14.2% of your portfolio. Your limit is 10%.",
    );
    expect(
      within(healthCard).getByText("Broad funds are 52.0% of your portfolio. Your plan says 70%."),
    ).toBeInTheDocument();
    expect(within(healthCard).getByText("Cash is 33.8%. Your plan says 10%.")).toBeInTheDocument();
    expect(within(healthCard).queryByText(/moved/)).toBeNull();

    // Mix bar: labelled current vs target (never colour alone).
    expect(
      within(healthCard).getByRole("img", {
        name: "Now: Broad funds 52.0%, Single companies 14.2%, Cash 33.8%",
      }),
    ).toBeInTheDocument();
    expect(
      within(healthCard).getByRole("img", {
        name: "Your plan: Broad funds 70%, Single companies 20%, Cash 10%",
      }),
    ).toBeInTheDocument();

    // Needs your attention: every reason, broad funds named from the shipped list.
    const attention = card(TODAY_COPY.attention.title);
    expect(
      within(attention).getByText("Vanguard Total Stock Market ETF (VTI) moved −6.1% today."),
    ).toBeInTheDocument();
    expect(within(attention).getAllByRole("button", { name: /^Review: / })).toHaveLength(4);

    // Holdings: no cash row; plain-language "what it is"; share of portfolio and the badge.
    const table = await within(card("Holdings")).findByRole("table", { name: "Holdings" });
    const rows = within(table).getAllByRole("row").slice(1);
    expect(rows).toHaveLength(2);
    await within(rows[0]).findByText("Single company · Technology");
    expect(within(rows[0]).getByText("Apple Inc.")).toBeInTheDocument();
    expect(within(rows[0]).getByText("14.2%")).toBeInTheDocument();
    expect(within(rows[0]).getByText("over limit")).toBeInTheDocument();
    expect(within(rows[0]).getByText("$14,200.00")).toBeInTheDocument();
    expect(
      within(rows[1]).getByText("Broad fund: about 3,600 US companies in one fund"),
    ).toBeInTheDocument();
    expect(within(rows[1]).getByText("52.0%")).toBeInTheDocument();
    expect(within(rows[1]).queryByText("over limit")).toBeNull();

    // A plan is accepted: no "Finish your plan" card.
    expect(screen.queryByRole("region", { name: TODAY_COPY.plan.title })).toBeNull();
    expect(unnamedControls(container)).toEqual([]);
  });

  it("rows and Review open the right screens", async () => {
    happyPath();
    const user = userEvent.setup();
    renderPage();

    const attention = await screen.findByRole("region", { name: TODAY_COPY.attention.title });
    await user.click(
      await within(attention).findByRole("button", { name: /^Review: Broad funds are/ }),
    );
    expect(await screen.findByText("Holdings page")).toBeInTheDocument();
  });

  it("Rebalance… leads to Holdings, only for drift and cash reasons (N5-05)", async () => {
    happyPath();
    const user = userEvent.setup();
    renderPage();
    const attention = await screen.findByRole("region", { name: TODAY_COPY.attention.title });
    await within(attention).findByRole("button", { name: /^Review: Broad funds are/ });
    const buttons = within(attention).getAllByRole("button", { name: /^Rebalance…/ });
    expect(buttons).toHaveLength(2);
    expect(buttons[0]).toHaveAccessibleName(/^Rebalance… Broad funds are/);
    await user.click(buttons[0]);
    expect(await screen.findByText("Holdings page")).toBeInTheDocument();
  });

  it("holdings row opens the company page", async () => {
    happyPath();
    const user = userEvent.setup();
    renderPage();
    await user.click(await screen.findByRole("row", { name: /Apple Inc\., open company page/ }));
    expect(await screen.findByText("Instrument page")).toBeInTheDocument();
  });

  it("empty: no reasons and no holdings", async () => {
    happyPath();
    vi.mocked(ipc.planHealth).mockResolvedValue(
      health({
        status: "on_track",
        reasons: [],
        mix: { corePct: "0", companiesPct: "0", cashPct: "100.0" },
      }),
    );
    vi.mocked(ipc.getPositions).mockResolvedValue([]);
    const user = userEvent.setup();
    renderPage();

    expect(await screen.findByTestId("health-title")).toHaveTextContent("You're on track");
    expect(await screen.findByText(TODAY_COPY.attention.empty)).toBeInTheDocument();
    expect(await screen.findByText(TODAY_COPY.holdings.empty)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Open Discover" }));
    expect(await screen.findByText("Discover page")).toBeInTheDocument();
  });

  it("no plan: 'No plan yet' with 'Make my plan', and the 'Finish your plan' card", async () => {
    happyPath();
    vi.mocked(ipc.planHealth).mockResolvedValue(health({ status: "no_plan", reasons: [] }));
    vi.mocked(ipc.planGet).mockResolvedValue(NO_PLAN);
    const user = userEvent.setup();
    renderPage();

    expect(await screen.findByTestId("health-title")).toHaveTextContent("No plan yet");
    const finish = await screen.findByRole("region", { name: TODAY_COPY.plan.title });
    expect(within(finish).getByText(TODAY_COPY.plan.body)).toBeInTheDocument();
    // Without a plan only the current mix is drawn.
    expect(screen.queryByRole("img", { name: /^Your plan:/ })).toBeNull();
    await user.click(within(finish).getByRole("button", { name: "Finish my plan" }));
    expect(await screen.findByText("Plan page")).toBeInTheDocument();
  });

  it("no plan: 'Make my plan' goes to /plan", async () => {
    happyPath();
    vi.mocked(ipc.planHealth).mockResolvedValue(health({ status: "no_plan", reasons: [] }));
    vi.mocked(ipc.planGet).mockResolvedValue(NO_PLAN);
    const user = userEvent.setup();
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Make my plan" }));
    expect(await screen.findByText("Plan page")).toBeInTheDocument();
  });

  it("titles the other statuses", async () => {
    happyPath();
    vi.mocked(ipc.planHealth).mockResolvedValue(health({ status: "slightly_off" }));
    const first = renderPage();
    expect(await screen.findByTestId("health-title")).toHaveTextContent("Slightly off your plan");
    first.unmount();

    vi.mocked(ipc.planHealth).mockResolvedValue(
      health({ status: "unknown", reasons: [], mix: null }),
    );
    renderPage();
    expect(await screen.findByTestId("health-title")).toHaveTextContent(
      "Can't check your plan right now",
    );
    expect(screen.queryByTestId("mix-bar")).toBeNull();
  });

  it("error: message, request ID and Retry in each card", async () => {
    vi.mocked(ipc.planHealth).mockRejectedValue(ERROR);
    vi.mocked(ipc.planGet).mockRejectedValue(ERROR);
    vi.mocked(ipc.guidedBroadFunds).mockResolvedValue(FUNDS);
    vi.mocked(ipc.getBalances).mockResolvedValue(BALANCES);
    vi.mocked(ipc.getPositions).mockRejectedValue(ERROR);
    const user = userEvent.setup();
    renderPage();

    await waitFor(() => expect(screen.getAllByRole("alert")).toHaveLength(4));
    for (const name of [
      TODAY_COPY.health.cardTitle,
      TODAY_COPY.attention.title,
      "Holdings",
      TODAY_COPY.plan.title,
    ]) {
      const c = card(name);
      expect(within(c).getByText("Can't reach ClearStreet.")).toBeInTheDocument();
      expect(within(c).getByText("req-42")).toBeInTheDocument();
    }

    vi.mocked(ipc.planHealth).mockResolvedValue(health());
    await user.click(
      within(card(TODAY_COPY.health.cardTitle)).getByRole("button", { name: "Retry" }),
    );
    expect(await screen.findByTestId("health-title")).toHaveTextContent("Needs your attention");
  });

  it("stale: data stays visible with an amber 'stale' age", async () => {
    happyPath();
    vi.mocked(ipc.planHealth).mockResolvedValue(
      health({ at: new Date(Date.now() - 10 * 60_000).toISOString() }),
    );
    renderPage();

    expect(await screen.findByTestId("health-title")).toHaveTextContent("Needs your attention");
    const stale = within(card(TODAY_COPY.health.cardTitle)).getByText(/^Checked stale · /);
    expect(stale).toHaveAttribute("data-stale", "true");
    expect(
      within(card(TODAY_COPY.attention.title)).getByText(/^Checked stale · /),
    ).toBeInTheDocument();
  });

  it("holdings show their age from the portfolio poller", async () => {
    happyPath();
    renderPage();
    const holdings = card("Holdings");
    const age = await within(holdings).findByText(/^Holdings · /);
    expect(age).toHaveAttribute("data-stale", "false");
  });

  it("plan-health event updates the cache", async () => {
    happyPath();
    renderPage();
    expect(await screen.findByTestId("health-title")).toHaveTextContent("Needs your attention");

    act(() => {
      listeners.get("plan-health")?.({
        payload: health({
          status: "needs_attention",
          reasons: [
            { kind: "key_expiring", severity: "warn", figures: { days: "3" } },
            { kind: "unknown_order", severity: "warn", figures: { count: "1" } },
            {
              kind: "history_short",
              severity: "info",
              instrumentId: AAPL_ID,
              symbol: "AAPL",
              figures: { days: "4" },
            },
          ],
        }),
      });
    });

    const attention = card(TODAY_COPY.attention.title);
    expect(
      await within(attention).findByText("Your ClearStreet key expires in 3 days."),
    ).toBeInTheDocument();
    expect(
      within(attention).getByText("An order's result isn't confirmed yet. Check Orders."),
    ).toBeInTheDocument();
    expect(
      within(attention).getByText(
        "InvestPro has only 4 days of prices for Apple Inc. (AAPL), so some numbers aren't shown yet.",
      ),
    ).toBeInTheDocument();
    // Orders isn't a Guided screen: the unknown-order line has no Review button.
    expect(within(attention).getAllByRole("button", { name: /^Review: / })).toHaveLength(2);
  });

  it("drops a plan-health event for the other money (computed before a switch)", async () => {
    happyPath();
    renderPage();
    expect(await screen.findByTestId("health-title")).toHaveTextContent("Needs your attention");
    // Guided Real is shown; a stale practice payload arrives.
    act(() => {
      listeners.get("plan-health")?.({
        payload: health({ status: "on_track", reasons: [], money: "practice" }),
      });
    });
    expect(screen.getByTestId("health-title")).toHaveTextContent("Needs your attention");
  });

  it("practice money without a practice account: empty, never the real account", async () => {
    happyPath();
    useModeStore.getState().setState({ ...GUIDED_REAL, money: "practice" });
    vi.mocked(ipc.planHealth).mockResolvedValue(
      health({ status: "unknown", reasons: [], mix: null, money: "practice" }),
    );
    vi.mocked(ipc.paperGetAccount).mockResolvedValue(null);
    vi.mocked(ipc.paperGetPositions).mockResolvedValue([]);
    renderPage();

    expect(await screen.findByText(TODAY_COPY.holdings.empty)).toBeInTheDocument();
    expect(ipc.getPositions).not.toHaveBeenCalled();
    expect(ipc.getBalances).not.toHaveBeenCalled();
  });

  it("practice money: holdings come from the paper account (N2-03)", async () => {
    happyPath();
    useModeStore.getState().setState({ ...GUIDED_REAL, money: "practice" });
    vi.mocked(ipc.planHealth).mockResolvedValue(
      health({ status: "unknown", reasons: [], mix: null, money: "practice" }),
    );
    vi.mocked(ipc.paperGetAccount).mockResolvedValue({
      id: "pa-1",
      startingCash: "10000",
      cash: "8000",
      equity: "10000",
      marketValue: "2000",
      createdAt: "2026-12-10T15:00:00Z",
      resetCount: 0,
    });
    vi.mocked(ipc.paperGetPositions).mockResolvedValue([
      {
        instrumentId: AAPL_ID,
        symbol: "AAPL",
        name: "Apple Inc.",
        quantity: "10",
        avgPrice: "190",
        costBasis: "1900",
        lastPrice: "200",
        marketValue: "2000",
        unrealizedPnl: "100",
        unrealizedPnlPct: "5.26",
      },
    ]);
    renderPage();

    const holdings = card(TODAY_COPY.holdings.title);
    const row = await within(holdings).findByRole("row", { name: /Apple Inc\./ });
    expect(within(row).getByText("$2,000.00")).toBeInTheDocument();
    expect(within(row).getByText("+$100.00")).toBeInTheDocument();
    expect(within(row).getByText("(+5.26%)")).toBeInTheDocument();
    // 2,000 of 10,000 equity; above the plan's limit for a single company.
    expect(within(row).getByText("20.0%")).toBeInTheDocument();
    expect(within(row).getByText(TODAY_COPY.holdings.overLimit)).toBeInTheDocument();
    expect(ipc.getPositions).not.toHaveBeenCalled();
    expect(ipc.getBalances).not.toHaveBeenCalled();
  });

  it("with the coach off, the brief card offers to set it up", async () => {
    happyPath();
    const user = userEvent.setup();
    renderPage();

    const brief = card(TODAY_COPY.brief.title);
    expect(await within(brief).findByText(TODAY_COPY.brief.off)).toBeInTheDocument();
    expect(within(brief).getByText(COACH_COPY.disclaimer)).toBeInTheDocument();
    expect(within(brief).queryByRole("button", { name: "Get today's brief" })).toBeNull();
    await user.click(within(brief).getByRole("button", { name: "Set up the coach" }));
    expect(await screen.findByText("Coach consent page")).toBeInTheDocument();
  });
});
