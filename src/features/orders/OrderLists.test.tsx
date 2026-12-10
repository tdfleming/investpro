import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, getDefaultNormalizer, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { LiveRegion } from "../../components";
import { useAnnounceStore } from "../../lib/announce";
import { fillsTodayKey, openOrdersKey } from "../../lib/events";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { Execution, Order, OrderUpdate } from "../../lib/types";
import { useSessionStore } from "../shell/sessionStore";
import { CancelAllButton } from "./CancelAllButton";
import { EMPTY_FILLS_TEXT } from "./FillsTable";
import { EMPTY_OPEN_TEXT, UNKNOWN_FOOTNOTE } from "./OpenOrdersTable";
import { OrderLists } from "./OrderLists";
import { useOrderUpdates } from "./useOrderData";

type Listener = (event: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

// Read commands plus the kill switch's `cancelAllOrders` (Rust raises the native dialog).
// Anything else (a submit) would be undefined and throw if a component tried to call it.
vi.mock("../../lib/ipc", () => ({
  listOrders: vi.fn(),
  getExecutions: vi.fn(),
  cancelAllOrders: vi.fn(),
}));

const ACCOUNT = 19816;
const OSI = "TSLA  250117C00190000";
/** Exact text match: OSI symbols must keep both spaces (CLAUDE.md rule 6). */
const EXACT = { normalizer: getDefaultNormalizer({ collapseWhitespace: false }) };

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
    filled_quantity: "80",
    leaves_quantity: "120",
    limit_price: "48.00",
    strategy: { type: "SOR" },
    details: [],
    venue: "XNAS",
    created_at: "2026-12-07T14:30:00Z",
    updated_at: "2026-12-07T14:30:05Z",
    ...overrides,
  };
}

function fill(overrides: Partial<Execution> = {}): Execution {
  return {
    id: "e-1",
    order_id: "o-9",
    symbol: OSI,
    side: "SELL",
    quantity: "2",
    price: "1.2500",
    transaction_time: "2026-12-07T15:00:00Z",
    venue: "XCBO",
    ...overrides,
  };
}

function update(overrides: Partial<OrderUpdate> = {}): OrderUpdate {
  return {
    at: "2026-12-07T15:00:00Z",
    accountId: ACCOUNT,
    open: [],
    recentExecutions: [],
    unknown: [],
    ...overrides,
  };
}

function Harness() {
  useOrderUpdates();
  return (
    <>
      <CancelAllButton />
      <OrderLists />
      <LiveRegion />
    </>
  );
}

function renderLists(client: QueryClient = createQueryClient()) {
  render(
    <QueryClientProvider client={client}>
      <Harness />
    </QueryClientProvider>,
  );
  return client;
}

async function emit(payload: OrderUpdate) {
  await waitFor(() => expect(listeners.get("order-update")).toBeDefined());
  await act(async () => {
    listeners.get("order-update")?.({ payload });
    // The handler awaits cancelling any fallback fetch before writing the cache.
    await new Promise((r) => setTimeout(r, 0));
  });
}

