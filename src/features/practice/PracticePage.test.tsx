// N2-03: the Practice screen (UI_SPEC §10.7): header with the PRACTICE badge, tiles, open
// orders with Cancel, fills, reset (Rust raises the dialog), the create state, and the four
// data states. Only `paper_*` commands are mocked: any other command would throw.
import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { PRACTICE_BADGE_LABEL } from "../../components/PracticeBadge";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { OrderDraft, PaperAccount, PaperFill, PaperOrder } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { PRACTICE_COPY } from "./copy";
import { PracticePage } from "./PracticePage";

vi.mock("../../lib/ipc", () => ({
  paperGetAccount: vi.fn(),
  paperGetPositions: vi.fn(),
  paperListOrders: vi.fn(),
  paperListFills: vi.fn(),
  paperCreateAccount: vi.fn(),
  paperResetAccount: vi.fn(),
  paperCancelOrder: vi.fn(),
  learnGraduation: vi.fn(),
  modeSetMoney: vi.fn(),
}));

const ACCOUNT: PaperAccount = {
  id: "pa-1",
  startingCash: "10000",
  cash: "9579.62",
  equity: "10010.60",
  marketValue: "430.98",
  createdAt: "2026-12-10T15:00:00Z",
  resetCount: 0,
};

function draft(side: "BUY" | "SELL", qty: string, limit?: string): OrderDraft {
  return {
    draftId: "d",
    symbol: "AAPL",
    side,
    quantity: qty,
    orderType: limit ? "LIMIT" : "MARKET",
    limitPrice: limit,
    timeInForce: "GOOD_TILL_CANCEL",
    strategy: "SOR",
    extendedHours: false,
    source: "ticket",
  };
}

const OPEN: PaperOrder = {
  id: "pp-3",
  draft: draft("SELL", "2", "215"),
  status: "open",
  limitPrice: "215",
  createdAt: "2026-12-10T15:05:00Z",
  updatedAt: "2026-12-10T15:05:00Z",
};
const FILLED: PaperOrder = {
  ...OPEN,
  id: "pp-1",
  draft: draft("BUY", "4"),
  status: "filled",
  limitPrice: undefined,
  filledPrice: "210.14",
};
const FILL: PaperFill = {
  id: "pf-1",
  orderId: "pp-1",
  instrumentId: "aapl",
  symbol: "AAPL",
  side: "BUY",
  quantity: "4",
  price: "210.14",
  at: "2026-12-10T15:01:00Z",
};

const never = <T,>() => new Promise<T>(() => {});

function happy() {
  vi.mocked(ipc.paperGetAccount).mockResolvedValue(ACCOUNT);
  vi.mocked(ipc.paperListOrders).mockImplementation((f) =>
    Promise.resolve(f.status === "open" ? [OPEN] : [OPEN, FILLED]),
  );
  vi.mocked(ipc.paperListFills).mockResolvedValue({ items: [FILL] });
  vi.mocked(ipc.learnGraduation).mockResolvedValue({ items: [] });
}

function renderPage() {
  const client = createQueryClient();
  render(
    <QueryClientProvider client={client}>
      <PracticePage />
    </QueryClientProvider>,
  );
  return client;
}

const card = (name: string) => screen.getByRole("region", { name });

beforeEach(() => {
  vi.clearAllMocks();
});

