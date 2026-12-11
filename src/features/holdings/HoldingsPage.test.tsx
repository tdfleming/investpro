// N5-05: Holdings, "Rebalance…" and the "Rebalance review" (UI_SPEC §10.5, §10.9). This is
// where several orders go out at once, so every way a send can end is covered, and what must
// never happen: a second send of the same orders, or a review that outlives its account.
import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Link, MemoryRouter, Route, Routes } from "react-router-dom";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { PRACTICE_BADGE_LABEL } from "../../components/PracticeBadge";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type {
  CoachProposalOf,
  Money,
  OrderDraft,
  PreviewEntry,
  PreviewResult,
  ProposalDrafts,
  SubmitResult,
} from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { clearCoachConversation } from "../coach/coachStore";
import { COACH_COPY } from "../coach/copy";
import { deferred, GUIDED_PRACTICE, NEW, ON } from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";
import { TODAY_COPY } from "../today/copy";
import { TRADE_COPY } from "../trade/copy";
import { HOLDINGS_COPY } from "./copy";
import { HoldingsPage } from "./HoldingsPage";
import { rebalanceSuggestion, useRebalanceStore } from "./rebalanceStore";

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
  coachRebalance: vi.fn(),
  coachProposalToDrafts: vi.fn(),
  coachCancel: vi.fn(),
  previewBatch: vi.fn(),
  submitBatch: vi.fn(),
  paperPreview: vi.fn(),
  paperSubmit: vi.fn(),
  getLiveTrading: vi.fn(),
  getBalances: vi.fn(),
  getPositions: vi.fn(),
  paperGetAccount: vi.fn(),
  paperGetPositions: vi.fn(),
  guidedBroadFunds: vi.fn(),
  getInstrument: vi.fn(),
  getResearch: vi.fn(),
  planGet: vi.fn(),
  planHealth: vi.fn(),
  learnGlossary: vi.fn(),
}));

const PROPOSAL: CoachProposalOf<"rebalance"> = {
  kind: "rebalance",
  proposalId: "prop-1",
  lines: ["BUY 3 VTI LMT 301.10 DAY", "SELL 2 AAPL LMT 209.10 DAY", "BUY 1 BND LMT 73.20 DAY"],
  explanation: "Your stock share is above your plan.",
};

const draft = (n: number, symbol: string, side: "BUY" | "SELL"): OrderDraft => ({
  draftId: `d-${n}`,
  symbol,
  instrumentId: `inst-${symbol}`,
  side,
  quantity: "1",
  orderType: "LIMIT",
  limitPrice: "100",
  timeInForce: "DAY",
  strategy: "SOR",
  extendedHours: false,
  source: "ticket",
});
const DRAFTS = [draft(1, "VTI", "BUY"), draft(2, "AAPL", "SELL"), draft(3, "BND", "BUY")];
/** As Rust sends them: the facts the journal records, and ClearStreet's names, by draft id. */
const DRAFTED: ProposalDrafts = {
  drafts: DRAFTS,
  notAdded: [],
  facts: {
    "d-1": [{ kind: "cash_after", level: "ok", figures: { cash: "4000.00" } }],
    "d-2": [{ kind: "earnings_soon", level: "warn", figures: { date: "2026-12-14" } }],
    "d-3": [],
  },
  names: { "d-1": "Vanguard Total Stock Market ETF", "d-2": "Apple Inc.", "d-3": "BND" },
};

const entry = (n: number): PreviewEntry => ({
  clientOrderId: `ip-${n}`,
  draftId: `d-${n}`,
  ok: true,
  summary: PROPOSAL.lines[n - 1],
  netAmount: "-100.00",
  grossAmount: "100.00",
  buyingPowerAfter: "9000",
  buyingPowerChange: "-100.00",
  equityAfter: "10000",
  errors: [],
});
const rejectedEntry = (n: number, errorMessage: string): PreviewEntry => ({
  clientOrderId: `ip-${n}`,
  draftId: `d-${n}`,
  ok: false,
  summary: PROPOSAL.lines[n - 1],
  errorType: "REJECTED",
  errorMessage,
});

