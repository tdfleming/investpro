import { screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { openOrdersKey } from "../../lib/events";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { StructuredActionPart } from "../../lib/types";
import { BatchPreview, FROM_OMNI } from "../orders/BatchPreview";
import { useTicketStore } from "../orders/useTicketStore";
import { useSessionStore } from "../shell/sessionStore";
import { ActionCard, CARD_FOOTNOTE, SCREENER_SOON, SUGGESTION_EXPIRED } from "./ActionCard";
import { useOmniStore } from "./omniStore";
import { ACCOUNT, draft, okValidation, order, renderWithProviders } from "./testUtils";

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(() => Promise.resolve(() => undefined)),
}));

vi.mock("../../lib/ipc", () => ({
  omniActionToDrafts: vi.fn(),
  validateOrder: vi.fn(),
  listOrders: vi.fn(),
  openChartWindow: vi.fn(),
  searchInstruments: vi.fn(),
  cancelOrder: vi.fn(),
  getLiveTrading: vi.fn(),
  // Omni must never reach these:
  previewBatch: vi.fn(),
  submitBatch: vi.fn(),
  previewReplace: vi.fn(),
  submitReplace: vi.fn(),
  cancelAllOrders: vi.fn(),
  setLiveTrading: vi.fn(),
}));

function expectNothingSent() {
  expect(ipc.previewBatch).not.toHaveBeenCalled();
  expect(ipc.submitBatch).not.toHaveBeenCalled();
  expect(ipc.previewReplace).not.toHaveBeenCalled();
  expect(ipc.submitReplace).not.toHaveBeenCalled();
  expect(ipc.cancelAllOrders).not.toHaveBeenCalled();
  expect(ipc.setLiveTrading).not.toHaveBeenCalled();
}

const NEW_PART: StructuredActionPart = {
  action_id: "a-1",
  clicked: false,
  action: {
    prefill_order: {
      action_type: "NEW",
      orders: [
        {
          symbol: "AAPL",
          side: "BUY",
          quantity: "1",
          order_type: "LIMIT",
          time_in_force: "DAY",
          limit_price: "150.00",
        },
      ],
    },
  },
};

beforeEach(() => {
  for (const fn of Object.values(ipc)) {
    if (typeof fn === "function" && "mockReset" in fn) (fn as ReturnType<typeof vi.fn>).mockReset();
  }
  vi.mocked(ipc.listOrders).mockResolvedValue({ items: [] });
  vi.mocked(ipc.getLiveTrading).mockResolvedValue(false);
  useTicketStore.getState().reset();
  useOmniStore.getState().reset();
  useSessionStore.setState({
    session: {
      state: "connected",
      host: "localhost:4011",
      build: "mock",
      accountIds: [ACCOUNT],
      selectedAccountId: ACCOUNT,
    },
  });
});

