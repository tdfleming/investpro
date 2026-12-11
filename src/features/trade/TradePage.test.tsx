// N3-05: the Guided trade stepper (UI_SPEC §10.6): every step's copy, the debounced plan,
// blocks, the gauge, the facts with "Coach unavailable…", preview with the plan id (real
// and practice), the cool-off countdown, Rust's dialogs being declined, the results, and a
// keyboard-only run. Only the commands this screen may call are mocked.
import { QueryClientProvider, focusManager, onlineManager } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { PRACTICE_BADGE_LABEL } from "../../components/PracticeBadge";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type {
  GuidedOrderPlan,
  Instrument,
  ModeState,
  PaperPosition,
  PretradeReview,
  PreviewResult,
} from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { COACH_COPY } from "../coach/copy";
import { NEW, ON, TEXT_CHANGED, answer, appError, deferred } from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";
import { TRADE_COPY } from "./copy";
import { TradePage } from "./TradePage";
import { secondsUntil } from "./useOrderReview";

type Listener = (e: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

vi.mock("../../lib/ipc", () => ({
  coachStatus: vi.fn(),
  coachPretradeReview: vi.fn(),
  coachFeedback: vi.fn(),
  getInstrument: vi.fn(),
  searchInstruments: vi.fn(),
  guidedPlanOrder: vi.fn(),
  previewBatch: vi.fn(),
  submitBatch: vi.fn(),
  paperPreview: vi.fn(),
  paperSubmit: vi.fn(),
  journalAdd: vi.fn(),
  journalList: vi.fn(),
  getPositions: vi.fn(),
  paperGetPositions: vi.fn(),
  getMarketStatus: vi.fn(),
  getLiveTrading: vi.fn(),
  learnGlossary: vi.fn(),
  planGet: vi.fn(),
}));

const ID = "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b";
const NAME = "Apple Inc. (AAPL)";

function instrument(o: Partial<Instrument> = {}): Instrument {
  return {
    id: ID,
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
    tick_rules: [],
    ...o,
  };
}

function plan(o: Partial<GuidedOrderPlan> = {}): GuidedOrderPlan {
  return {
    planId: "plan-1",
    draft: {
      draftId: "d-1",
      symbol: "AAPL",
      instrumentId: ID,
      side: "BUY",
      quantity: "2",
      orderType: "LIMIT",
      limitPrice: "211.20",
      timeInForce: "DAY",
      strategy: "SOR",
      extendedHours: false,
      source: "ticket",
    },
    price: "210.14",
    limitPrice: "211.20",
    quantity: "2",
    estimatedAmount: "422.40",
    weightBeforePct: "0",
    weightAfterPct: "4.2",
    cashAfter: "9577.60",
    facts: [
      { kind: "fits_plan", level: "ok", figures: { weightPct: "4.2", limitPct: "10" } },
      { kind: "cash_after", level: "ok", figures: { cash: "9577.60" } },
      { kind: "earnings_soon", level: "warn", figures: { date: "2026-12-11" } },
    ],
    blocks: [],
    ...o,
  };
}

function preview(o: Partial<PreviewResult> = {}): PreviewResult {
  return {
    token: "pt-1",
    expiresAt: new Date(Date.now() + 60_000).toISOString(),
    entries: [
      {
        clientOrderId: "pp-1",
        draftId: "d-1",
        ok: true,
        summary: "BUY 2 AAPL LMT 211.20 DAY",
        netAmount: "-422.40",
        grossAmount: "422.40",
        buyingPowerAfter: "9577.60",
        buyingPowerChange: "-422.40",
        equityAfter: "10000",
        errors: [],
      },
    ],
    readyCount: 1,
    rejectedCount: 0,
    guided: { warnings: [] },
    ...o,
  };
}

const GUIDED: ModeState = {
  mode: "guided",
  money: "practice",
  canTurnOnPro: false,
  proBlockers: ["plan_not_accepted"],
  epoch: 3,
};

const POSITION: PaperPosition = {
  instrumentId: ID,
  symbol: "AAPL",
  name: "Apple Inc.",
  quantity: "5",
  avgPrice: "200",
  costBasis: "1000",
  lastPrice: "210",
  marketValue: "1050",
  unrealizedPnl: "50",
  unrealizedPnlPct: "5",
};

function setMoney(money: "practice" | "real") {
  useModeStore.getState().setState({ ...GUIDED, money });
}

function renderAt(path: string, client = createQueryClient()) {
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={[path]}>
        <Routes>
          <Route path="/trade" element={<TradePage />} />
          <Route path="/trade/:instrumentId" element={<TradePage />} />
          <Route path="/today" element={<h1>Today page</h1>} />
          <Route path="/coach/consent" element={<h1>Consent page</h1>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const next = () => screen.getByRole("button", { name: TRADE_COPY.next });
const stepHeading = () => screen.getByRole("heading", { level: 2 });

/** Steps 1–3 for a practice/real buy of AAPL: reason, $500. */
async function throughAmount(user: ReturnType<typeof userEvent.setup>, reason = "core_plan") {
  await screen.findByText(TRADE_COPY.chosen(NAME));
  await user.click(next());
  await user.click(screen.getByRole("radio", { name: reasonLabel(reason) }));
  await user.click(next());
  await user.type(screen.getByLabelText(TRADE_COPY.dollarsField), "500");
  await screen.findByText(TRADE_COPY.aboutShares("2", "210.14"));
  await waitFor(() => expect(next()).toBeEnabled());
}

function reasonLabel(r: string): string {
  return {
    core_plan: "It's part of my core plan",
    recommended: "Someone recommended it",
    going_up_fast: "It's going up fast",
    need_cash: "I need the cash",
  }[r] as string;
}

describe("TradePage", () => {
  beforeEach(() => {
    listeners.clear();
    vi.mocked(ipc.coachStatus).mockReset().mockResolvedValue(NEW);
    vi.mocked(ipc.coachPretradeReview).mockReset();
    vi.mocked(ipc.getInstrument).mockReset().mockResolvedValue(instrument());
    vi.mocked(ipc.searchInstruments).mockReset().mockResolvedValue([]);
    vi.mocked(ipc.guidedPlanOrder).mockReset().mockResolvedValue(plan());
    vi.mocked(ipc.previewBatch)
      .mockReset()
      .mockResolvedValue(preview({ token: "pv-1" }));
    vi.mocked(ipc.paperPreview).mockReset().mockResolvedValue(preview());
    vi.mocked(ipc.submitBatch).mockReset();
    vi.mocked(ipc.paperSubmit).mockReset();
    vi.mocked(ipc.journalAdd).mockReset();
    vi.mocked(ipc.journalList).mockReset().mockResolvedValue({ items: [] });
    vi.mocked(ipc.getPositions).mockReset().mockResolvedValue([]);
    vi.mocked(ipc.paperGetPositions).mockReset().mockResolvedValue([POSITION]);
    vi.mocked(ipc.getMarketStatus)
      .mockReset()
      .mockReturnValue(new Promise(() => {}));
    vi.mocked(ipc.getLiveTrading).mockReset().mockResolvedValue(true);
    vi.mocked(ipc.learnGlossary).mockReset().mockResolvedValue([]);
    vi.mocked(ipc.planGet).mockReset().mockResolvedValue({ accepted: null, draft: null });
    useSessionStore.getState().setSession({
      state: "connected",
      host: "mock",
      build: "mock",
      accountIds: [1],
      selectedAccountId: 1,
    });
    setMoney("practice");
  });

  it("practice buy: every step's copy, the plan request, preview with the plan id, results", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.paperSubmit).mockResolvedValue({
      filled: [
        {
          id: "pp-1",
          draft: plan().draft,
          status: "filled",
          filledPrice: "210.14",
          createdAt: "2026-12-10T15:00:00Z",
          updatedAt: "2026-12-10T15:00:00Z",
        },
      ],
      open: [],
      rejected: [],
    });
    renderAt(`/trade/${ID}?side=buy`);

    // Header and stepper.
    expect(screen.getByRole("heading", { name: "Trade" })).toBeInTheDocument();
    expect(screen.getAllByRole("img", { name: PRACTICE_BADGE_LABEL }).length).toBeGreaterThan(0);
    const steps = screen.getByRole("navigation", { name: "Trade steps" });
    expect(within(steps).getAllByRole("listitem")).toHaveLength(6);
    expect(within(steps).getByText("Step 1 of 6: What").closest("li")).toHaveAttribute(
      "aria-current",
      "step",
    );

    // 1. What
    expect(stepHeading()).toHaveTextContent("What do you want to trade?");
    expect(await screen.findByText(TRADE_COPY.chosen(NAME))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Buy" })).toHaveAttribute("aria-pressed", "true");
    expect(unnamedControls()).toEqual([]);
    await user.click(next());

    // 2. Why (required)
    expect(stepHeading()).toHaveTextContent(`Why are you buying ${NAME}?`);
    expect(stepHeading()).toHaveFocus();
    for (const label of [
      "It's part of my core plan",
      "I believe in the company long-term",
      "Rebalancing to my plan",
      "Someone recommended it",
      "It's going up fast",
      "Other",
    ]) {
      expect(screen.getByRole("radio", { name: label })).toBeInTheDocument();
    }
    expect(screen.queryByRole("radio", { name: "I need the cash" })).not.toBeInTheDocument();
    await user.click(next());
    expect(await screen.findByText(TRADE_COPY.reasonRequired)).toBeInTheDocument();
    expect(stepHeading()).toHaveTextContent("Why are you buying");
    await user.click(screen.getByRole("radio", { name: "Someone recommended it" }));
    expect(screen.getByText(TRADE_COPY.recommendedTip)).toBeInTheDocument();
    await user.click(screen.getByRole("radio", { name: "It's going up fast" }));
    expect(screen.getByText(TRADE_COPY.goingUpFastTip)).toBeInTheDocument();
    await user.type(screen.getByLabelText("Anything else? (optional)"), "  Long run  ");
    await user.click(next());

    // 3. How much
    expect(stepHeading()).toHaveTextContent("How much?");
    expect(next()).toBeDisabled();
    await user.type(screen.getByLabelText(TRADE_COPY.dollarsField), "500");
    expect(await screen.findByText("About 2 shares at 210.14")).toBeInTheDocument();
    expect(ipc.guidedPlanOrder).toHaveBeenCalledTimes(1);
    expect(ipc.guidedPlanOrder).toHaveBeenCalledWith({
      instrumentId: ID,
      side: "BUY",
      amount: { dollars: "500" },
      orderType: "LIMIT",
      timeInForce: "DAY",
      reason: "going_up_fast",
      reasonNote: "Long run",
    });
    expect(
      screen.getByText(`${NAME} would be 4.2% of your portfolio (limit 10%)`),
    ).toBeInTheDocument();
    expect(screen.getByTestId("plan-gauge")).toHaveAccessibleName(
      "Share of your portfolio after this order: 4.2%. Limit 10%. Ceiling 35%.",
    );
    expect(screen.getByText("Cash left after: $9,577.60")).toBeInTheDocument();
    await waitFor(() => expect(next()).toBeEnabled());
    await user.click(next());

    // 4. How
    expect(stepHeading()).toHaveTextContent("How we'll place it");
    expect(screen.getByTestId("how-text")).toHaveTextContent(
      "A protected buy: a limit order at 211.20, a little above today's ask price, for today only. It won't fill at a worse price.",
    );
    expect(screen.getByRole("button", { name: TRADE_COPY.changeHow })).toBeInTheDocument();
    await user.click(next());

    // 5. Coach check, with the coach off
    expect(stepHeading()).toHaveTextContent("Before you decide");
    const facts = screen.getByTestId("fact-list");
    expect(within(facts).getByText("Fits your plan's limits.")).toBeInTheDocument();
    expect(within(facts).getByText("You'd have $9,577.60 cash left.")).toBeInTheDocument();
    expect(
      within(facts).getByText(
        `${NAME} reports earnings on Dec 11, 2026. Prices often move a lot around earnings.`,
      ),
    ).toBeInTheDocument();
    expect(within(facts).getByRole("img", { name: "Heads up" })).toBeInTheDocument();
    expect(
      await screen.findByText("Coach unavailable. These checks still apply."),
    ).toBeInTheDocument();
    expect(ipc.coachPretradeReview).not.toHaveBeenCalled();
    await user.click(next());

    // 6. Review and confirm
    expect(stepHeading()).toHaveTextContent("Review and confirm");
    await waitFor(() => expect(ipc.paperPreview).toHaveBeenCalledWith([plan().draft], "plan-1"));
    expect(ipc.previewBatch).not.toHaveBeenCalled();
    expect(screen.getByText(`Buy about 2 shares of ${NAME} at up to 211.20`)).toBeInTheDocument();
    expect(screen.getByText("Estimated cost: $422.40")).toBeInTheDocument();
    expect(screen.getByText(TRADE_COPY.assumesLimit)).toBeInTheDocument();
    expect(screen.getByText("Practice money")).toBeInTheDocument();
    const send = await screen.findByRole("button", { name: "Send order…" });
    await waitFor(() => expect(send).toBeEnabled());
    await user.click(send);
    expect(ipc.paperSubmit).toHaveBeenCalledWith("pt-1");
    expect(ipc.submitBatch).not.toHaveBeenCalled();

    // Results
    expect(await screen.findByText("Practice order filled at 210.14.")).toBeInTheDocument();
    const results = screen.getByTestId("trade-results");
    expect(within(results).getByRole("img", { name: PRACTICE_BADGE_LABEL })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: TRADE_COPY.back })).not.toBeInTheDocument();
    vi.mocked(ipc.journalAdd).mockResolvedValue({
      id: "j-1",
      money: "practice",
      kind: "note",
      facts: [],
      clientOrderIds: [],
      outcome: null,
      createdAt: "",
      updatedAt: "",
    });
    await user.type(screen.getByLabelText("Add a note to your journal"), "First one");
    await user.click(screen.getByRole("button", { name: TRADE_COPY.saveNote }));
    expect(ipc.journalAdd).toHaveBeenCalledWith({
      money: "practice",
      instrumentId: ID,
      note: "First one",
    });
    expect(await screen.findByText(TRADE_COPY.noteSaved)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(await screen.findByText("Today page")).toBeInTheDocument();
  });

  describe("coach check", () => {
    const UNAVAILABLE = "Coach unavailable. These checks still apply.";
    const review = (o: Partial<PretradeReview> = {}): PretradeReview => ({
      facts: plan().facts,
      answer: answer({ route: "pretrade_review", text: "It stays under your limit." }),
      ...o,
    });
    const back = () => screen.getByRole("button", { name: TRADE_COPY.back });
    const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 20)));

    async function toCheck(user: ReturnType<typeof userEvent.setup>) {
      vi.mocked(ipc.coachStatus).mockResolvedValue(ON);
      const client = createQueryClient();
      renderAt(`/trade/${ID}?side=buy`, client);
      await throughAmount(user);
      await user.click(next());
      await user.click(next());
      expect(stepHeading()).toHaveTextContent("Before you decide");
      return client;
    }

    it("facts at once, then the note; Next never waits for it", async () => {
      const user = userEvent.setup();
      const answered = deferred<PretradeReview>();
      vi.mocked(ipc.coachPretradeReview).mockReturnValue(answered.promise);
      await toCheck(user);
      expect(screen.getByTestId("fact-list")).toHaveTextContent("Fits your plan's limits.");
      expect(await screen.findByText(COACH_COPY.checkLoading)).toBeInTheDocument();
      expect(next()).toBeEnabled();
      answered.resolve(review());
      const note = await screen.findByTestId("coach-note");
      expect(note).toHaveTextContent("It stays under your limit.");
      expect(note).toHaveTextContent(COACH_COPY.disclaimer);
      expect(screen.queryByText(UNAVAILABLE)).not.toBeInTheDocument();
      expect(unnamedControls()).toEqual([]);
    });

    it("sending feedback on the note doesn't press Next", async () => {
      const user = userEvent.setup();
      vi.mocked(ipc.coachPretradeReview).mockResolvedValue(review());
      vi.mocked(ipc.coachFeedback).mockResolvedValue(undefined);
      await toCheck(user);
      await user.click(await screen.findByRole("button", { name: "Not helpful" }));
      await user.click(screen.getByRole("button", { name: "Send feedback" }));
      expect(ipc.coachFeedback).toHaveBeenCalledExactlyOnceWith("answer-1", "down", undefined);
      expect(stepHeading()).toHaveTextContent("Before you decide");
    });

    it("asks once per plan: not on Back and Next, focus, reconnect or 'refetch everything'", async () => {
      const user = userEvent.setup();
      vi.mocked(ipc.coachPretradeReview).mockResolvedValue(review());
      const client = await toCheck(user);
      await screen.findByTestId("coach-note");
      await user.click(back());
      await user.click(next());
      expect(await screen.findByTestId("coach-note")).toBeInTheDocument();
      await act(async () => {
        focusManager.setFocused(false);
        focusManager.setFocused(true);
        onlineManager.setOnline(false);
        onlineManager.setOnline(true);
        await client.invalidateQueries();
      });
      focusManager.setFocused(undefined);
      await settle();
      expect(ipc.coachPretradeReview).toHaveBeenCalledExactlyOnceWith("plan-1");
    });

    it("a plan replaced underneath is sent only when the user asks", async () => {
      const user = userEvent.setup();
      vi.mocked(ipc.coachPretradeReview).mockResolvedValue(review());
      await toCheck(user);
      await screen.findByTestId("coach-note");
      await user.click(next());
      vi.mocked(ipc.guidedPlanOrder).mockResolvedValue(plan({ planId: "plan-2" }));
      await user.click(back());
      await user.click(await screen.findByRole("button", { name: COACH_COPY.checkAsk }));
      expect(vi.mocked(ipc.coachPretradeReview).mock.calls).toEqual([["plan-1"], ["plan-2"]]);
      expect(await screen.findByTestId("coach-note")).toBeInTheDocument();
    });

    it.each([
      ["the command fails", () => Promise.reject(appError("blocked", "This plan has expired."))],
      [
        "the coach fails",
        () => Promise.resolve(review({ answer: null, coachError: appError("api", "Down.") })),
      ],
    ])("%s: the facts, the fixed line, and Next works; no retry", async (_, reply) => {
      const user = userEvent.setup();
      vi.mocked(ipc.coachPretradeReview).mockImplementation(reply);
      await toCheck(user);
      expect(await screen.findByText(UNAVAILABLE)).toBeInTheDocument();
      expect(screen.getByTestId("fact-list")).toBeInTheDocument();
      await user.click(back());
      await user.click(next());
      await settle();
      expect(ipc.coachPretradeReview).toHaveBeenCalledTimes(1);
      await user.click(next());
      expect(stepHeading()).toHaveTextContent("Review and confirm");
    });

    it("over the monthly limit: says so too", async () => {
      const user = userEvent.setup();
      const limit = COACH_COPY.capReached("$10.00");
      vi.mocked(ipc.coachPretradeReview).mockResolvedValue(
        review({ answer: null, coachError: appError("blocked", limit) }),
      );
      await toCheck(user);
      expect(await screen.findByText(`${UNAVAILABLE} ${limit}`)).toBeInTheDocument();
    });

    it("new consent text: the facts, and the way to the text", async () => {
      const user = userEvent.setup();
      vi.mocked(ipc.coachStatus).mockResolvedValue(TEXT_CHANGED);
      renderAt(`/trade/${ID}?side=buy`);
      await throughAmount(user);
      await user.click(next());
      await user.click(next());
      expect(await screen.findByText(UNAVAILABLE)).toBeInTheDocument();
      expect(screen.getByText(COACH_COPY.textChanged)).toBeInTheDocument();
      expect(next()).toBeEnabled();
      expect(ipc.coachPretradeReview).not.toHaveBeenCalled();
      await user.click(screen.getByRole("button", { name: "Review what's sent" }));
      expect(screen.getByRole("heading", { name: "Consent page" })).toBeInTheDocument();
    });
  });

  it("re-plans once, ≥ 500 ms after the last keystroke", async () => {
    const user = userEvent.setup();
    renderAt(`/trade/${ID}`);
    await screen.findByText(TRADE_COPY.chosen(NAME));
    await user.click(next());
    await user.click(screen.getByRole("radio", { name: "It's part of my core plan" }));
    await user.click(next());
    await user.type(screen.getByLabelText(TRADE_COPY.dollarsField), "150");
    await new Promise((r) => setTimeout(r, 300));
    expect(ipc.guidedPlanOrder).not.toHaveBeenCalled();
    await screen.findByTestId("plan-summary");
    expect(ipc.guidedPlanOrder).toHaveBeenCalledTimes(1);
    expect(vi.mocked(ipc.guidedPlanOrder).mock.calls[0][0].amount).toEqual({ dollars: "150" });
    // Shares instead of dollars is a new plan.
    await user.click(screen.getByRole("button", { name: TRADE_COPY.shares }));
    await user.type(screen.getByLabelText(TRADE_COPY.sharesField), "3");
    await waitFor(() => expect(ipc.guidedPlanOrder).toHaveBeenCalledTimes(2));
    expect(vi.mocked(ipc.guidedPlanOrder).mock.calls[1][0].amount).toEqual({ quantity: "3" });
  });

  it("a block shows Rust's message and keeps Next disabled", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.guidedPlanOrder).mockResolvedValue(
      plan({
        weightAfterPct: "40",
        blocks: [
          {
            code: "guided_concentration_ceiling",
            message: "This would make AAPL 40% of your portfolio. Your plan's hard ceiling is 35%.",
          },
        ],
      }),
    );
    renderAt(`/trade/${ID}`);
    await screen.findByText(TRADE_COPY.chosen(NAME));
    await user.click(next());
    await user.click(screen.getByRole("radio", { name: "It's part of my core plan" }));
    await user.click(next());
    await user.type(screen.getByLabelText(TRADE_COPY.dollarsField), "9000");
    const blocks = await screen.findByTestId("plan-blocks");
    expect(blocks).toHaveTextContent(
      "This would make AAPL 40% of your portfolio. Your plan's hard ceiling is 35%.",
    );
    expect(blocks).toHaveAttribute("role", "alert");
    expect(next()).toBeDisabled();
    await user.click(next());
    expect(stepHeading()).toHaveTextContent("How much?");
  });

  it("a plan error (e.g. selling more than owned) shows Rust's text", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.guidedPlanOrder).mockRejectedValue({
      kind: "validation",
      message: "Check the highlighted fields.",
      details: { amount: "Enter an amount." },
    });
    renderAt(`/trade/${ID}`);
    await screen.findByText(TRADE_COPY.chosen(NAME));
    await user.click(next());
    await user.click(screen.getByRole("radio", { name: "It's part of my core plan" }));
    await user.click(next());
    await user.type(screen.getByLabelText(TRADE_COPY.dollarsField), "1");
    expect(await screen.findByRole("alert")).toHaveTextContent("Enter an amount.");
    expect(next()).toBeDisabled();
  });

  it("real buy: preview_batch with the plan id; live trading off disables Send", async () => {
    setMoney("real");
    vi.mocked(ipc.getLiveTrading).mockResolvedValue(false);
    vi.mocked(ipc.submitBatch).mockResolvedValue({
      accepted: [{ clientOrderId: "ip-1", orderId: "o-1", status: "NEW" }],
      rejected: [],
      unknown: [],
    });
    const user = userEvent.setup();
    renderAt(`/trade/${ID}`);
    expect(screen.getByText("REAL MONEY")).toBeInTheDocument();
    expect(screen.queryByRole("img", { name: PRACTICE_BADGE_LABEL })).not.toBeInTheDocument();
    await throughAmount(user);
    await user.click(next());
    await user.click(next());
    await user.click(next());
    await waitFor(() => expect(ipc.previewBatch).toHaveBeenCalledWith([plan().draft], "plan-1"));
    expect(ipc.paperPreview).not.toHaveBeenCalled();
    expect(await screen.findByText("Real money")).toBeInTheDocument();
    expect(await screen.findByText(TRADE_COPY.liveOff)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Send order…" })).toBeDisabled();

    // The top-bar switch turns live trading on.
    act(() => listeners.get("live-trading-changed")?.({ payload: { on: true } }));
    await waitFor(() => expect(screen.getByRole("button", { name: "Send order…" })).toBeEnabled());
    await user.click(screen.getByRole("button", { name: "Send order…" }));
    expect(ipc.submitBatch).toHaveBeenCalledWith("pv-1");
    expect(await screen.findByText("Order sent.")).toBeInTheDocument();
  });

  it("declining Rust's acknowledgment or confirm dialog shows nothing and keeps the preview", async () => {
    setMoney("real");
    vi.mocked(ipc.previewBatch).mockResolvedValue(
      preview({
        token: "pv-1",
        guided: {
          warnings: [],
          acknowledge: { symbol: "AAPL", weightAfterPct: "12", limitPct: "10", kind: "company" },
        },
      }),
    );
    vi.mocked(ipc.submitBatch)
      .mockRejectedValueOnce({ kind: "cancelled_by_user", message: "Cancelled." })
      .mockRejectedValueOnce({ kind: "cancelled_by_user", message: "Cancelled." })
      .mockResolvedValueOnce({ accepted: [], rejected: [], unknown: [{ clientOrderId: "ip-1" }] });
    const user = userEvent.setup();
    renderAt(`/trade/${ID}`);
    await throughAmount(user);
    await user.click(next());
    await user.click(next());
    await user.click(next());
    expect(await screen.findByText(TRADE_COPY.ackNote)).toBeInTheDocument();
    const send = await screen.findByRole("button", { name: "Send order…" });
    await waitFor(() => expect(send).toBeEnabled());
    await user.click(send); // acknowledgment declined
    await user.click(send); // submit dialog declined
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(send).toBeEnabled();
    expect(ipc.previewBatch).toHaveBeenCalledTimes(1);
    await user.click(send);
    expect(vi.mocked(ipc.submitBatch).mock.calls.map((c) => c[0])).toEqual([
      "pv-1",
      "pv-1",
      "pv-1",
    ]);
    // Unknown outcome: §5.4's UNKNOWN text, nothing to send again.
    expect(await screen.findByText(TRADE_COPY.unknown)).toBeInTheDocument();
  });

  it("an error that may have left the app drops the preview (never one click from resending)", async () => {
    vi.mocked(ipc.paperSubmit).mockRejectedValue({ kind: "network", message: "Network down." });
    const user = userEvent.setup();
    renderAt(`/trade/${ID}`);
    await throughAmount(user);
    await user.click(next());
    await user.click(next());
    await user.click(next());
    const send = await screen.findByRole("button", { name: "Send order…" });
    await waitFor(() => expect(send).toBeEnabled());
    await user.click(send);
    expect(await screen.findByRole("alert")).toHaveTextContent("Network down.");
    expect(screen.getByRole("button", { name: "Send order…" })).toBeDisabled();
    expect(screen.getByRole("button", { name: TRADE_COPY.previewAgain })).toBeInTheDocument();
  });

  it("a blocked submit (e.g. Rust's cool-off) shows the message and keeps the token", async () => {
    vi.mocked(ipc.paperSubmit)
      .mockRejectedValueOnce({
        kind: "blocked",
        message: "Take a moment: this order is 25% of your portfolio. You can submit in 3 s.",
      })
      .mockResolvedValueOnce({ filled: [], open: [], rejected: [] });
    const user = userEvent.setup();
    renderAt(`/trade/${ID}`);
    await throughAmount(user);
    await user.click(next());
    await user.click(next());
    await user.click(next());
    const send = await screen.findByRole("button", { name: "Send order…" });
    await waitFor(() => expect(send).toBeEnabled());
    await user.click(send);
    expect(await screen.findByRole("alert")).toHaveTextContent("Take a moment");
    expect(send).toBeEnabled();
    await user.click(send);
    expect(vi.mocked(ipc.paperSubmit).mock.calls.map((c) => c[0])).toEqual(["pt-1", "pt-1"]);
  });

  it("cool-off: the button counts down from coolOffUntil and stays disabled until then", async () => {
    vi.mocked(ipc.paperPreview).mockImplementation(() =>
      Promise.resolve(
        preview({
          guided: { warnings: [], coolOffUntil: new Date(Date.now() + 2_000).toISOString() },
        }),
      ),
    );
    vi.mocked(ipc.paperSubmit).mockResolvedValue({
      filled: [],
      open: [
        {
          id: "pp-1",
          draft: plan().draft,
          status: "open",
          limitPrice: "211.20",
          createdAt: "",
          updatedAt: "",
        },
      ],
      rejected: [],
    });
    const user = userEvent.setup();
    renderAt(`/trade/${ID}`);
    await throughAmount(user);
    await user.click(next());
    await user.click(next());
    await user.click(next());
    const waiting = await screen.findByRole("button", { name: /You can send in [12] s/ });
    expect(waiting).toBeDisabled();
    expect(document.querySelector('[aria-live="polite"]')).toHaveTextContent(
      "You can send in 10 s",
    );
    await user.click(waiting);
    expect(ipc.paperSubmit).not.toHaveBeenCalled();
    const send = await screen.findByRole("button", { name: "Send order…" }, { timeout: 3_000 });
    expect(send).toBeEnabled();
    await user.click(send);
    expect(
      await screen.findByText("Practice order placed. It fills if the price reaches 211.20."),
    ).toBeInTheDocument();
  });

  it("secondsUntil rounds up and never goes below zero", () => {
    const now = Date.parse("2026-12-10T15:00:00.000Z");
    expect(secondsUntil("2026-12-10T15:00:29.100Z", now)).toBe(30);
    expect(secondsUntil("2026-12-10T14:59:00.000Z", now)).toBe(0);
    expect(secondsUntil(undefined, now)).toBe(0);
    expect(secondsUntil("not a date", now)).toBe(0);
  });

  it("market order: no 'at up to', the estimate says current price", async () => {
    vi.mocked(ipc.getMarketStatus).mockResolvedValue({
      current_time: "2026-12-10T15:00:00Z",
      status: { is_open: true, current_session: "regular" },
      today_sessions: {},
      next_sessions: {},
    } as unknown as Awaited<ReturnType<typeof ipc.getMarketStatus>>);
    const marketPlan = plan({
      draft: { ...plan().draft, orderType: "MARKET", limitPrice: undefined },
    });
    const user = userEvent.setup();
    renderAt(`/trade/${ID}`);
    await throughAmount(user);
    await user.click(next());
    await user.click(screen.getByRole("button", { name: TRADE_COPY.changeHow }));
    vi.mocked(ipc.guidedPlanOrder).mockResolvedValue(marketPlan);
    const market = screen.getByRole("button", { name: "Market" });
    await waitFor(() => expect(market).toBeEnabled());
    await user.click(market);
    await waitFor(() =>
      expect(ipc.guidedPlanOrder).toHaveBeenLastCalledWith(
        expect.objectContaining({ orderType: "MARKET" }),
      ),
    );
    expect(screen.getByTestId("how-text")).toHaveTextContent("A market buy");
    await waitFor(() => expect(next()).toBeEnabled());
    await user.click(next());
    await user.click(next());
    expect(
      await screen.findByText(`Buy about 2 shares of ${NAME} at the market price`),
    ).toBeInTheDocument();
    expect(screen.queryByText(/at up to/)).not.toBeInTheDocument();
    expect(screen.getByText(TRADE_COPY.assumesMarket)).toBeInTheDocument();
  });

  it("market is disabled outside regular hours", async () => {
    const user = userEvent.setup();
    renderAt(`/trade/${ID}`);
    await throughAmount(user);
    await user.click(next());
    await user.click(screen.getByRole("button", { name: TRADE_COPY.changeHow }));
    expect(screen.getByRole("button", { name: "Market" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Market" })).toHaveAttribute(
      "title",
      "Market orders only while the market is open",
    );
    // A user limit and Good-till-cancel go into the request.
    await user.type(screen.getByLabelText(TRADE_COPY.limitPrice), "205");
    await user.click(screen.getByRole("button", { name: "Until cancelled" }));
    await waitFor(() =>
      expect(ipc.guidedPlanOrder).toHaveBeenLastCalledWith(
        expect.objectContaining({ limitPrice: "205", timeInForce: "GOOD_TILL_CANCEL" }),
      ),
    );
  });

  it("practice sell: only holdings, sell reasons with the original buy reason, everything I own", async () => {
    vi.mocked(ipc.journalList).mockResolvedValue({
      items: [
        {
          id: "j-1",
          money: "practice",
          kind: "trade",
          instrumentId: ID,
          symbol: "AAPL",
          side: "BUY",
          reason: "long_term_belief",
          facts: [],
          clientOrderIds: ["pp-0"],
          outcome: "filled",
          createdAt: "2026-12-01T15:00:00Z",
          updatedAt: "2026-12-01T15:00:00Z",
        },
      ],
    });
    vi.mocked(ipc.guidedPlanOrder).mockResolvedValue(
      plan({
        draft: { ...plan().draft, side: "SELL", quantity: "5", limitPrice: "209.10" },
        quantity: "5",
        limitPrice: "209.10",
        price: "210",
        estimatedAmount: "1045.50",
        facts: [],
      }),
    );
    vi.mocked(ipc.paperPreview).mockResolvedValue(
      preview({
        entries: [
          {
            clientOrderId: "pp-1",
            draftId: "d-1",
            ok: true,
            summary: "SELL 5 AAPL LMT 209.10 DAY",
            netAmount: "1045.50",
            grossAmount: "1045.50",
            buyingPowerAfter: "10000",
            buyingPowerChange: "1045.50",
            equityAfter: "10000",
            errors: [],
          },
        ],
      }),
    );
    const user = userEvent.setup();
    renderAt("/trade");
    await user.click(screen.getByRole("button", { name: "Sell" }));
    const holding = await screen.findByRole("radio", { name: /Apple Inc\. \(AAPL\)/ });
    expect(screen.getByText("5 shares")).toBeInTheDocument();
    expect(next()).toBeDisabled();
    await user.click(holding);
    await user.click(next());
    expect(stepHeading()).toHaveTextContent("Why are you selling?");
    expect(
      await screen.findByText("You bought it because: I believe in the company long-term"),
    ).toBeInTheDocument();
    expect(ipc.journalList).toHaveBeenCalledWith({ instrumentId: ID, money: "practice" });
    for (const label of [
      "Rebalancing to my plan",
      "I need the cash",
      "My reason for owning it changed",
      "Other",
    ]) {
      expect(screen.getByRole("radio", { name: label })).toBeInTheDocument();
    }
    await user.click(screen.getByRole("radio", { name: "I need the cash" }));
    await user.click(next());
    await user.click(screen.getByRole("button", { name: "Everything I own" }));
    await waitFor(() =>
      expect(ipc.guidedPlanOrder).toHaveBeenCalledWith(
        expect.objectContaining({ side: "SELL", amount: { all: true }, reason: "need_cash" }),
      ),
    );
    await waitFor(() => expect(next()).toBeEnabled());
    await user.click(next());
    expect(screen.getByTestId("how-text")).toHaveTextContent(
      "A protected sell: a limit order at 209.10, a little below today's bid price, for today only. It won't fill at a worse price.",
    );
    await user.click(next());
    expect(screen.getByText(TRADE_COPY.noFacts)).toBeInTheDocument();
    await user.click(next());
    expect(
      await screen.findByText(`Sell about 5 shares of ${NAME} at up to 209.10`),
    ).toBeInTheDocument();
    expect(await screen.findByText("Estimated proceeds: $1,045.50")).toBeInTheDocument();
  });

  it("search: options and OTC show 'Not available in Guided mode' and can't be chosen", async () => {
    vi.mocked(ipc.searchInstruments).mockResolvedValue([
      instrument({ id: "o", symbol: "AAPL  261218C00200000", instrument_type: "OPTION" }),
      instrument({ id: "x", symbol: "XYZF", name: "Xyz Pink", venue: "PINX" }),
      instrument(),
    ]);
    const user = userEvent.setup();
    renderAt("/trade");
    await user.type(screen.getByRole("combobox", { name: "Search stocks and funds" }), "A");
    const options = await screen.findAllByRole("option");
    expect(options).toHaveLength(3);
    expect(options[0]).toHaveTextContent("Not available in Guided mode");
    expect(options[0]).toHaveAttribute("aria-disabled", "true");
    expect(options[1]).toHaveTextContent("Not available in Guided mode");
    await user.click(options[1]);
    expect(screen.queryByText(/Chosen:/)).not.toBeInTheDocument();
    await user.click(options[2]);
    expect(await screen.findByText(TRADE_COPY.chosen(NAME))).toBeInTheDocument();
  });

  it("a route instrument Guided mode can't trade is not chosen", async () => {
    vi.mocked(ipc.getInstrument).mockResolvedValue(
      instrument({ symbol: "AAPL  261218C00200000", instrument_type: "OPTION" }),
    );
    renderAt(`/trade/${ID}`);
    expect(await screen.findByText("Not available in Guided mode")).toBeInTheDocument();
    expect(next()).toBeDisabled();
  });

  it("keyboard only: search, side, reason, amount, how, check, review and send", async () => {
    vi.mocked(ipc.searchInstruments).mockResolvedValue([instrument()]);
    vi.mocked(ipc.paperSubmit).mockResolvedValue({ filled: [], open: [], rejected: [] });
    const user = userEvent.setup();
    renderAt("/trade");

    // 1. Tab to Buy/Sell, then the search; type, arrow, Enter.
    await user.tab();
    expect(screen.getByRole("button", { name: "Buy" })).toHaveFocus();
    await user.tab(); // Sell
    await user.tab();
    expect(screen.getByRole("combobox", { name: "Search stocks and funds" })).toHaveFocus();
    await user.keyboard("AAPL");
    await screen.findByRole("option");
    await user.keyboard("{ArrowDown}{Enter}");
    expect(await screen.findByText(TRADE_COPY.chosen(NAME))).toBeInTheDocument();
    expect(screen.getByRole("button", { name: TRADE_COPY.change })).toHaveFocus();
    await user.tab(); // Next
    expect(next()).toHaveFocus();
    await user.keyboard("{Enter}");

    // 2. Focus is on the heading; Tab into the radio group, arrow to a choice.
    await waitFor(() => expect(stepHeading()).toHaveFocus());
    await user.tab();
    expect(screen.getByRole("radio", { name: "It's part of my core plan" })).toHaveFocus();
    await user.keyboard(" ");
    await user.keyboard("{ArrowDown}");
    expect(screen.getByRole("radio", { name: "I believe in the company long-term" })).toBeChecked();
    await user.tab(); // note
    await user.tab(); // Back
    await user.tab(); // Next
    expect(next()).toHaveFocus();
    await user.keyboard("{Enter}");

    // 3. Amount: unit toggle, then the field; Enter submits once the plan is in.
    await waitFor(() => expect(stepHeading()).toHaveTextContent("How much?"));
    await user.tab(); // Dollars
    await user.tab(); // Shares
    await user.tab(); // amount
    expect(screen.getByLabelText(TRADE_COPY.dollarsField)).toHaveFocus();
    await user.keyboard("500");
    await screen.findByText("About 2 shares at 210.14");
    await waitFor(() => expect(next()).toBeEnabled());
    await user.keyboard("{Enter}");

    // 4. How: open "Change how", then Next.
    await waitFor(() => expect(stepHeading()).toHaveTextContent("How we'll place it"));
    await user.tab();
    const changeHow = screen.getByRole("button", { name: TRADE_COPY.changeHow });
    expect(changeHow).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(changeHow).toHaveAttribute("aria-expanded", "true");
    await user.tab(); // Limit (Market is disabled outside regular hours)
    expect(screen.getByRole("button", { name: "Limit" })).toHaveFocus();
    await user.tab(); // limit price
    await user.tab(); // Today
    await user.tab(); // Until cancelled
    await user.tab(); // Use the protected order
    await user.tab(); // Back
    await user.tab(); // Next
    expect(next()).toHaveFocus();
    await user.keyboard("{Enter}");
    // 5. Check
    await waitFor(() => expect(stepHeading()).toHaveTextContent("Before you decide"));
    await user.tab(); // Back
    await user.tab(); // Next
    expect(next()).toHaveFocus();
    await user.keyboard("{Enter}");

    // 6. Review: Tab to Send and press Enter.
    await waitFor(() => expect(stepHeading()).toHaveTextContent("Review and confirm"));
    const send = await screen.findByRole("button", { name: "Send order…" });
    await waitFor(() => expect(send).toBeEnabled());
    await user.tab();
    expect(send).toHaveFocus();
    await user.keyboard("{Enter}");
    expect(ipc.paperSubmit).toHaveBeenCalledWith("pt-1");
    expect(ipc.guidedPlanOrder).toHaveBeenLastCalledWith(
      expect.objectContaining({ reason: "long_term_belief", amount: { dollars: "500" } }),
    );
  });
});