function preview(o: Partial<PreviewResult> = {}): PreviewResult {
  return {
    token: "pv-1",
    expiresAt: new Date(Date.now() + 60_000).toISOString(),
    entries: [entry(1), entry(2), entry(3)],
    readyCount: 3,
    rejectedCount: 0,
    guided: { warnings: [] },
    ...o,
  };
}

const sentAll: SubmitResult = {
  accepted: [1, 2, 3].map((n) => ({ clientOrderId: `ip-${n}`, orderId: `o-${n}`, status: "NEW" })),
  rejected: [],
  unknown: [],
};

const setMoney = (money: Money) => useModeStore.getState().setState({ ...GUIDED_PRACTICE, money });

function renderPage(path = "/holdings") {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <MemoryRouter initialEntries={[path]}>
        <Link to="/holdings">go holdings</Link>
        <Link to="/today">go today</Link>
        <Routes>
          <Route path="/holdings" element={<HoldingsPage />} />
          <Route path="/today" element={<h1>Today page</h1>} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const button = (name: string | RegExp) => screen.getByRole("button", { name });
const sendButton = (n = 3) => screen.findByRole("button", { name: HOLDINGS_COPY.send(n) });

async function openReview(user: ReturnType<typeof userEvent.setup>) {
  await user.click(await screen.findByRole("button", { name: HOLDINGS_COPY.rebalance }));
  await user.click(await screen.findByRole("button", { name: HOLDINGS_COPY.reviewOrders }));
  return screen.findByRole("heading", { name: HOLDINGS_COPY.reviewTitle });
}

/** Opens the review and presses "Send 3 orders…". */
async function sendAll(user: ReturnType<typeof userEvent.setup>) {
  await openReview(user);
  const send = await sendButton();
  await waitFor(() => expect(send).toBeEnabled());
  await user.click(send);
  return send;
}

describe("HoldingsPage", () => {
  beforeEach(() => {
    vi.clearAllMocks();
    listeners.clear();
    vi.mocked(ipc.coachStatus).mockReset().mockResolvedValue(ON);
    vi.mocked(ipc.coachRebalance).mockReset().mockResolvedValue(PROPOSAL);
    vi.mocked(ipc.coachProposalToDrafts).mockReset().mockResolvedValue(DRAFTED);
    vi.mocked(ipc.previewBatch)
      .mockReset()
      .mockImplementation(() => Promise.resolve(preview()));
    vi.mocked(ipc.paperPreview)
      .mockReset()
      .mockImplementation(() => Promise.resolve(preview({ token: "pt-1" })));
    vi.mocked(ipc.submitBatch).mockReset().mockResolvedValue(sentAll);
    vi.mocked(ipc.paperSubmit).mockReset();
    vi.mocked(ipc.getLiveTrading).mockReset().mockResolvedValue(true);
    vi.mocked(ipc.getBalances).mockRejectedValue({ kind: "network", message: "down" });
    vi.mocked(ipc.getPositions).mockResolvedValue([]);
    vi.mocked(ipc.paperGetAccount).mockResolvedValue(null);
    vi.mocked(ipc.paperGetPositions).mockResolvedValue([]);
    vi.mocked(ipc.guidedBroadFunds).mockResolvedValue([]);
    vi.mocked(ipc.planGet).mockResolvedValue({ accepted: null, draft: null });
    vi.mocked(ipc.planHealth).mockResolvedValue({
      money: "real",
      status: "slightly_off",
      reasons: [],
      mix: { corePct: "55", companiesPct: "40", cashPct: "5" },
      at: "2026-12-10T15:00:00Z",
    });
    vi.mocked(ipc.learnGlossary).mockResolvedValue([]);
    useSessionStore.getState().setSession({
      state: "connected",
      host: "mock",
      build: "mock",
      accountIds: [1],
      selectedAccountId: 1,
    });
    setMoney("real");
    act(() => {
      clearCoachConversation();
      useRebalanceStore.setState({ review: null, send: null });
    });
  });
  afterEach(() => vi.useRealTimers());

  it("shows the mix and the holdings table, and asks the coach nothing by itself", async () => {
    const first = renderPage();
    expect(screen.getByRole("heading", { level: 1, name: "Holdings" })).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: "Mix" })).toBeInTheDocument();
    expect(
      screen.getByRole("heading", { level: 2, name: TODAY_COPY.holdings.title }),
    ).toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Rebalance…" })).toBeEnabled();
    expect(unnamedControls()).toEqual([]);
    first.unmount();
    renderPage();
    await screen.findByRole("button", { name: "Rebalance…" });
    act(() => void window.dispatchEvent(new Event("focus")));
    expect(ipc.coachRebalance).not.toHaveBeenCalled();
    expect(ipc.previewBatch).not.toHaveBeenCalled();
  });

  it("Today's link moves focus to the mix", async () => {
    renderPage("/holdings#rebalance");
    await screen.findByRole("button", { name: "Rebalance…" });
    expect(document.activeElement).toHaveAttribute("id", "rebalance");
    expect(ipc.coachRebalance).not.toHaveBeenCalled();
  });

  it("coach off, or over its limit: the page still works", async () => {
    vi.mocked(ipc.coachStatus).mockResolvedValue(NEW);
    const first = renderPage();
    expect(await screen.findByRole("button", { name: COACH_COPY.setUp })).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Rebalance…" })).not.toBeInTheDocument();
    expect(
      screen.getByRole("heading", { level: 2, name: TODAY_COPY.holdings.title }),
    ).toBeInTheDocument();
    first.unmount();

    vi.mocked(ipc.coachStatus).mockResolvedValue({ ...ON, capReached: true });
    renderPage();
    expect(await screen.findByText(/You've reached this month's coach limit/)).toBeInTheDocument();
  });

  it("real money: one preview with every draft and the proposal id, then one send", async () => {
    const user = userEvent.setup();
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Rebalance…" }));
    const card = await screen.findByRole("region", { name: "SUGGESTED REBALANCE" });
    for (const line of PROPOSAL.lines) expect(within(card).getByText(line)).toBeInTheDocument();
    expect(within(card).getByText(PROPOSAL.explanation)).toBeInTheDocument();
    expect(within(card).getByText(COACH_COPY.suggestOnly)).toBeInTheDocument();
    expect(ipc.coachProposalToDrafts).not.toHaveBeenCalled();
    expect(ipc.previewBatch).not.toHaveBeenCalled();

    await user.click(button("Review orders"));
    expect(await screen.findByText("Rebalance review", { selector: "[tabindex]" })).toHaveFocus();
    expect(ipc.coachProposalToDrafts).toHaveBeenCalledWith("prop-1");
    expect(screen.getByText("Real money")).toBeInTheDocument();
    const send = await sendButton();
    await waitFor(() => expect(send).toBeEnabled());
    expect(ipc.previewBatch).toHaveBeenCalledTimes(1);
    expect(ipc.previewBatch).toHaveBeenCalledWith(DRAFTS, "prop-1");
    expect(screen.getAllByText("READY")).toHaveLength(3);
    expect(ipc.submitBatch).not.toHaveBeenCalled();
    expect(unnamedControls()).toEqual([]);

    await user.click(send);
    const results = await screen.findByTestId("rebalance-results");
    expect(ipc.submitBatch).toHaveBeenCalledTimes(1);
    expect(ipc.submitBatch).toHaveBeenCalledWith("pv-1");
    expect(ipc.paperPreview).not.toHaveBeenCalled();
    expect(ipc.paperSubmit).not.toHaveBeenCalled();
    expect(within(results).getByText(TRADE_COPY.sent)).toBeInTheDocument();
    // Neither the review nor the suggestion is left to send from.
    expect(screen.queryByRole("heading", { name: "Rebalance review" })).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "SUGGESTED REBALANCE" })).not.toBeInTheDocument();
    await user.click(within(results).getByRole("button", { name: "Done" }));
    expect(screen.queryByTestId("rebalance-results")).not.toBeInTheDocument();
  });

  it("practice money uses only the practice commands", async () => {
    setMoney("practice");
    vi.mocked(ipc.paperSubmit).mockResolvedValue({
      filled: [
        {
          id: "ip-1",
          draft: DRAFTS[0],
          status: "filled",
          filledPrice: "301.10",
          createdAt: "",
          updatedAt: "",
        },
      ],
      open: [
        {
          id: "ip-2",
          draft: DRAFTS[1],
          status: "open",
          limitPrice: "209.10",
          createdAt: "",
          updatedAt: "",
        },
      ],
      rejected: [
        {
          id: "ip-3",
          draft: DRAFTS[2],
          status: "rejected",
          rejectReason: "Not enough practice cash.",
          createdAt: "",
          updatedAt: "",
        },
      ],
    });
    const user = userEvent.setup();
    renderPage();
    await sendAll(user);
    expect(ipc.paperPreview).toHaveBeenCalledWith(DRAFTS, "prop-1");
    expect(ipc.paperSubmit).toHaveBeenCalledWith("pt-1");
    expect(ipc.previewBatch).not.toHaveBeenCalled();
    expect(ipc.submitBatch).not.toHaveBeenCalled();
    const results = await screen.findByTestId("rebalance-results");
    expect(within(results).getByRole("img", { name: PRACTICE_BADGE_LABEL })).toBeInTheDocument();
    expect(within(results).getByText(TRADE_COPY.practiceFilled("301.10"))).toBeInTheDocument();
    expect(within(results).getByText(TRADE_COPY.practicePlaced("209.10"))).toBeInTheDocument();
    expect(
      within(results).getByText(TRADE_COPY.rejected("Not enough practice cash.")),
    ).toBeInTheDocument();
  });

  it("rejected rows and orders that were not added; the button counts only the ready ones", async () => {
    vi.mocked(ipc.coachProposalToDrafts).mockResolvedValue({
      ...DRAFTED,
      notAdded: [{ symbol: "XYZ", message: "The price isn't known right now." }],
    });
    vi.mocked(ipc.previewBatch).mockResolvedValue(
      preview({
        entries: [
          entry(1),
          rejectedEntry(2, "Not enough shares."),
          rejectedEntry(3, "Market closed."),
        ],
        readyCount: 1,
        rejectedCount: 2,
      }),
    );
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    expect(
      screen.getByText("Not added: XYZ — The price isn't known right now."),
    ).toBeInTheDocument();
    expect(await sendButton(1)).toHaveTextContent("Send 1 order…");
    const rows = screen.getAllByTestId("preview-row");
    expect(rows).toHaveLength(3);
    expect(rows[0]).toHaveTextContent("READY");
    expect(rows[1]).toHaveTextContent("REJECTED");
    expect(rows[1]).toHaveTextContent("Not enough shares.");
  });

  it("nothing ready: nothing can be sent", async () => {
    vi.mocked(ipc.previewBatch).mockResolvedValue(
      preview({
        entries: [rejectedEntry(1, "No.")],
        readyCount: 0,
        rejectedCount: 1,
      }),
    );
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    await screen.findByText("REJECTED");
    expect(button(/^Send/)).toBeDisabled();
  });

  it("no order could be added: says so and previews nothing", async () => {
    vi.mocked(ipc.coachProposalToDrafts).mockResolvedValue({
      drafts: [],
      notAdded: [{ symbol: "VTI", message: "Trading is halted." }],
      facts: {},
      names: {},
    });
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    expect(screen.getByText(HOLDINGS_COPY.nothingToReview)).toBeInTheDocument();
    expect(ipc.previewBatch).not.toHaveBeenCalled();
    expect(screen.queryByRole("button", { name: /^Send/ })).not.toBeInTheDocument();
  });

  it("a suggestion without trades has nothing to review", async () => {
    vi.mocked(ipc.coachRebalance).mockResolvedValue({
      ...PROPOSAL,
      lines: [],
      explanation: "Your mix is already close to your plan.",
    });
    const user = userEvent.setup();
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Rebalance…" }));
    expect(await screen.findByText("Your mix is already close to your plan.")).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Review orders" })).not.toBeInTheDocument();
    await user.click(button("Dismiss"));
    expect(screen.queryByText("Your mix is already close to your plan.")).not.toBeInTheDocument();
  });

  it("mixed result: each order is listed under what happened to it", async () => {
    vi.mocked(ipc.submitBatch).mockResolvedValue({
      accepted: [{ clientOrderId: "ip-1", orderId: "o-1", status: "NEW" }],
      rejected: [{ clientOrderId: "ip-2", errorType: "REJECTED", message: "No shares." }],
      unknown: [{ clientOrderId: "ip-3" }],
    });
    const user = userEvent.setup();
    renderPage();
    await sendAll(user);
    const results = await screen.findByTestId("rebalance-results");
    const group = (title: string) => within(results).getByText(title).closest("[data-tone]");
    expect(group(TRADE_COPY.sent)).toHaveTextContent(PROPOSAL.lines[0]);
    expect(group(TRADE_COPY.sent)).not.toHaveTextContent(PROPOSAL.lines[2]);
    expect(group(TRADE_COPY.rejected("No shares."))).toHaveTextContent(PROPOSAL.lines[1]);
    expect(group(TRADE_COPY.unknown)).toHaveTextContent(PROPOSAL.lines[2]);
    expect(group(TRADE_COPY.unknown)).toHaveAttribute("data-tone", "live");
    expect(screen.queryByRole("button", { name: /^Send/ })).not.toBeInTheDocument();
    expect(ipc.submitBatch).toHaveBeenCalledTimes(1);
  });

  it.each(["outcome_unknown", "network", "internal", "api"] as const)(
    "a %s error after the send closes the review and drops the suggestion, and never sends again",
    async (kind) => {
      vi.mocked(ipc.submitBatch).mockRejectedValue({ kind, message: "Something broke." });
      const user = userEvent.setup();
      renderPage();
      await sendAll(user);
      // L3: the orders may have left the app; the review closes and the results say so.
      const results = await screen.findByTestId("rebalance-results");
      expect(results).toHaveTextContent("Something broke.");
      expect(results).toHaveTextContent(HOLDINGS_COPY.uncertain);
      expect(screen.queryByRole("heading", { name: "Rebalance review" })).not.toBeInTheDocument();
      expect(screen.queryByRole("button", { name: /^Send/ })).not.toBeInTheDocument();
      expect(rebalanceSuggestion.useStore.getState().proposal).toBeNull();
      expect(screen.queryByRole("region", { name: "SUGGESTED REBALANCE" })).not.toBeInTheDocument();
      expect(ipc.submitBatch).toHaveBeenCalledTimes(1);
      expect(ipc.previewBatch).toHaveBeenCalledTimes(1);
    },
  );

  it("each order shows ClearStreet's name and the facts the journal records", async () => {
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    await sendButton();
    const rows = screen.getAllByTestId("preview-row");
    // L2: the name next to the ticker; none when ClearStreet has only the ticker.
    expect(within(rows[0]).getByTestId("instrument-name")).toHaveTextContent(
      "Vanguard Total Stock Market ETF",
    );
    expect(within(rows[1]).getByTestId("instrument-name")).toHaveTextContent("Apple Inc.");
    expect(within(rows[2]).queryByTestId("instrument-name")).not.toBeInTheDocument();
    // M2: the facts, per order.
    const apple = within(rows[1]).getByRole("list", { name: HOLDINGS_COPY.factsFor("AAPL") });
    expect(apple).toHaveTextContent("Apple Inc. (AAPL) reports earnings on");
    expect(within(rows[0]).getByTestId("fact-list")).toHaveTextContent("cash left");
    expect(within(rows[2]).queryByTestId("fact-list")).not.toBeInTheDocument();
  });

  it("a refusal that arrives after the user left is shown when they come back", async () => {
    const wait = deferred<SubmitResult>();
    vi.mocked(ipc.submitBatch).mockReturnValue(wait.promise);
    const user = userEvent.setup();
    renderPage();
    await sendAll(user);
    await user.click(screen.getByRole("link", { name: "go today" }));
    await act(async () => {
      wait.reject({ kind: "blocked", message: "Turn on live trading to submit." });
      await wait.promise.catch(() => undefined);
    });
    await user.click(screen.getByRole("link", { name: "go holdings" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Turn on live trading to submit.");
    expect(alert).toHaveTextContent(HOLDINGS_COPY.notSent);
    // Nothing left the app: the suggestion can be reviewed again.
    expect(screen.getByRole("region", { name: "SUGGESTED REBALANCE" })).toBeInTheDocument();
    await user.click(
      within(screen.getByTestId("rebalance-results")).getByRole("button", { name: "Done" }),
    );
    expect(screen.queryByTestId("rebalance-results")).not.toBeInTheDocument();
    expect(ipc.submitBatch).toHaveBeenCalledTimes(1);
  });

  it("a declined dialog or a block sends nothing and keeps the preview", async () => {
    vi.mocked(ipc.submitBatch)
      .mockRejectedValueOnce({ kind: "cancelled_by_user", message: "Cancelled." })
      .mockRejectedValueOnce({ kind: "blocked", message: "You can submit in 3 s." });
    const user = userEvent.setup();
    renderPage();
    const send = await sendAll(user);
    await waitFor(() => expect(send).toBeEnabled());
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    await user.click(send);
    expect(await screen.findByRole("alert")).toHaveTextContent("You can submit in 3 s.");
    expect(screen.queryByText(HOLDINGS_COPY.uncertain)).not.toBeInTheDocument();
    expect(send).toBeEnabled();
    await user.click(send);
    expect(await screen.findByTestId("rebalance-results")).toBeInTheDocument();
    expect(vi.mocked(ipc.submitBatch).mock.calls.map((c) => c[0])).toEqual([
      "pv-1",
      "pv-1",
      "pv-1",
    ]);
    expect(ipc.previewBatch).toHaveBeenCalledTimes(1);
  });

  it("a blocked preview shows Rust's message and can't be sent", async () => {
    vi.mocked(ipc.previewBatch).mockRejectedValue({ kind: "blocked", message: "AAPL is halted." });
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    expect(await screen.findByRole("alert")).toHaveTextContent("AAPL is halted.");
    expect(button(/^Send/)).toBeDisabled();
  });

  it("a double click sends once, and nothing else can start while it is on its way", async () => {
    const wait = deferred<SubmitResult>();
    vi.mocked(ipc.submitBatch).mockReturnValue(wait.promise);
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    const send = await sendButton();
    await waitFor(() => expect(send).toBeEnabled());
    await user.dblClick(send);
    expect(ipc.submitBatch).toHaveBeenCalledTimes(1);
    expect(button("Rebalance…")).toBeDisabled();
    expect(button("Close")).toBeDisabled();
    await act(async () => {
      wait.resolve(sentAll);
      await wait.promise;
    });
    expect(await screen.findByTestId("rebalance-results")).toBeInTheDocument();
  });

  it("live trading off: can't send real orders until it is turned on", async () => {
    vi.mocked(ipc.getLiveTrading).mockResolvedValue(false);
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    expect(await screen.findByText(TRADE_COPY.liveOff)).toBeInTheDocument();
    expect(await sendButton()).toBeDisabled();
    act(() => listeners.get("live-trading-changed")?.({ payload: { on: true } }));
    await waitFor(() => expect(button(HOLDINGS_COPY.send(3))).toBeEnabled());
  });

  it("says when a second dialog asks about a large position", async () => {
    vi.mocked(ipc.previewBatch).mockResolvedValue(
      preview({
        guided: {
          warnings: ["day_trade_third"],
          acknowledge: { symbol: "VTI", weightAfterPct: "12", limitPct: "10", kind: "company" },
        },
      }),
    );
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    expect(await screen.findByText(TRADE_COPY.ackNote)).toBeInTheDocument();
    expect(screen.getByText(TRADE_COPY.dayTradeThird)).toBeInTheDocument();
  });

  it("counts down the cool-off", async () => {
    vi.mocked(ipc.previewBatch).mockImplementation(() =>
      Promise.resolve(
        preview({
          guided: { warnings: [], coolOffUntil: new Date(Date.now() + 1_500).toISOString() },
        }),
      ),
    );
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    const waiting = await screen.findByRole("button", { name: /You can send in \d s/ });
    expect(waiting).toBeDisabled();
    await user.click(waiting);
    expect(ipc.submitBatch).not.toHaveBeenCalled();
    expect(
      await screen.findByRole("button", { name: HOLDINGS_COPY.send(3) }, { timeout: 3_000 }),
    ).toBeEnabled();
  });

  it("the preview runs out after its time, and only a new one can be sent", async () => {
    vi.mocked(ipc.previewBatch)
      .mockImplementationOnce(() =>
        Promise.resolve(preview({ expiresAt: new Date(Date.now() + 400).toISOString() })),
      )
      .mockImplementation(() => Promise.resolve(preview({ token: "pv-2" })));
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    expect(await screen.findByText(TRADE_COPY.previewExpired)).toBeInTheDocument();
    expect(button(/^Send/)).toBeDisabled();
    await user.click(button(TRADE_COPY.previewAgain));
    const send = await sendButton();
    await waitFor(() => expect(send).toBeEnabled());
    await user.click(send);
    expect(ipc.submitBatch).toHaveBeenCalledWith("pv-2");
    // The coach was paid once.
    expect(ipc.coachRebalance).toHaveBeenCalledTimes(1);
  });

  it("preview-invalidated stops the send", async () => {
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    await waitFor(() => expect(button(HOLDINGS_COPY.send(3))).toBeEnabled());
    act(() => listeners.get("preview-invalidated")?.({ payload: { token: "other" } }));
    expect(button(HOLDINGS_COPY.send(3))).toBeEnabled();
    act(() => listeners.get("preview-invalidated")?.({ payload: { token: "pv-1" } }));
    expect(button(HOLDINGS_COPY.send(3))).toBeDisabled();
    expect(screen.getByText(TRADE_COPY.previewExpired)).toBeInTheDocument();
  });

  it("a mode, money or account change drops the suggestion and the review", async () => {
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    await sendButton();
    act(() => clearCoachConversation());
    expect(screen.queryByRole("heading", { name: "Rebalance review" })).not.toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "SUGGESTED REBALANCE" })).not.toBeInTheDocument();
  });

  it("orders fetched for the old account never open a review", async () => {
    const wait = deferred<ProposalDrafts>();
    vi.mocked(ipc.coachProposalToDrafts).mockReturnValue(wait.promise);
    const user = userEvent.setup();
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Rebalance…" }));
    await user.click(await screen.findByRole("button", { name: "Review orders" }));
    act(() => clearCoachConversation());
    await act(async () => {
      wait.resolve(DRAFTED);
      await wait.promise;
    });
    expect(useRebalanceStore.getState().review).toBeNull();
    expect(ipc.previewBatch).not.toHaveBeenCalled();
  });

  it("an answer for the old account is dropped", async () => {
    const wait = deferred<typeof PROPOSAL>();
    vi.mocked(ipc.coachRebalance).mockReturnValue(wait.promise);
    const user = userEvent.setup();
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Rebalance…" }));
    expect(screen.getByText(HOLDINGS_COPY.asking)).toBeInTheDocument();
    act(() => clearCoachConversation());
    await act(async () => {
      wait.resolve(PROPOSAL);
      await wait.promise;
    });
    expect(screen.queryByRole("region", { name: "SUGGESTED REBALANCE" })).not.toBeInTheDocument();
  });

  it("leaving the page mid-send keeps the result and never previews or sends again", async () => {
    const wait = deferred<SubmitResult>();
    vi.mocked(ipc.submitBatch).mockReturnValue(wait.promise);
    const user = userEvent.setup();
    renderPage();
    await sendAll(user);
    await user.click(screen.getByRole("link", { name: "go today" }));
    await user.click(screen.getByRole("link", { name: "go holdings" }));
    expect(screen.getByText(HOLDINGS_COPY.sending)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: /^Send/ })).not.toBeInTheDocument();
    expect(await screen.findByRole("button", { name: "Rebalance…" })).toBeDisabled();
    // Even a switch in between must not hide what happened to the orders.
    act(() => clearCoachConversation());
    await act(async () => {
      wait.resolve(sentAll);
      await wait.promise;
    });
    expect(await screen.findByTestId("rebalance-results")).toHaveTextContent(TRADE_COPY.sent);
    expect(ipc.previewBatch).toHaveBeenCalledTimes(1);
    expect(ipc.submitBatch).toHaveBeenCalledTimes(1);
  });

  it("leaving an open review closes it; the suggestion is still there", async () => {
    const user = userEvent.setup();
    renderPage();
    await openReview(user);
    await user.click(screen.getByRole("link", { name: "go today" }));
    await user.click(screen.getByRole("link", { name: "go holdings" }));
    expect(screen.queryByRole("heading", { name: "Rebalance review" })).not.toBeInTheDocument();
    expect(screen.getByRole("region", { name: "SUGGESTED REBALANCE" })).toBeInTheDocument();
    expect(ipc.coachRebalance).toHaveBeenCalledTimes(1);
    expect(ipc.previewBatch).toHaveBeenCalledTimes(1);
  });

  it("an expired suggestion is dropped; another error keeps it", async () => {
    vi.mocked(ipc.coachProposalToDrafts)
      .mockRejectedValueOnce({ kind: "network", message: "Prices didn't load." })
      .mockRejectedValueOnce({ kind: "validation", message: "This suggestion expired." });
    const user = userEvent.setup();
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Rebalance…" }));
    await user.click(await screen.findByRole("button", { name: "Review orders" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Prices didn't load.");
    await user.click(button("Review orders"));
    expect(await screen.findByText("This suggestion expired.")).toBeInTheDocument();
    expect(screen.queryByRole("region", { name: "SUGGESTED REBALANCE" })).not.toBeInTheDocument();
    expect(ipc.previewBatch).not.toHaveBeenCalled();
  });

  it("a coach error shows its message and isn't retried", async () => {
    vi.mocked(ipc.coachRebalance).mockRejectedValue({
      kind: "server",
      message: "Coach unavailable. Try again in a moment.",
    });
    const user = userEvent.setup();
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Rebalance…" }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Coach unavailable.");
    expect(ipc.coachRebalance).toHaveBeenCalledTimes(1);
    expect(button("Rebalance…")).toBeEnabled();
  });
});