beforeEach(() => {
  listeners.clear();
  vi.mocked(ipc.listOrders).mockReset();
  vi.mocked(ipc.getExecutions).mockReset();
  vi.mocked(ipc.cancelAllOrders).mockReset();
  vi.mocked(ipc.listOrders).mockResolvedValue({ items: [] });
  vi.mocked(ipc.getExecutions).mockResolvedValue({ items: [] });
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

describe("OrderLists", () => {
  it("shows tabs with count badges from order-update and renders the open table", async () => {
    renderLists();
    await emit(
      update({
        open: [order(), order({ id: "o-2", symbol: OSI, quantity: "2", filled_quantity: "0" })],
        recentExecutions: [fill()],
      }),
    );

    const tabs = screen.getAllByRole("tab");
    expect(tabs.map((t) => t.getAttribute("aria-label") ?? t.textContent)).toEqual([
      "Open · 2",
      "Fills today · 1",
      "All orders",
    ]);
    expect(screen.getByRole("tab", { name: "Open · 2" })).toHaveAttribute("aria-selected", "true");

    const table = screen.getByRole("table", { name: "Open orders" });
    const headers = within(table)
      .getAllByRole("columnheader")
      .map((h) => h.textContent);
    expect(headers).toEqual(["Status", "Order", "Filled", "TIF · Strategy", "Client ID"]);
    expect(within(table).getByText("BUY 200 AAPL LMT 48.00")).toBeInTheDocument();
    expect(within(table).getByText("80 / 200")).toBeInTheDocument();
    expect(within(table).getAllByText("DAY · SOR")).toHaveLength(2);
    expect(within(table).getAllByText("ip-0193…a7f2")).toHaveLength(2);

    // OSI symbol in mono with white-space: pre, spaces intact.
    const osi = within(table).getByText(`BUY 2 ${OSI} LMT 48.00`, EXACT);
    expect(osi.className).toContain("whitespace-pre");
    expect(osi.className).toContain("font-num");
  });

  it("switches tabs by click and arrow keys and shows fills today", async () => {
    const user = userEvent.setup();
    renderLists();
    await emit(update({ recentExecutions: [fill()] }));
    expect(screen.getByText(EMPTY_OPEN_TEXT)).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: /Fills today/ }));
    const table = screen.getByRole("table", { name: "Fills today" });
    const sym = within(table).getByText(OSI, EXACT);
    expect(sym.className).toContain("whitespace-pre");
    expect(within(table).getByText("SELL")).toBeInTheDocument();
    expect(within(table).getByText("1.25")).toBeInTheDocument();

    await user.keyboard("{ArrowRight}");
    expect(screen.getByRole("tab", { name: "All orders" })).toHaveAttribute(
      "aria-selected",
      "true",
    );
    expect(screen.getByRole("tab", { name: "All orders" })).toHaveFocus();
  });

  it("loads All orders with list_orders status all and pages with Load more", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.listOrders).mockImplementation((filter) => {
      if (filter.status === "all" && !filter.pageToken) {
        return Promise.resolve({ items: [order({ status: "FILLED" })], nextPageToken: "p2" });
      }
      if (filter.status === "all") {
        return Promise.resolve({ items: [order({ id: "o-3", status: "CANCELED" })] });
      }
      return Promise.resolve({ items: [] });
    });
    renderLists();
    await user.click(screen.getByRole("tab", { name: "All orders" }));
    const table = await screen.findByRole("table", { name: "All orders" });
    expect(within(table).getByText("FILLED")).toBeInTheDocument();
    expect(ipc.listOrders).toHaveBeenCalledWith({ status: "all", pageToken: undefined });

    await user.click(screen.getByRole("button", { name: "Load more" }));
    expect(await within(table).findByText("CANCELED")).toBeInTheDocument();
    expect(ipc.listOrders).toHaveBeenCalledWith({ status: "all", pageToken: "p2" });
    expect(screen.queryByRole("button", { name: "Load more" })).not.toBeInTheDocument();
  });

  it("falls back to list_orders open and executions before the first event", async () => {
    vi.mocked(ipc.listOrders).mockResolvedValue({ items: [order()] });
    vi.mocked(ipc.getExecutions).mockResolvedValue({ items: [] });
    renderLists();
    expect(await screen.findByText("BUY 200 AAPL LMT 48.00")).toBeInTheDocument();
    expect(ipc.listOrders).toHaveBeenCalledWith({ status: "open" });
  });

  it("keeps list_orders' local UNKNOWN rows out of the open list and Cancel all count", async () => {
    vi.mocked(ipc.listOrders).mockResolvedValue({
      items: [order({ id: "ip-u", client_order_id: "ip-u", status: "UNKNOWN" }), order()],
    });
    renderLists();
    expect(await screen.findByText("BUY 200 AAPL LMT 48.00")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Cancel all/ })).toHaveTextContent("Cancel all (1)");
    expect(screen.queryByText("UNKNOWN")).not.toBeInTheDocument();
  });

  it("shows list_orders' UNKNOWN rows in All orders", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.listOrders).mockImplementation((filter) =>
      Promise.resolve(
        filter.status === "all"
          ? { items: [order({ id: "ip-u", client_order_id: "ip-u", status: "UNKNOWN" })] }
          : { items: [] },
      ),
    );
    renderLists();
    await user.click(screen.getByRole("tab", { name: "All orders" }));
    const table = await screen.findByRole("table", { name: "All orders" });
    expect(within(table).getByText("UNKNOWN")).toBeInTheDocument();
  });

  it("shows UNKNOWN rows with the footnote, hides found ones, and keeps unknown statuses", async () => {
    renderLists();
    await emit(
      update({
        open: [order({ status: "OTHER" }), order({ id: "o-2", status: "PENDING_CANCEL" })],
        unknown: [
          { clientOrderId: "ip-0193ffff-0000-7000-beef", state: "checking" },
          { clientOrderId: "ip-found", state: "found" },
        ],
      }),
    );
    const table = screen.getByRole("table", { name: "Open orders" });
    expect(within(table).getByText("UNKNOWN · CHECKING")).toBeInTheDocument();
    expect(within(table).queryByText("ip-found")).not.toBeInTheDocument();
    expect(within(table).getByText("OTHER")).toBeInTheDocument();
    expect(within(table).getByText("PENDING_CANCEL")).toBeInTheDocument();
    expect(screen.getByText(UNKNOWN_FOOTNOTE)).toBeInTheDocument();
    expect(screen.getByRole("tab", { name: "Open · 3" })).toBeInTheDocument();
  });

  it("renders the ACTIONS slot only when a renderer is given", async () => {
    const client = createQueryClient();
    client.setQueryData(openOrdersKey(ACCOUNT), [order()]);
    client.setQueryData(fillsTodayKey(ACCOUNT), []);
    render(
      <QueryClientProvider client={client}>
        <OrderLists actions={(o) => <span>slot {o.id}</span>} />
      </QueryClientProvider>,
    );
    expect(screen.getByRole("columnheader", { name: "Actions" })).toBeInTheDocument();
    expect(screen.getByText("slot o-1")).toBeInTheDocument();
  });

  it("shows the empty fills state and an error state with Retry", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.listOrders).mockRejectedValueOnce({
      kind: "network",
      message: "Couldn't reach ClearStreet.",
      requestId: "req-1",
    });
    renderLists();
    expect(await screen.findByText("Couldn't reach ClearStreet.")).toBeInTheDocument();
    expect(screen.getByText("req-1")).toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Retry" }));
    expect(await screen.findByText(EMPTY_OPEN_TEXT)).toBeInTheDocument();

    await user.click(screen.getByRole("tab", { name: /Fills today/ }));
    expect(await screen.findByText(EMPTY_FILLS_TEXT)).toBeInTheDocument();
  });
});