describe("SUGGESTED ORDER (PREFILL_ORDER NEW)", () => {
  it("'Open in order ticket' only pre-fills the batch (From Omni) and opens /orders", async () => {
    const user = userEvent.setup();
    const d = draft();
    vi.mocked(ipc.omniActionToDrafts).mockResolvedValue([d]);
    vi.mocked(ipc.validateOrder).mockResolvedValue(okValidation(d));
    renderWithProviders(
      <>
        <ActionCard part={NEW_PART} responseId="r-1" />
        <BatchPreview />
      </>,
    );

    const card = screen.getByRole("region", { name: "Suggested order" });
    expect(within(card).getByText("BUY 1 AAPL LMT 150.00 DAY")).toHaveClass(
      "whitespace-pre",
      "font-num",
    );
    expect(within(card).getByText(CARD_FOOTNOTE)).toBeInTheDocument();

    const open = within(card).getByRole("button", { name: "Open in order ticket" });
    await waitFor(() => expect(open).toBeEnabled());
    expect(ipc.omniActionToDrafts).toHaveBeenCalledWith("r-1", "a-1");
    await user.click(open);

    await waitFor(() => expect(useTicketStore.getState().batch).toHaveLength(1));
    const item = useTicketStore.getState().batch[0];
    expect(item.draft).toMatchObject({ draftId: "d-1", source: "omni", limitPrice: "150.00" });
    expect(screen.getByTestId("location")).toHaveTextContent("/orders");
    // The batch row carries the badge; the user still has to Preview, then Submit.
    const row = await screen.findByTestId("batch-row");
    expect(within(row).getByText(FROM_OMNI)).toBeInTheDocument();
    expect(within(card).getByRole("status")).toHaveTextContent("Preview, then submit to send.");
    expectNothingSent();

    // A second click doesn't add the same drafts twice.
    await user.click(open);
    expect(useTicketStore.getState().batch).toHaveLength(1);
    expectNothingSent();
  });

  it("shows the short warning, and doesn't add a blocked short", async () => {
    const user = userEvent.setup();
    const d = draft({ symbol: "GME", side: "SELL", quantity: "10" });
    vi.mocked(ipc.omniActionToDrafts).mockResolvedValue([d]);
    vi.mocked(ipc.validateOrder).mockResolvedValue({
      ok: true,
      fieldErrors: {},
      planned: [],
      short: {
        heldLong: "0",
        openSellQty: "0",
        shortQty: "10",
        closeQty: "0",
        allowed: false,
        blockReason: "hard_to_borrow",
        shortableAttribute: "HARD_TO_BORROW",
        rule201: false,
      },
    });
    renderWithProviders(<ActionCard part={NEW_PART} responseId="r-1" />);
    expect(await screen.findByTestId("omni-short-warning")).toHaveTextContent(
      "Can't short GME: it's hard to borrow",
    );
    await user.click(screen.getByRole("button", { name: "Open in order ticket" }));
    expect(await screen.findByText(/Not added:/)).toBeInTheDocument();
    expect(useTicketStore.getState().batch).toHaveLength(0);
    expect(screen.getByTestId("location")).toHaveTextContent("/portfolio");
    expectNothingSent();
  });

  it("history suggestions (no response id) can't be converted", () => {
    renderWithProviders(<ActionCard part={NEW_PART} responseId={null} />);
    expect(screen.getByText(SUGGESTION_EXPIRED)).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Open in order ticket" })).toBeDisabled();
    expect(ipc.omniActionToDrafts).not.toHaveBeenCalled();
  });

  it("Dismiss hides the card without calling anything", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniActionToDrafts).mockResolvedValue([draft()]);
    vi.mocked(ipc.validateOrder).mockResolvedValue(okValidation(draft()));
    renderWithProviders(<ActionCard part={NEW_PART} responseId="r-1" />);
    await user.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("region", { name: "Suggested order" })).not.toBeInTheDocument();
    expect(useTicketStore.getState().batch).toHaveLength(0);
  });
});

describe("SUGGESTED CHANGE (PREFILL_ORDER MODIFY)", () => {
  const part: StructuredActionPart = {
    action_id: "a-2",
    clicked: false,
    action: {
      prefill_order: {
        action_type: "MODIFY",
        orders: [{ account_id: ACCOUNT, order_id: "o-1", limit_price: "178.00" }],
      },
    },
  };

  it("'Open in replace' opens the existing replace mode with Omni's values", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniActionToDrafts).mockResolvedValue({ kind: "modify", orderIds: ["o-1"] });
    const client = createQueryClient();
    client.setQueryData(openOrdersKey(ACCOUNT), [order()]);
    renderWithProviders(<ActionCard part={part} responseId="r-1" />, client);

    const card = screen.getByRole("region", { name: "Suggested change" });
    expect(within(card).getByText("BUY 10 AAPL LMT 170.00")).toBeInTheDocument();
    expect(within(card).getByText("Change: Limit 178.00")).toBeInTheDocument();
    await user.click(
      within(card).getByRole("button", { name: "Open in replace BUY 10 AAPL LMT 170.00" }),
    );

    await waitFor(() => expect(useTicketStore.getState().replaceTarget?.id).toBe("o-1"));
    expect(useTicketStore.getState().replaceSuggested).toEqual({ limitPrice: "178.00" });
    expect(screen.getByTestId("location")).toHaveTextContent("/orders");
    expectNothingSent();
  });

  it("is disabled when the order is no longer open", async () => {
    const client = createQueryClient();
    client.setQueryData(openOrdersKey(ACCOUNT), []);
    renderWithProviders(<ActionCard part={part} responseId="r-1" />, client);
    expect(screen.getByRole("button", { name: /Open in replace/ })).toBeDisabled();
    expect(screen.getByText("This order is no longer open.")).toBeInTheDocument();
  });

  it("refuses when Rust's order ids don't match", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.omniActionToDrafts).mockResolvedValue({ kind: "modify", orderIds: ["other"] });
    const client = createQueryClient();
    client.setQueryData(openOrdersKey(ACCOUNT), [order()]);
    renderWithProviders(<ActionCard part={part} responseId="r-1" />, client);
    await user.click(screen.getByRole("button", { name: /Open in replace/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent("no longer matches");
    expect(useTicketStore.getState().replaceTarget).toBeNull();
  });
});