describe("PracticePage", () => {
  it("header: title, PRACTICE badge and the exact lead", async () => {
    happy();
    renderPage();
    expect(screen.getByRole("heading", { level: 1, name: "Practice" })).toBeInTheDocument();
    expect(screen.getByRole("img", { name: PRACTICE_BADGE_LABEL })).toBeInTheDocument();
    expect(
      screen.getByText("Pretend money, real prices. Nothing here is sent to ClearStreet."),
    ).toBeInTheDocument();
    expect(await screen.findByText("$10,010.60")).toBeInTheDocument();
  });

  it("loading: skeletons", () => {
    vi.mocked(ipc.paperGetAccount).mockReturnValue(never());
    renderPage();
    expect(screen.getByTestId("practice-loading")).toBeInTheDocument();
  });

  it("error: Rust's message and Retry", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.paperGetAccount).mockRejectedValue({
      kind: "internal",
      message: "Couldn't read the practice account.",
    });
    renderPage();
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Couldn't read the practice account.",
    );
    happy();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText("$10,010.60")).toBeInTheDocument();
  });

  it("data: tiles, open orders, fills, the settle note; every control named", async () => {
    happy();
    renderPage();
    expect(await screen.findByText("$10,010.60")).toBeInTheDocument();
    expect(screen.getByText("Started with $10,000.00")).toBeInTheDocument();
    expect(screen.getByText("$9,579.62")).toBeInTheDocument();
    expect(screen.getByText("+$10.60")).toBeInTheDocument();
    expect(screen.getByText("(+0.11%)")).toBeInTheDocument();
    for (const label of ["Practice value", "Cash", "Gain since start", "Trades"]) {
      expect(screen.getByText(label)).toBeInTheDocument();
    }
    await waitFor(() => expect(screen.getByText("1")).toBeInTheDocument()); // one filled order

    const orders = card(PRACTICE_COPY.openOrders.title);
    expect(
      await within(orders).findByText("Sell 2 AAPL · Limit 215.00 · Until cancelled"),
    ).toBeInTheDocument();
    const fills = card(PRACTICE_COPY.fills.title);
    const row = await within(fills).findByRole("row", { name: /Bought AAPL/ });
    expect(within(row).getByText("210.14")).toBeInTheDocument();
    expect(within(row).getByText("4")).toBeInTheDocument();
    expect(screen.getByText(PRACTICE_COPY.settle)).toBeInTheDocument();
    // N6-03: the graduation card (its own tests: GraduationCard.test.tsx).
    expect(card("Graduate to real money")).toBeInTheDocument();
    expect(unnamedControls()).toEqual([]);
  });

  it("empty: no open orders, no fills", async () => {
    vi.mocked(ipc.paperGetAccount).mockResolvedValue(ACCOUNT);
    vi.mocked(ipc.paperListOrders).mockResolvedValue([]);
    vi.mocked(ipc.paperListFills).mockResolvedValue({ items: [] });
    renderPage();
    expect(await screen.findByText(PRACTICE_COPY.openOrders.empty)).toBeInTheDocument();
    expect(await screen.findByText(PRACTICE_COPY.fills.empty)).toBeInTheDocument();
  });

  it("Cancel cancels that practice order with no dialog and refreshes", async () => {
    const user = userEvent.setup();
    happy();
    vi.mocked(ipc.paperCancelOrder).mockResolvedValue(undefined);
    renderPage();
    const button = await screen.findByRole("button", {
      name: "Cancel practice order: Sell 2 AAPL · Limit 215.00 · Until cancelled",
    });
    const before = vi.mocked(ipc.paperListOrders).mock.calls.length;
    await user.click(button);
    expect(ipc.paperCancelOrder).toHaveBeenCalledWith("pp-3");
    await waitFor(() =>
      expect(vi.mocked(ipc.paperListOrders).mock.calls.length).toBeGreaterThan(before),
    );
  });

  it("a failed cancel shows Rust's message", async () => {
    const user = userEvent.setup();
    happy();
    vi.mocked(ipc.paperCancelOrder).mockRejectedValue({
      kind: "validation",
      message: "Only open practice orders can be cancelled.",
    });
    renderPage();
    await user.click(await screen.findByRole("button", { name: /^Cancel practice order/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "Only open practice orders can be cancelled.",
    );
  });

  it("no practice account: the create state with the practice amount", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.paperGetAccount).mockResolvedValue(null);
    vi.mocked(ipc.paperCreateAccount).mockImplementation(() => {
      happy();
      return Promise.resolve(ACCOUNT);
    });
    renderPage();
    expect(await screen.findByText(PRACTICE_COPY.create.body)).toBeInTheDocument();
    const amount = screen.getByRole("textbox", { name: /Choose your practice amount/ });
    expect(amount).toHaveValue("10000");
    expect(unnamedControls()).toEqual([]);
    await user.click(screen.getByRole("button", { name: PRACTICE_COPY.create.action }));
    expect(ipc.paperCreateAccount).toHaveBeenCalledWith("10000");
    expect(await screen.findByText("$10,010.60")).toBeInTheDocument();
  });

  it("create: out-of-range amounts are caught; Rust's startingCash error lands on the field", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.paperGetAccount).mockResolvedValue(null);
    vi.mocked(ipc.paperCreateAccount).mockRejectedValue({
      kind: "validation",
      message: "Some fields need attention.",
      details: { startingCash: "Use whole dollars." },
    });
    renderPage();
    const amount = await screen.findByRole("textbox", { name: /Choose your practice amount/ });
    await user.clear(amount);
    await user.type(amount, "2000000");
    await user.click(screen.getByRole("button", { name: PRACTICE_COPY.create.action }));
    expect(screen.getByText(PRACTICE_COPY.amount.error)).toBeInTheDocument();
    expect(ipc.paperCreateAccount).not.toHaveBeenCalled();
    await user.clear(amount);
    await user.type(amount, "5000");
    await user.click(screen.getByRole("button", { name: PRACTICE_COPY.create.action }));
    expect(await screen.findByText("Use whole dollars.")).toBeInTheDocument();
  });

  it("reset: amount first, then Rust's dialog; the safe button shows nothing", async () => {
    const user = userEvent.setup();
    happy();
    vi.mocked(ipc.paperResetAccount).mockRejectedValueOnce({
      kind: "cancelled_by_user",
      message: "Cancelled.",
    });
    vi.mocked(ipc.paperResetAccount).mockResolvedValueOnce({ ...ACCOUNT, resetCount: 1 });
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Reset practice account…" }));
    const amount = screen.getByRole("textbox", { name: /Choose your practice amount/ });
    expect(amount).toHaveValue("10000");
    await user.clear(amount);
    await user.type(amount, "20000");

    // "Keep account" in Rust's dialog: nothing shown, the form stays.
    await user.click(screen.getByRole("button", { name: "Reset" }));
    expect(ipc.paperResetAccount).toHaveBeenCalledWith("20000");
    await waitFor(() => expect(screen.getByRole("button", { name: "Reset" })).toBeEnabled());
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();

    // "Reset": done.
    await user.click(screen.getByRole("button", { name: "Reset" }));
    expect(await screen.findByRole("status")).toHaveTextContent(PRACTICE_COPY.reset.done);
    expect(screen.getByRole("button", { name: "Reset practice account…" })).toBeInTheDocument();
  });

  it("reset: Don't reset closes the form without calling Rust", async () => {
    const user = userEvent.setup();
    happy();
    renderPage();
    await user.click(await screen.findByRole("button", { name: "Reset practice account…" }));
    await user.click(screen.getByRole("button", { name: "Don't reset" }));
    expect(ipc.paperResetAccount).not.toHaveBeenCalled();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
  });
});
