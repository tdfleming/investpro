import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useAnnounceStore } from "../../lib/announce";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Order, OrderUpdate, PreviewResult, UnknownOrderStatus } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";
import { LIVE_OFF_TOOLTIP } from "./BatchPreview";
import { OrderLists } from "./OrderLists";
import { OrderRowActions, SEND_AGAIN_READY, UnknownRowActions } from "./OrderRowActions";
import { REPLACE_NOTE, ReplaceTicket } from "./ReplaceTicket";
import { useOrderUpdates } from "./useOrderData";
import { useTicketStore } from "./useTicketStore";

type Listener = (event: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

// No submit_batch / cancel_all here: a row action must only reach its own command.
vi.mock("../../lib/ipc", () => ({
  listOrders: vi.fn(),
  getExecutions: vi.fn(),
  getLiveTrading: vi.fn(),
  cancelOrder: vi.fn(),
  previewReplace: vi.fn(),
  submitReplace: vi.fn(),
  checkUnknownOrder: vi.fn(),
  dismissUnknownOrder: vi.fn(),
  resubmitUnknownOrder: vi.fn(),
}));

const ACCOUNT = 19816;

function order(overrides: Partial<Order> = {}): Order {
  return {
    id: "o-1",
    client_order_id: "ip-0193a1b2-c3d4-7e5f-a7f2",
    account_id: ACCOUNT,
    symbol: "AAPL",
    instrument_id: "inst-aapl",
    instrument_type: "COMMON_STOCK",
    side: "BUY",
    status: "NEW",
    order_type: "LIMIT",
    time_in_force: "DAY",
    quantity: "200",
    filled_quantity: "0",
    leaves_quantity: "200",
    limit_price: "48.00",
    strategy: { type: "SOR" },
    details: [],
    venue: "XNAS",
    created_at: "2026-12-07T14:30:00Z",
    updated_at: "2026-12-07T14:30:05Z",
    ...overrides,
  };
}

function update(open: Order[], unknown: UnknownOrderStatus[] = []): OrderUpdate {
  return { at: "2026-12-07T15:00:00Z", accountId: ACCOUNT, open, recentExecutions: [], unknown };
}

function Harness() {
  useOrderUpdates();
  const target = useTicketStore((s) => s.replaceTarget);
  return (
    <>
      {target && <ReplaceTicket key={target.id} order={target} />}
      <OrderLists
        actions={(o) => <OrderRowActions order={o} />}
        unknownActions={(row) => <UnknownRowActions row={row} />}
      />
    </>
  );
}

async function setup(open: Order[], unknown: UnknownOrderStatus[] = []) {
  render(
    <QueryClientProvider client={createQueryClient()}>
      <Harness />
    </QueryClientProvider>,
  );
  await waitFor(() => expect(listeners.get("order-update")).toBeDefined());
  await act(async () => {
    listeners.get("order-update")?.({ payload: update(open, unknown) });
    await new Promise((r) => setTimeout(r, 0));
  });
}

async function setLive(on: boolean) {
  await waitFor(() => expect(listeners.get("live-trading-changed")).toBeDefined());
  act(() => listeners.get("live-trading-changed")?.({ payload: { on } }));
}

beforeEach(() => {
  listeners.clear();
  vi.mocked(ipc.listOrders).mockReset().mockResolvedValue({ items: [] });
  vi.mocked(ipc.getExecutions).mockReset().mockResolvedValue({ items: [] });
  vi.mocked(ipc.getLiveTrading).mockReset().mockResolvedValue(false);
  vi.mocked(ipc.cancelOrder).mockReset();
  vi.mocked(ipc.previewReplace).mockReset();
  vi.mocked(ipc.submitReplace).mockReset();
  vi.mocked(ipc.checkUnknownOrder).mockReset();
  vi.mocked(ipc.dismissUnknownOrder).mockReset();
  vi.mocked(ipc.resubmitUnknownOrder).mockReset();
  useTicketStore.getState().reset();
  useAnnounceStore.setState({ message: "", seq: 0 });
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

describe("Cancel (single)", () => {
  it("calls cancel_order once with the broker id; Rust raises the dialog", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.cancelOrder).mockResolvedValue(undefined);
    await setup([order()]);
    await user.click(screen.getByRole("button", { name: "Cancel BUY 200 AAPL LMT 48.00" }));
    expect(ipc.cancelOrder).toHaveBeenCalledTimes(1);
    expect(ipc.cancelOrder).toHaveBeenCalledWith("o-1");
    await waitFor(() =>
      expect(useAnnounceStore.getState().message).toBe(
        "Cancel requested for BUY 200 AAPL LMT 48.00.",
      ),
    );
  });

  it("shows ClearStreet's message on failure and does not retry", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.cancelOrder).mockRejectedValue({ kind: "api", message: "Order is not open" });
    await setup([order()]);
    await user.click(screen.getByRole("button", { name: /^Cancel BUY/ }));
    expect(await screen.findByRole("alert")).toHaveTextContent("Order is not open");
    expect(ipc.cancelOrder).toHaveBeenCalledTimes(1);
  });

  it("stays quiet when the dialog's safe button is pressed", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.cancelOrder).mockRejectedValue({ kind: "cancelled_by_user", message: "x" });
    await setup([order()]);
    await user.click(screen.getByRole("button", { name: /^Cancel BUY/ }));
    await waitFor(() => expect(ipc.cancelOrder).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("disables Cancel while a cancel is pending and Replace while a replace is pending", async () => {
    await setup([
      order({ id: "o-1", status: "PENDING_CANCEL" }),
      order({ id: "o-2", status: "PENDING_REPLACE", symbol: "XLE" }),
    ]);
    expect(screen.getByRole("button", { name: /^Cancel BUY 200 AAPL/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: /^Replace BUY 200 AAPL/ })).toBeDisabled();
    expect(screen.getByRole("button", { name: /^Cancel BUY 200 XLE/ })).toBeEnabled();
    expect(screen.getByRole("button", { name: /^Replace BUY 200 XLE/ })).toBeDisabled();
  });
});