describe("SUGGESTED CANCEL (PREFILL_ORDER CANCEL)", () => {
  const part: StructuredActionPart = {
    action_id: "a-3",
    clicked: false,
    action: {
      prefill_order: {
        action_type: "CANCEL",
        orders: [
          { account_id: ACCOUNT, order_id: "o-1" },
          { account_id: ACCOUNT, order_id: "o-2" },
        ],
      },
    },
  };

  it("'Review cancel…' goes through cancel_order (native dialog), one per order", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.cancelOrder)
      .mockRejectedValueOnce({ kind: "cancelled_by_user", message: "Kept." })
      .mockResolvedValue(undefined);
    const client = createQueryClient();
    client.setQueryData(openOrdersKey(ACCOUNT), [
      order(),
      order({ id: "o-2", symbol: "MSFT", quantity: "5", limit_price: "400.00" }),
    ]);
    renderWithProviders(<ActionCard part={part} responseId="r-1" />, client);

    const card = screen.getByRole("region", { name: "Suggested cancel" });
    expect(within(card).getByText(CARD_FOOTNOTE)).toBeInTheDocument();
    const first = within(card).getByRole("button", {
      name: "Review cancel BUY 10 AAPL LMT 170.00",
    });
    await user.click(first);
    expect(ipc.cancelOrder).toHaveBeenCalledTimes(1);
    expect(ipc.cancelOrder).toHaveBeenLastCalledWith("o-1");
    // Safe button: no error shown.
    expect(within(card).queryByRole("alert")).not.toBeInTheDocument();

    await user.click(
      within(card).getByRole("button", { name: "Review cancel BUY 5 MSFT LMT 400.00" }),
    );
    expect(ipc.cancelOrder).toHaveBeenCalledTimes(2);
    expect(ipc.cancelOrder).toHaveBeenLastCalledWith("o-2");
    expect(await within(card).findByText("Cancel requested.")).toBeInTheDocument();
    expect(ipc.cancelAllOrders).not.toHaveBeenCalled();
  });
});

describe("chips", () => {
  it("OPEN_CHART opens the existing chart window with the listing venue", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.searchInstruments).mockResolvedValue([
      { symbol: "AAPL", venue: "XNAS" } as Awaited<
        ReturnType<typeof ipc.searchInstruments>
      >[number],
    ]);
    vi.mocked(ipc.openChartWindow).mockResolvedValue(undefined);
    renderWithProviders(
      <ActionCard
        part={{
          action_id: "a-4",
          clicked: false,
          action: { open_chart: { symbol: "AAPL", timeframe: "1M" } },
        }}
        responseId="r-1"
      />,
    );
    await user.click(screen.getByRole("button", { name: "Open AAPL chart" }));
    expect(ipc.openChartWindow).toHaveBeenCalledWith("AAPL", "XNAS", "D");
  });

  it("OPEN_SCREENER is a disabled chip until Phase 5", async () => {
    const user = userEvent.setup();
    renderWithProviders(
      <ActionCard
        part={{ action_id: "a-5", clicked: false, action: { open_screener: { filters: [] } } }}
        responseId="r-1"
      />,
    );
    const chip = screen.getByRole("button", { name: /Open screener/ });
    expect(chip).toHaveAttribute("aria-disabled", "true");
    expect(chip).toHaveAttribute("title", SCREENER_SOON);
    await user.click(chip);
    expect(screen.getByTestId("location")).toHaveTextContent("/portfolio");
  });

  it("OPEN_ENTITLEMENT_CONSENT opens the consent screen", async () => {
    const user = userEvent.setup();
    renderWithProviders(
      <ActionCard
        part={{
          action_id: "a-6",
          clicked: false,
          action: {
            open_entitlement_consent: {
              account_ids: [ACCOUNT],
              agreement_key: "omni_account_data_access",
              entitlement_codes: ["omni.account_data"],
              reason: "Portfolio analysis requires Omni consent to access account data.",
            },
          },
        }}
        responseId="r-1"
      />,
    );
    expect(screen.getByText(/Portfolio analysis requires/)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Review and enable…" }));
    expect(useOmniStore.getState()).toMatchObject({ open: true, view: "consent" });
  });
});
