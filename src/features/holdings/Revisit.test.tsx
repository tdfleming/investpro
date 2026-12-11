// N6-02: "Revisit why you bought it" on Guided Holdings rows (UI_SPEC §10.8, IPC.md N6
// decisions). Shown only with the coach on, for rows that moved a lot and have a journal buy;
// the coach is asked only by the button, and the answer shows under the row.
import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, Route, Routes } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type {
  CoachStatus,
  JournalEntry,
  JournalFilter,
  PlanHealthReason,
  Position,
} from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { clearCoachConversation } from "../coach/coachStore";
import { COACH_COPY } from "../coach/copy";
import { GUIDED_PRACTICE, NEW, ON, answer, appError, deferred } from "../coach/testUtils";
import { useModeStore } from "../shell/modeStore";
import { useSessionStore } from "../shell/sessionStore";
import { HOLDINGS_COPY } from "./copy";
import { HoldingsPage } from "./HoldingsPage";
import { newYorkToday } from "./revisitRule";
import { useRevisitStore } from "./revisitStore";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => {})),
}));

vi.mock("../../lib/ipc", () => ({
  coachStatus: vi.fn(),
  coachThesisRevisit: vi.fn(),
  coachFeedback: vi.fn(),
  coachCancel: vi.fn(),
  journalList: vi.fn(),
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

const position = (symbol: string, o: Partial<Position> = {}): Position => ({
  account_id: 1,
  instrument_id: `inst-${symbol}`,
  instrument_type: "COMMON_STOCK",
  symbol,
  position_type: "LONG",
  quantity: "10",
  available_quantity: "10",
  market_value: "1000",
  instrument_price: "100.00",
  closing_price: "100.00",
  unrealized_pnl: "0",
  unrealized_pnl_pct: "0",
  ...o,
});

const POSITIONS = [
  position("UP", { instrument_price: "105.00" }), // exactly +5% today
  position("DOWN", { instrument_price: "95.00" }), // exactly −5% today
  position("LOSS", { unrealized_pnl_pct: "-20.00" }), // exactly −20% overall
  position("QUIET", { instrument_price: "104.99", unrealized_pnl_pct: "19.99" }),
  position("NOBUY", { instrument_price: "110.00" }), // moved, but only sold in the journal
  position("PRACT", { instrument_price: "110.00" }), // moved, bought only with practice money
  position("EARN", {}), // earnings in 3 days
];

const buy = (symbol: string, o: Partial<JournalEntry> = {}): JournalEntry => ({
  id: `j-${symbol}`,
  money: "real",
  kind: "trade",
  instrumentId: `inst-${symbol}`,
  symbol,
  side: "BUY",
  reason: "long_term_belief",
  facts: [],
  clientOrderIds: [],
  outcome: "filled",
  createdAt: "2026-11-02T15:00:00Z",
  updatedAt: "2026-11-02T15:00:00Z",
  ...o,
});
const JOURNAL: Record<string, JournalEntry[]> = {
  "inst-UP": [buy("UP")],
  "inst-DOWN": [buy("DOWN")],
  "inst-LOSS": [buy("LOSS")],
  "inst-QUIET": [buy("QUIET")],
  "inst-NOBUY": [buy("NOBUY", { side: "SELL" })],
  "inst-PRACT": [buy("PRACT", { money: "practice" })],
  "inst-EARN": [buy("EARN")],
};

function inDays(days: number): string {
  const [y, m, d] = newYorkToday()
    .split("-")
    .map((x) => Number(x));
  return new Date(Date.UTC(y, m - 1, d + days)).toISOString().slice(0, 10);
}
const earnings = (symbol: string, date: string): PlanHealthReason => ({
  kind: "earnings_soon",
  severity: "info",
  instrumentId: `inst-${symbol}`,
  figures: { date },
});

function renderPage(status: CoachStatus = ON, reasons: PlanHealthReason[] = []) {
  vi.mocked(ipc.coachStatus).mockResolvedValue(status);
  vi.mocked(ipc.planHealth).mockResolvedValue({
    money: "real",
    status: "on_track",
    reasons,
    mix: null,
    at: "2026-12-10T15:00:00Z",
  });
  const client = createQueryClient();
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter initialEntries={["/holdings"]}>
        <Routes>
          <Route path="/holdings" element={<HoldingsPage />} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return client;
}

const settle = () => act(() => new Promise<void>((r) => setTimeout(r, 20)));
const revisitButtons = () => screen.queryAllByRole("button", { name: HOLDINGS_COPY.revisit });
/** The symbols whose rows offer the button, in table order. */
async function offered(): Promise<string[]> {
  await screen.findByText("UP");
  await settle();
  return screen
    .queryAllByTestId("revisit")
    .map((r) => r.getAttribute("aria-label")?.replace("Why you bought ", "") ?? "");
}
const regionFor = (symbol: string) =>
  screen.getByRole("region", { name: `Why you bought ${symbol}` });

beforeEach(() => {
  vi.resetAllMocks();
  vi.mocked(ipc.journalList).mockImplementation((f: JournalFilter = {}) =>
    Promise.resolve({ items: JOURNAL[f.instrumentId ?? ""] ?? [] }),
  );
  vi.mocked(ipc.getPositions).mockResolvedValue(POSITIONS);
  vi.mocked(ipc.getBalances).mockRejectedValue({ kind: "network", message: "down" });
  vi.mocked(ipc.paperGetAccount).mockResolvedValue(null);
  vi.mocked(ipc.paperGetPositions).mockResolvedValue([]);
  vi.mocked(ipc.guidedBroadFunds).mockResolvedValue([]);
  vi.mocked(ipc.getInstrument).mockRejectedValue({ kind: "not_found", message: "none" });
  vi.mocked(ipc.planGet).mockResolvedValue({ accepted: null, draft: null });
  vi.mocked(ipc.learnGlossary).mockResolvedValue([]);
  vi.mocked(ipc.coachThesisRevisit).mockResolvedValue(
    answer({ route: "thesis_revisit", text: "You bought it for the **long term**." }),
  );
  useSessionStore.getState().setSession({
    state: "connected",
    host: "mock",
    build: "mock",
    accountIds: [1],
    selectedAccountId: 1,
  });
  useModeStore.getState().setState({ ...GUIDED_PRACTICE, money: "real" });
  act(() => clearCoachConversation());
});

describe("Revisit why you bought it", () => {
  it("shows on rows with a journal buy and a big move (exactly 5% or 20%, either way)", async () => {
    renderPage(ON, [earnings("EARN", inDays(3))]);
    expect(await offered()).toEqual(["UP", "DOWN", "LOSS", "EARN"]);
    expect(revisitButtons()).toHaveLength(4);
    // The journal is read only for rows that moved enough.
    const asked = vi.mocked(ipc.journalList).mock.calls.map(([f]) => f?.instrumentId);
    expect(asked).not.toContain("inst-QUIET");
    expect(ipc.journalList).toHaveBeenCalledWith({ instrumentId: "inst-UP", money: "real" });
    expect(unnamedControls()).toEqual([]);
  });

  it("earnings count only within 7 days", async () => {
    renderPage(ON, [earnings("EARN", inDays(8))]);
    expect(await offered()).not.toContain("EARN");
  });

  it("asks only when pressed, once, and shows the answer under the row", async () => {
    const user = userEvent.setup();
    const client = renderPage();
    await offered();
    await act(() => client.invalidateQueries());
    act(() => void window.dispatchEvent(new Event("focus")));
    await settle();
    expect(ipc.coachThesisRevisit).not.toHaveBeenCalled();

    const reply = deferred<ReturnType<typeof answer>>();
    vi.mocked(ipc.coachThesisRevisit).mockReturnValueOnce(reply.promise);
    await user.click(
      within(regionFor("DOWN")).getByRole("button", { name: HOLDINGS_COPY.revisit }),
    );
    expect(ipc.coachThesisRevisit).toHaveBeenCalledExactlyOnceWith("inst-DOWN");
    expect(within(regionFor("DOWN")).getByRole("status")).toHaveTextContent(
      HOLDINGS_COPY.revisitAsking,
    );
    expect(within(regionFor("DOWN")).queryByRole("button")).not.toBeInTheDocument();
    await act(async () =>
      reply.resolve(
        answer({ route: "thesis_revisit", text: "You bought it for the **long term**." }),
      ),
    );
    const region = regionFor("DOWN");
    expect(within(region).getByText("long term").tagName).toBe("STRONG");
    expect(region).toHaveTextContent(COACH_COPY.disclaimer);
    // Other rows are untouched.
    expect(regionFor("UP")).not.toHaveTextContent("long term");
    expect(ipc.coachThesisRevisit).toHaveBeenCalledTimes(1);

    await user.click(within(region).getByRole("button", { name: COACH_COPY.dismiss }));
    expect(regionFor("DOWN")).not.toHaveTextContent("long term");
    expect(
      within(regionFor("DOWN")).getByRole("button", { name: HOLDINGS_COPY.revisit }),
    ).toBeEnabled();
  });

  it("shows the blocked message and other errors; the button stays for another try", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachThesisRevisit).mockRejectedValueOnce(
      appError("blocked", "There's no reason saved for this one yet."),
    );
    renderPage();
    await offered();
    await user.click(within(regionFor("UP")).getByRole("button", { name: HOLDINGS_COPY.revisit }));
    expect(await within(regionFor("UP")).findByTestId("coach-problem")).toHaveTextContent(
      "There's no reason saved for this one yet.",
    );
    await settle();
    expect(ipc.coachThesisRevisit).toHaveBeenCalledTimes(1);

    vi.mocked(ipc.coachThesisRevisit).mockRejectedValueOnce({
      ...appError("api", "Coach is down."),
      requestId: "r-7",
    });
    await user.click(within(regionFor("UP")).getByRole("button", { name: HOLDINGS_COPY.revisit }));
    expect(await within(regionFor("UP")).findByTestId("coach-problem")).toHaveTextContent(
      "Coach is down. Request ID: r-7",
    );
  });

  it("not shown while the coach is off; the journal isn't read for it", async () => {
    renderPage(NEW);
    expect(await offered()).toEqual([]);
    expect(ipc.journalList).not.toHaveBeenCalled();
    expect(ipc.coachThesisRevisit).not.toHaveBeenCalled();
  });

  it("at the limit: says so in place of the button", async () => {
    renderPage({ ...ON, capReached: true });
    await offered();
    expect(revisitButtons()).toHaveLength(0);
    expect(within(regionFor("UP")).getByText(COACH_COPY.capReached("$10.00"))).toBeInTheDocument();
  });

  it("an answer on its way when the coach is cleared (money, account, mode) is dropped", async () => {
    const user = userEvent.setup();
    const reply = deferred<ReturnType<typeof answer>>();
    vi.mocked(ipc.coachThesisRevisit).mockReturnValueOnce(reply.promise);
    renderPage();
    await offered();
    await user.click(within(regionFor("UP")).getByRole("button", { name: HOLDINGS_COPY.revisit }));
    act(() => clearCoachConversation());
    await act(async () => reply.resolve(answer({ route: "thesis_revisit", text: "Old answer." })));
    expect(screen.queryByText("Old answer.")).not.toBeInTheDocument();
    expect(useRevisitStore.getState().byInstrument).toEqual({});
  });
});