describe("Replace", () => {
  it("opens the ticket in Replace order mode with only the editable fields", async () => {
    const user = userEvent.setup();
    await setup([order()]);
    await user.click(screen.getByRole("button", { name: /^Replace BUY/ }));
    const form = screen.getByRole("form", { name: "Replace order" });
    expect(within(form).getByLabelText("Quantity")).toHaveValue("200");
    expect(within(form).getByLabelText("Limit price")).toHaveValue("48.00");
    expect(within(form).queryByLabelText("Stop price")).not.toBeInTheDocument();
    expect(within(form).queryByLabelText("Time in force")).not.toBeInTheDocument();
    expect(screen.getByText(REPLACE_NOTE)).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: /Close replace/ }));
    expect(screen.queryByRole("form", { name: "Replace order" })).not.toBeInTheDocument();
  });

  it("moves focus to Quantity on open and back to the row's Replace button on close (P7-05)", async () => {
    const user = userEvent.setup();
    await setup([order()]);
    const replace = screen.getByRole("button", { name: /^Replace BUY/ });
    replace.focus();
    await user.keyboard("{Enter}");
    const form = screen.getByRole("form", { name: "Replace order" });
    expect(within(form).getByLabelText("Quantity")).toHaveFocus();
    await user.click(screen.getByRole("button", { name: /Close replace/ }));
    expect(screen.getByRole("button", { name: /^Replace BUY/ })).toHaveFocus();
    expect(vi.mocked(ipc.previewReplace)).not.toHaveBeenCalled();
    expect(vi.mocked(ipc.submitReplace)).not.toHaveBeenCalled();
  });

  it("previews, needs live trading, then hands Rust only the token", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.previewReplace).mockResolvedValue({
      token: "rp-1",
      expiresAt: new Date(Date.now() + 60_000).toISOString(),
      before: "BUY 200 AAPL LMT 48.00 DAY",
      after: "BUY 200 AAPL LMT 49.00 DAY",
    });
    vi.mocked(ipc.submitReplace).mockResolvedValue(order({ status: "PENDING_REPLACE" }));
    await setup([order()]);
    await user.click(screen.getByRole("button", { name: /^Replace BUY/ }));
    const price = screen.getByLabelText("Limit price");
    await user.clear(price);
    await user.type(price, "49");
    await user.click(screen.getByRole("button", { name: "Preview replace" }));
    expect(ipc.previewReplace).toHaveBeenCalledWith("o-1", { quantity: "200", limitPrice: "49" });
    const box = await screen.findByTestId("replace-preview");
    expect(box).toHaveTextContent("BUY 200 AAPL LMT 48.00 DAY");
    expect(box).toHaveTextContent("BUY 200 AAPL LMT 49.00 DAY");

    const submit = screen.getByRole("button", { name: "Replace order…" });
    expect(submit).toBeDisabled();
    expect(submit).toHaveAttribute("title", LIVE_OFF_TOOLTIP);
    await setLive(true);
    expect(submit).toBeEnabled();
    await user.click(submit);
    expect(ipc.submitReplace).toHaveBeenCalledTimes(1);
    expect(ipc.submitReplace).toHaveBeenCalledWith("rp-1");
    await waitFor(() =>
      expect(screen.queryByRole("form", { name: "Replace order" })).not.toBeInTheDocument(),
    );
  });

  it("shows Rust's field errors under the fields", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.previewReplace).mockRejectedValue({
      kind: "validation",
      message: "Some fields need attention.",
      details: { limitPrice: "Too many decimal places." },
    });
    await setup([order()]);
    await user.click(screen.getByRole("button", { name: /^Replace BUY/ }));
    await user.click(screen.getByRole("button", { name: "Preview replace" }));
    expect(await screen.findByText("Too many decimal places.")).toBeInTheDocument();
    expect(screen.getByLabelText("Limit price")).toHaveAttribute("aria-invalid", "true");
  });

  it("an unknown outcome drops the token and is never retried", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.getLiveTrading).mockResolvedValue(true);
    vi.mocked(ipc.previewReplace).mockResolvedValue({
      token: "rp-1",
      expiresAt: new Date(Date.now() + 60_000).toISOString(),
      before: "a",
      after: "b",
    });
    const message =
      "ClearStreet didn't confirm the replace. The order now shows as NEW. Nothing was retried. Check the order list for the final status.";
    vi.mocked(ipc.submitReplace).mockRejectedValue({ kind: "outcome_unknown", message });
    await setup([order()]);
    await user.click(screen.getByRole("button", { name: /^Replace BUY/ }));
    await user.click(screen.getByRole("button", { name: "Preview replace" }));
    const submit = await screen.findByRole("button", { name: "Replace order…" });
    await waitFor(() => expect(submit).toBeEnabled());
    await user.click(submit);
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(message);
    expect(alert).toHaveAttribute("data-tone", "live");
    expect(screen.queryByRole("button", { name: "Replace order…" })).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Preview replace" })).toBeInTheDocument();
    expect(ipc.submitReplace).toHaveBeenCalledTimes(1);
  });
});