describe("status announcements", () => {
  it("announces status changes in the polite live region, not the first load", async () => {
    vi.mocked(ipc.listOrders).mockResolvedValue({ items: [order()] });
    renderLists();
    const region = screen.getByRole("status");
    expect(region).toHaveAttribute("aria-live", "polite");

    await emit(update({ open: [order()] }));
    expect(region.textContent).toBe("");

    await emit(update({ open: [order({ status: "PARTIALLY_FILLED" })] }));
    expect(region.textContent).toBe("BUY 200 AAPL LMT 48.00: now partially filled.");

    await emit(update({ open: [] }));
    expect(region.textContent).toBe("BUY 200 AAPL LMT 48.00: no longer open.");
  });

  it("keeps accounts apart", async () => {
    vi.mocked(ipc.listOrders).mockResolvedValue({ items: [order()] });
    const client = renderLists();
    await emit(update({ open: [order()] }));
    await emit(update({ accountId: 22070, open: [order({ id: "x", account_id: 22070 })] }));
    expect(screen.getByRole("status").textContent).toBe("");
    expect(client.getQueryData<Order[]>(openOrdersKey(22070))).toHaveLength(1);
    expect(client.getQueryData<Order[]>(openOrdersKey(ACCOUNT))).toHaveLength(1);
  });
});

describe("CancelAllButton", () => {
  it("shows the open count and is disabled with nothing open", async () => {
    const user = userEvent.setup();
    renderLists();
    const button = screen.getByRole("button", { name: /Cancel all/ });
    expect(button).toHaveTextContent("Cancel all (0)");
    expect(button).toBeDisabled();
    expect(button).toHaveAttribute("aria-disabled", "true");
    expect(button).toHaveAttribute("title", "No open orders");
    await user.click(button);
    expect(ipc.cancelAllOrders).not.toHaveBeenCalled();
  });

  it("is enabled with open orders and only calls cancel_all_orders (Rust raises the dialog)", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.cancelAllOrders).mockResolvedValue({ requested: 2 });
    renderLists();
    await emit(update({ open: [order(), order({ id: "o-2" })] }));
    const button = screen.getByRole("button", { name: /Cancel all/ });
    expect(button).toHaveTextContent("Cancel all (2)");
    expect(button).toBeEnabled();
    expect(button).not.toHaveAttribute("aria-disabled");
    await user.click(button);
    expect(ipc.cancelAllOrders).toHaveBeenCalledTimes(1);
    expect(ipc.cancelAllOrders).toHaveBeenCalledWith();
    await waitFor(() =>
      expect(useAnnounceStore.getState().message).toBe(
        "Cancel requested for 2 order(s). Watch the order list for the final status.",
      ),
    );
  });

  it("says nothing when the native dialog's safe button is pressed", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.cancelAllOrders).mockRejectedValue({
      kind: "cancelled_by_user",
      message: "Cancelled. Nothing was sent.",
    });
    renderLists();
    await emit(update({ open: [order()] }));
    await user.click(screen.getByRole("button", { name: /Cancel all/ }));
    await waitFor(() => expect(ipc.cancelAllOrders).toHaveBeenCalledTimes(1));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
  });

  it("shows an unknown outcome and never retries", async () => {
    const user = userEvent.setup();
    const message =
      "ClearStreet didn't confirm the cancel. 1 order(s) still show as open. Nothing was retried. Check the order list for the final status.";
    vi.mocked(ipc.cancelAllOrders).mockRejectedValue({
      kind: "outcome_unknown",
      message,
      requestId: "rid-7",
    });
    renderLists();
    await emit(update({ open: [order()] }));
    await user.click(screen.getByRole("button", { name: /Cancel all/ }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(message);
    expect(alert).toHaveTextContent("rid-7");
    // Amber, not red: an unknown outcome isn't a failure (UI_SPEC §1 colour rules).
    expect(alert).toHaveAttribute("data-tone", "live");
    expect(ipc.cancelAllOrders).toHaveBeenCalledTimes(1);
    await user.click(within(alert).getByRole("button", { name: "Dismiss" }));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(ipc.cancelAllOrders).toHaveBeenCalledTimes(1);
  });
});