const CID = "ip-0193a7f2-0000-7000-8000-00000000abcd";
const LABEL = "ip-0193\u2026abcd";

describe("UNKNOWN rows (SAFETY.md §5)", () => {
  it("checking rows offer only Check now", async () => {
    await setup([], [{ clientOrderId: CID, state: "checking" }]);
    expect(screen.getByRole("button", { name: `Check now ${LABEL}` })).toBeEnabled();
    expect(screen.queryByRole("button", { name: `Dismiss ${LABEL}` })).not.toBeInTheDocument();
    expect(screen.queryByRole("button", { name: `Send again ${LABEL}` })).not.toBeInTheDocument();
  });

  it("Check now looks the order up by client ID and reports the result", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.checkUnknownOrder).mockResolvedValue({ found: false });
    await setup([], [{ clientOrderId: CID, state: "checking" }]);
    await user.click(screen.getByRole("button", { name: `Check now ${LABEL}` }));
    expect(ipc.checkUnknownOrder).toHaveBeenCalledWith(CID);
    expect(await screen.findByText("Not found at ClearStreet yet.")).toBeInTheDocument();
  });

  it("not-found rows add Dismiss and Send again…", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.dismissUnknownOrder).mockResolvedValue(undefined);
    await setup([], [{ clientOrderId: CID, state: "not_found" }]);
    expect(screen.getByText("UNKNOWN · NOT FOUND")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: `Dismiss ${LABEL}` }));
    expect(ipc.dismissUnknownOrder).toHaveBeenCalledWith(CID);
    await waitFor(() => expect(useAnnounceStore.getState().message).toBe("Dismissed."));
  });

  it("Send again… loads a new preview into Batch preview and sends nothing", async () => {
    const user = userEvent.setup();
    const fresh: PreviewResult = {
      token: "pv-new",
      expiresAt: new Date(Date.now() + 60_000).toISOString(),
      entries: [],
      readyCount: 1,
      rejectedCount: 0,
    };
    vi.mocked(ipc.resubmitUnknownOrder).mockResolvedValue(fresh);
    useTicketStore.getState().addToBatch({
      draft: {
        draftId: "keep",
        symbol: "AAPL",
        side: "BUY",
        quantity: "1",
        orderType: "MARKET",
        timeInForce: "DAY",
        strategy: "SOR",
        extendedHours: false,
        source: "ticket",
      },
      planned: [],
    });
    await setup([], [{ clientOrderId: CID, state: "not_found" }]);
    await user.click(screen.getByRole("button", { name: `Send again ${LABEL}` }));
    expect(ipc.resubmitUnknownOrder).toHaveBeenCalledWith(CID);
    expect(await screen.findByText(SEND_AGAIN_READY)).toBeInTheDocument();
    const st = useTicketStore.getState();
    expect(st.preview).toEqual(fresh);
    expect(st.previewStatus).toBe("fresh");
    expect(st.previewOrigin).toBe("resubmit");
    expect(st.batch).toHaveLength(1);
  });

  it("shows a blocked answer (e.g. found after all) without retrying", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.resubmitUnknownOrder).mockRejectedValue({
      kind: "blocked",
      message: "ClearStreet has this order after all. Nothing to send.",
    });
    await setup([], [{ clientOrderId: CID, state: "not_found" }]);
    await user.click(screen.getByRole("button", { name: `Send again ${LABEL}` }));
    expect(await screen.findByRole("alert")).toHaveTextContent("after all");
    expect(ipc.resubmitUnknownOrder).toHaveBeenCalledTimes(1);
    expect(useTicketStore.getState().preview).toBeNull();
  });
});
