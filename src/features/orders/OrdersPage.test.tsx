import { QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { snapshotKey } from "../../lib/events";
import { createQueryClient } from "../../lib/queryClient";
import type {
  Instrument,
  MarketDataSnapshot,
  OrderDraft,
  PreviewResult,
  Settings,
  ShortAnalysis,
  ValidationResult,
} from "../../lib/types";
import { settingsKey } from "../../lib/settings";
import { useSessionStore } from "../shell/sessionStore";
import { OrdersPage } from "./OrdersPage";
import { MSG } from "./schema";
import { PREVIEW_NOTE, VALIDATE_DEBOUNCE_MS } from "./Ticket";
import { useTicketStore } from "./useTicketStore";
import { unnamedControls } from "../../test/a11y";

const SETTINGS: Settings = {
  density: "compact",
  defaultOrderType: "LIMIT",
  defaultTif: "DAY",
  notificationsAlerts: true,
  notificationsExpiry: true,
  trayMode: false,
  omniDockWidth: 460,
  safetyTourSeen: true,
};

type Listener = (e: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

vi.mock("../../lib/ipc", () => ({
  validateOrder: vi.fn(),
  previewBatch: vi.fn(),
  submitBatch: vi.fn(),
  getBalances: vi.fn(),
  getInstrument: vi.fn(),
  getLiveTrading: vi.fn(),
  searchInstruments: vi.fn(() => Promise.resolve([])),
  setQuoteSubscriptions: vi.fn(() => Promise.resolve()),
  listOptionInstructions: vi.fn(() => Promise.resolve({ remote: [], localRejected: [] })),
  getSettings: vi.fn(),
}));

const validateOrder = vi.mocked(ipc.validateOrder);
const previewBatch = vi.mocked(ipc.previewBatch);
const submitBatch = vi.mocked(ipc.submitBatch);

const XLE_ID = "6b1f1e8c-0000-4000-8000-000000000001";
const OSI = "TSLA  250117C00190000";

function instrument(over: Partial<Instrument> = {}): Instrument {
  return {
    id: XLE_ID,
    symbol: "XLE",
    name: "Energy Select Sector SPDR",
    instrument_type: "COMMON_STOCK",
    venue: "ARCX",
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
    shortable_attribute: "EASY_TO_BORROW",
    tick_rules: [],
    ...over,
  };
}

function summaryOf(d: OrderDraft): string {
  return `${d.side} ${d.quantity} ${d.symbol} LMT ${d.limitPrice ?? ""} DAY · CLOSE`;
}

function okResult(d: OrderDraft, short: ShortAnalysis | null = null): ValidationResult {
  return {
    ok: true,
    fieldErrors: {},
    planned: [
      {
        draftId: d.draftId,
        clientOrderId: `ip-${d.draftId}`,
        side: d.side,
        quantity: d.quantity,
        positionIntent: "CLOSE",
        summary: summaryOf(d),
      },
    ],
    short,
  };
}

function previewFor(drafts: OrderDraft[]): PreviewResult {
  return {
    token: "tok-1",
    expiresAt: new Date(Date.now() + 60_000).toISOString(),
    readyCount: drafts.length,
    rejectedCount: 0,
    entries: drafts.map((d, i) => ({
      clientOrderId: `ip-${i}`,
      draftId: d.draftId,
      ok: true as const,
      summary: summaryOf(d),
      netAmount: "894.00",
      grossAmount: "894.00",
      buyingPowerAfter: "9000.00",
      buyingPowerChange: "-894.00",
      equityAfter: "10000.00",
      errors: [],
    })),
  };
}

function renderPage(
  prefill?: Parameters<ReturnType<typeof useTicketStore.getState>["openTicket"]>[0],
) {
  const client = createQueryClient();
  if (prefill) useTicketStore.getState().openTicket(prefill);
  const utils = render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <OrdersPage />
      </MemoryRouter>
    </QueryClientProvider>,
  );
  return { client, ...utils };
}

const ticket = () => screen.getByRole("form", { name: "Order ticket" });
const field = (label: string) => within(ticket()).queryByLabelText(label);

async function selectOption(label: string, optionLabel: string) {
  const select = within(ticket()).getByLabelText(label) as HTMLSelectElement;
  await userEvent.selectOptions(select, within(select).getByRole("option", { name: optionLabel }));
}

beforeEach(() => {
  vi.clearAllMocks();
  listeners.clear();
  useTicketStore.getState().reset();
  useSessionStore.getState().setSession({
    state: "connected",
    host: "localhost:4011",
    build: "mock",
    accountIds: [19816],
    selectedAccountId: 19816,
  });
  vi.mocked(ipc.getLiveTrading).mockResolvedValue(false);
  vi.mocked(ipc.getBalances).mockResolvedValue({
    buying_power: "10000.00",
  } as Awaited<ReturnType<typeof ipc.getBalances>>);
  vi.mocked(ipc.getInstrument).mockResolvedValue(instrument());
  vi.mocked(ipc.getSettings).mockResolvedValue(SETTINGS);
  validateOrder.mockImplementation((d) => Promise.resolve(okResult(d)));
  previewBatch.mockImplementation((drafts) => Promise.resolve(previewFor(drafts)));
});

describe("Order ticket fields (UI_SPEC §5.4)", () => {
  it("shows the fields in order with spec defaults", () => {
    renderPage();
    expect(screen.getByRole("heading", { level: 1, name: "Orders" })).toBeInTheDocument();
    expect(screen.getByTestId("batch-count")).toHaveTextContent("Batch: 0 of 50");
    expect(within(ticket()).getByRole("button", { name: "Buy" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect((field("Order type") as HTMLSelectElement).value).toBe("LIMIT");
    expect((field("Time in force") as HTMLSelectElement).value).toBe("DAY");
    expect((field("Strategy") as HTMLSelectElement).value).toBe("SOR");
    expect(field("Limit price")).toBeInTheDocument();
    expect(field("Stop price")).toBeNull();
    expect(screen.getByText(PREVIEW_NOTE)).toBeInTheDocument();
    expect(
      screen.getByText(
        "Assumes a full fill at the limit price. Not a guarantee of fill or final cost.",
      ),
    ).toBeInTheDocument();
    // P7-05: every control on the populated screen has an accessible name.
    expect(unnamedControls()).toEqual([]);
  });

  it.each([
    ["Limit", ["Limit price"], ["Stop price", "Trailing offset", "Limit offset"]],
    ["Market", [], ["Limit price", "Stop price", "Trailing offset", "Limit offset"]],
    ["Stop", ["Stop price"], ["Limit price", "Trailing offset", "Limit offset"]],
    ["Stop limit", ["Limit price", "Stop price"], ["Trailing offset", "Limit offset"]],
    ["Trailing stop", ["Trailing offset"], ["Limit price", "Stop price", "Limit offset"]],
    ["Trailing stop limit", ["Trailing offset", "Limit offset"], ["Limit price", "Stop price"]],
  ])("%s shows exactly its conditional fields", async (type, shown, hidden) => {
    renderPage();
    await selectOption("Order type", type);
    for (const l of shown) expect(field(l)).toBeInTheDocument();
    for (const l of hidden) expect(field(l)).toBeNull();
    const trailing = within(ticket()).queryByRole("group", { name: "Trailing offset type" });
    expect(trailing !== null).toBe(type.startsWith("Trailing"));
  });

  it("market orders use the current-price note", async () => {
    renderPage();
    await selectOption("Order type", "Market");
    expect(
      screen.getByText(
        "Assumes a full fill at the current price. Not a guarantee of fill or final cost.",
      ),
    ).toBeInTheDocument();
  });

  it("Good till date shows a date/time picker sent as UTC", async () => {
    renderPage();
    expect(field("Good till")).toBeNull();
    await selectOption("Time in force", "Good till date");
    const input = field("Good till") as HTMLInputElement;
    expect(input).toHaveAttribute("type", "datetime-local");
  });

  it("DMA shows a Destination field; VWAP/TWAP show optional times", async () => {
    renderPage();
    await selectOption("Strategy", "DMA");
    expect(field("Destination")).toBeRequired();
    expect(field("Start time (optional)")).toBeNull();
    await selectOption("Strategy", "VWAP");
    expect(field("Destination")).toBeNull();
    expect(field("Start time (optional)")).toHaveAttribute("type", "time");
    expect(field("End time (optional)")).toHaveAttribute("type", "time");
  });

  it("disables (not hides) strategies invalid for the type, with a tooltip", async () => {
    renderPage();
    await selectOption("Order type", "Stop");
    const strategy = field("Strategy") as HTMLSelectElement;
    const opt = (name: string) => within(strategy).getByRole("option", { name });
    expect(opt("SOR (smart routing)")).toBeEnabled();
    expect(opt("VWAP")).toBeDisabled();
    expect(opt("VWAP")).toHaveAttribute("title", MSG.vwapTwapType);
    expect(opt("TWAP")).toBeDisabled();
    expect(opt("DMA")).toBeDisabled();
    expect(opt("DMA")).toHaveAttribute("title", MSG.dmaType);
  });

  it("disables algos for non-Day TIFs, and non-Day TIFs for algos", async () => {
    renderPage();
    await selectOption("Time in force", "Good till cancel");
    const strategy = field("Strategy") as HTMLSelectElement;
    expect(within(strategy).getByRole("option", { name: "DMA" })).toHaveAttribute(
      "title",
      MSG.strategyDay,
    );
    await selectOption("Time in force", "Day");
    await selectOption("Strategy", "TWAP");
    const tif = field("Time in force") as HTMLSelectElement;
    expect(within(tif).getByRole("option", { name: "Fill or kill" })).toBeDisabled();
  });

  it("Extended hours is disabled for VWAP/TWAP/DMA", async () => {
    renderPage();
    const ext = within(ticket()).getByLabelText("Extended hours");
    expect(ext).toBeEnabled();
    await selectOption("Strategy", "DMA");
    expect(within(ticket()).getByLabelText("Extended hours")).toBeDisabled();
  });

  it("options: whole contracts only and the OSI symbol is shown exactly", async () => {
    vi.mocked(ipc.getInstrument).mockResolvedValue(
      instrument({ id: "opt-1", symbol: OSI, instrument_type: "OPTION" }),
    );
    renderPage({ symbol: OSI, instrumentId: "opt-1", side: "BUY", limitPrice: "1.25" });
    const sym = await screen.findByTestId("ticket-symbol");
    expect(sym.textContent).toBe(OSI);
    expect(sym).toHaveClass("whitespace-pre");
    expect(sym).toHaveClass("font-num");
    await waitFor(() => expect(screen.getByText("Whole contracts.")).toBeInTheDocument());
    const qty = field("Quantity") as HTMLInputElement;
    await userEvent.type(qty, "1.5");
    expect(qty.value).toBe("15"); // "." refused for options
    // Exact symbol reaches Rust untouched.
    await waitFor(() => expect(validateOrder).toHaveBeenCalled());
    expect(validateOrder.mock.lastCall?.[0].symbol).toBe(OSI);
  });
});

describe("Rust validation (validate_order)", () => {
  it("is called debounced and its errors win over zod", async () => {
    const rustSays: ValidationResult = {
      ok: false,
      fieldErrors: { quantity: "XLE can't be traded in fractional shares." },
      planned: [],
      short: null,
    };
    validateOrder.mockResolvedValue(rustSays);
    renderPage({ symbol: "XLE", instrumentId: XLE_ID, instrument: instrument(), side: "BUY" });
    await screen.findByTestId("ticket-symbol");
    const qty = field("Quantity") as HTMLInputElement;
    await userEvent.type(qty, "12");
    // Debounced: one call after typing settles, not one per keystroke.
    await waitFor(() => expect(validateOrder).toHaveBeenCalled(), {
      timeout: VALIDATE_DEBOUNCE_MS * 4,
    });
    expect(validateOrder.mock.calls.filter((c) => c[0].quantity === "1")).toHaveLength(0);
    expect(validateOrder.mock.lastCall?.[0].quantity).toBe("12");
    expect(
      await screen.findByText("XLE can't be traded in fractional shares."),
    ).toBeInTheDocument();
  });

  it("shows zod feedback before Rust answers", async () => {
    validateOrder.mockReturnValue(new Promise(() => {}));
    renderPage({ symbol: "XLE", instrumentId: XLE_ID, instrument: instrument() });
    await screen.findByTestId("ticket-symbol");
    await userEvent.type(field("Limit price") as HTMLInputElement, "1.23456");
    expect(screen.getByText(MSG.decimals)).toBeInTheDocument();
  });

  it("a blocked short shows the red callout and disables Preview and Add", async () => {
    const blocked: ShortAnalysis = {
      heldLong: "0",
      openSellQty: "0",
      shortQty: "10",
      closeQty: "0",
      allowed: false,
      blockReason: "hard_to_borrow",
      shortableAttribute: "HARD_TO_BORROW",
      rule201: null,
    };
    validateOrder.mockImplementation((d) =>
      Promise.resolve({ ...okResult(d, blocked), ok: false, planned: [] }),
    );
    renderPage({ symbol: "XLE", instrumentId: XLE_ID, instrument: instrument(), side: "SELL" });
    await screen.findByTestId("ticket-symbol");
    await userEvent.type(field("Quantity") as HTMLInputElement, "10");
    const alert = await screen.findByText(/hard to borrow/);
    expect(alert.closest("[role=alert]")).toHaveTextContent(
      "Can't short XLE: it's hard to borrow (locates aren't supported).",
    );
    expect(screen.getByRole("button", { name: "Preview batch" })).toBeDisabled();
    expect(screen.getByRole("button", { name: "Add to batch" })).toBeDisabled();
  });
});

describe("quote strip", () => {
  it("Bid prefills Sell at the bid; Ask prefills Buy at the ask", async () => {
    const { client } = renderPage({
      symbol: "XLE",
      instrumentId: XLE_ID,
      instrument: instrument(),
    });
    const snap: MarketDataSnapshot = {
      instrument_id: XLE_ID,
      symbol: "XLE",
      session: { ohlv_applicable: true },
      last_quote: { bid: "89.11", bid_size: 300, ask: "89.13", ask_size: 500 },
      last_trade: { price: "89.12", size: 100 },
      short_sale_restricted: false,
    };
    act(() => {
      client.setQueryData(snapshotKey(XLE_ID), snap);
    });
    const strip = await screen.findByTestId("quote-strip");
    expect(strip).toHaveTextContent("Bid 89.11 × 300");
    expect(strip).toHaveTextContent("Ask 89.13 × 500");

    await userEvent.click(within(strip).getByRole("button", { name: "Sell at bid 89.11" }));
    expect(within(ticket()).getByRole("button", { name: "Sell" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect((field("Limit price") as HTMLInputElement).value).toBe("89.11");

    await selectOption("Order type", "Market");
    await userEvent.click(within(strip).getByRole("button", { name: "Buy at ask 89.13" }));
    expect(within(ticket()).getByRole("button", { name: "Buy" })).toHaveAttribute(
      "aria-pressed",
      "true",
    );
    expect((field("Order type") as HTMLSelectElement).value).toBe("LIMIT");
    expect((field("Limit price") as HTMLInputElement).value).toBe("89.13");
  });
});

describe("keyboard (P7-05)", () => {
  it("a prefill from another screen (focus lost) puts focus on Quantity", async () => {
    (document.activeElement as HTMLElement | null)?.blur();
    renderPage({ symbol: "XLE", instrumentId: XLE_ID, instrument: instrument(), side: "SELL" });
    await waitFor(() => expect(field("Quantity")).toHaveFocus());
    expect(previewBatch).not.toHaveBeenCalled();
  });

  it("without a prefill, nothing takes focus", () => {
    (document.activeElement as HTMLElement | null)?.blur();
    renderPage();
    expect(document.body).toHaveFocus();
  });

  it("⌘Enter previews; plain Enter in a field neither previews nor submits", async () => {
    const user = userEvent.setup();
    renderPage({ symbol: "XLE", instrumentId: XLE_ID, instrument: instrument() });
    const qty = field("Quantity") as HTMLInputElement;
    await user.click(qty);
    await user.type(qty, "10");
    await user.type(field("Limit price") as HTMLInputElement, "89.10{Enter}");
    expect(previewBatch).not.toHaveBeenCalled();
    await user.keyboard("{Meta>}{Enter}{/Meta}");
    await waitFor(() => expect(previewBatch).toHaveBeenCalledTimes(1));
  });
});

describe("Add to batch → Preview → Submit", () => {
  async function fillXle(qty: string, price: string) {
    await userEvent.type(field("Quantity") as HTMLInputElement, qty);
    await userEvent.type(field("Limit price") as HTMLInputElement, price);
  }

  it("adds valid drafts, previews them, and only passes the token to submit", async () => {
    vi.mocked(ipc.getLiveTrading).mockResolvedValue(true);
    submitBatch.mockResolvedValue({
      accepted: [{ clientOrderId: "ip-0", orderId: "o1", status: "NEW" }],
      rejected: [],
      unknown: [],
    });
    renderPage({ symbol: "XLE", instrumentId: XLE_ID, instrument: instrument(), side: "SELL" });
    await screen.findByTestId("ticket-symbol");

    // Invalid first: errors appear, nothing added.
    await userEvent.click(screen.getByRole("button", { name: "Add to batch" }));
    expect(await screen.findByText(MSG.quantity)).toBeInTheDocument();
    expect(useTicketStore.getState().batch).toHaveLength(0);

    await fillXle("40", "89.40");
    await userEvent.click(screen.getByRole("button", { name: "Add to batch" }));
    await waitFor(() => expect(useTicketStore.getState().batch).toHaveLength(1));
    expect(screen.getByTestId("batch-count")).toHaveTextContent("Batch: 1 of 50");
    expect(screen.getByTestId("batch-row")).toHaveTextContent("SELL 40 XLE LMT 89.40 DAY · CLOSE");
    // Ticket cleared for the next order, symbol kept.
    expect((field("Quantity") as HTMLInputElement).value).toBe("");
    expect(screen.getByTestId("ticket-symbol")).toHaveTextContent("XLE");

    // ⌘Enter previews.
    (field("Quantity") as HTMLInputElement).focus();
    await userEvent.keyboard("{Meta>}{Enter}{/Meta}");
    await waitFor(() => expect(previewBatch).toHaveBeenCalledTimes(1));
    expect(previewBatch.mock.calls[0][0]).toHaveLength(1);
    expect(previewBatch.mock.calls[0][0][0]).toMatchObject({
      symbol: "XLE",
      side: "SELL",
      quantity: "40",
      limitPrice: "89.40",
    });
    expect(
      await screen.findByRole("heading", { name: "Batch preview · 1 ready, 0 rejected" }),
    ).toBeInTheDocument();

    const submit = await screen.findByRole("button", { name: "Submit 1 order…" });
    await waitFor(() => expect(submit).toBeEnabled());
    await userEvent.click(submit);
    await waitFor(() => expect(submitBatch).toHaveBeenCalledWith("tok-1"));
    expect(await screen.findByText("Sent 1 order(s) to ClearStreet.")).toBeInTheDocument();
    expect(useTicketStore.getState().batch).toHaveLength(0);
  });

  it("Preview batch includes a valid ticket draft", async () => {
    renderPage({ symbol: "XLE", instrumentId: XLE_ID, instrument: instrument() });
    await screen.findByTestId("ticket-symbol");
    const preview = screen.getByRole("button", { name: "Preview batch" });
    expect(preview).toBeDisabled(); // nothing to preview yet
    await fillXle("5", "90");
    await userEvent.click(preview);
    await waitFor(() => expect(previewBatch).toHaveBeenCalledTimes(1));
    expect(previewBatch.mock.calls[0][0][0]).toMatchObject({ quantity: "5", limitPrice: "90" });
    // Unused fields are stripped before Rust sees the draft (V-9).
    expect(previewBatch.mock.calls[0][0][0]).not.toHaveProperty("stopPrice");
  });

  it("shows preview_batch field errors next to the offending batch row", async () => {
    renderPage({ symbol: "XLE", instrumentId: XLE_ID, instrument: instrument() });
    await screen.findByTestId("ticket-symbol");
    await fillXle("5", "90");
    await userEvent.click(screen.getByRole("button", { name: "Add to batch" }));
    await waitFor(() => expect(useTicketStore.getState().batch).toHaveLength(1));
    const draftId = useTicketStore.getState().batch[0]?.draft.draftId ?? "";
    previewBatch.mockRejectedValueOnce({
      kind: "validation",
      message: "Some orders need attention.",
      details: { [`${draftId}.limitPrice`]: "Too many decimal places." },
    });
    await userEvent.click(screen.getByRole("button", { name: "Preview batch" }));
    expect(await screen.findByText("Some orders need attention.")).toBeInTheDocument();
    const row = screen.getByTestId("batch-row");
    expect(within(row).getByTestId("batch-row-error")).toHaveTextContent(
      "Limit price: Too many decimal places.",
    );
    // Removing the row clears its errors with it.
    await userEvent.click(within(row).getByRole("button", { name: /^Remove/ }));
    expect(screen.queryByTestId("batch-row-error")).not.toBeInTheDocument();
  });

  it("a preview that returns after the batch changed is discarded", async () => {
    vi.mocked(ipc.getLiveTrading).mockResolvedValue(true);
    let answer: (r: PreviewResult) => void = () => {};
    let previewed: OrderDraft[] = [];
    previewBatch.mockImplementation((drafts) => {
      previewed = drafts;
      return new Promise<PreviewResult>((resolve) => {
        answer = resolve;
      });
    });
    renderPage({ symbol: "XLE", instrumentId: XLE_ID, instrument: instrument() });
    await screen.findByTestId("ticket-symbol");
    await fillXle("5", "90");
    await userEvent.click(screen.getByRole("button", { name: "Preview batch" }));
    await waitFor(() => expect(previewBatch).toHaveBeenCalledTimes(1));
    // The batch changes while Rust is still previewing.
    act(() => {
      useTicketStore.getState().removeFromBatch(previewed[0].draftId);
    });
    await act(async () => {
      answer(previewFor(previewed));
      await Promise.resolve();
    });
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Preview batch" })).toBeInTheDocument(),
    );
    expect(useTicketStore.getState().previewStatus).not.toBe("fresh");
    expect(useTicketStore.getState().preview).toBeNull();
    expect(screen.queryByRole("button", { name: /Submit 1 order/ })).not.toBeInTheDocument();
  });

  it("editing the ticket after a preview expires it", async () => {
    vi.mocked(ipc.getLiveTrading).mockResolvedValue(true);
    renderPage({ symbol: "XLE", instrumentId: XLE_ID, instrument: instrument() });
    await screen.findByTestId("ticket-symbol");
    await fillXle("5", "90");
    await userEvent.click(screen.getByRole("button", { name: "Preview batch" }));
    const submit = await screen.findByRole("button", { name: "Submit 1 order…" });
    await waitFor(() => expect(submit).toBeEnabled());
    await userEvent.type(field("Quantity") as HTMLInputElement, "1");
    expect(submit).toBeDisabled();
    expect(screen.getByText("Preview expired. Preview again.")).toBeInTheDocument();
  });
});

describe("Settings → Trading defaults (P8-03)", () => {
  function renderWith(client = createQueryClient()) {
    render(
      <QueryClientProvider client={client}>
        <MemoryRouter>
          <OrdersPage />
        </MemoryRouter>
      </QueryClientProvider>,
    );
  }

  it("a new ticket starts with the saved default order type and TIF", () => {
    const client = createQueryClient();
    client.setQueryData(settingsKey, {
      ...SETTINGS,
      defaultOrderType: "MARKET",
      defaultTif: "GOOD_TILL_CANCEL",
    });
    renderWith(client);
    expect((field("Order type") as HTMLSelectElement).value).toBe("MARKET");
    expect((field("Time in force") as HTMLSelectElement).value).toBe("GOOD_TILL_CANCEL");
    expect(field("Limit price")).toBeNull();
  });

  it("defaults that load late apply to fields the user hasn't changed", async () => {
    let resolve: (s: Settings) => void = () => {};
    vi.mocked(ipc.getSettings).mockReturnValue(new Promise((r) => (resolve = r)));
    renderWith();
    expect((field("Order type") as HTMLSelectElement).value).toBe("LIMIT");
    await selectOption("Time in force", "Fill or kill");
    await act(async () => {
      resolve({ ...SETTINGS, defaultOrderType: "STOP", defaultTif: "GOOD_TILL_CANCEL" });
    });
    await waitFor(() => expect((field("Order type") as HTMLSelectElement).value).toBe("STOP"));
    expect((field("Time in force") as HTMLSelectElement).value).toBe("FILL_OR_KILL");
  });

  it("late defaults never override a prefill or strip its limit price", async () => {
    let resolve: (s: Settings) => void = () => {};
    vi.mocked(ipc.getSettings).mockReturnValue(new Promise((r) => (resolve = r)));
    useTicketStore
      .getState()
      .openTicket({ symbol: "XLE", instrumentId: XLE_ID, limitPrice: "89.40" });
    renderWith();
    await waitFor(() =>
      expect((field("Limit price") as HTMLInputElement | null)?.value).toBe("89.40"),
    );
    await act(async () => {
      resolve({ ...SETTINGS, defaultOrderType: "MARKET", defaultTif: "GOOD_TILL_CANCEL" });
    });
    await act(async () => {});
    expect((field("Order type") as HTMLSelectElement).value).toBe("LIMIT");
    expect((field("Limit price") as HTMLInputElement).value).toBe("89.40");
  });

  it("late defaults keep Limit while a typed limit price is on screen", async () => {
    let resolve: (s: Settings) => void = () => {};
    vi.mocked(ipc.getSettings).mockReturnValue(new Promise((r) => (resolve = r)));
    renderWith();
    await userEvent.type(field("Limit price") as HTMLInputElement, "90");
    await act(async () => {
      resolve({ ...SETTINGS, defaultOrderType: "MARKET", defaultTif: "GOOD_TILL_CANCEL" });
    });
    // TIF was untouched, so the saved default applies once settings arrive.
    await waitFor(() =>
      expect((field("Time in force") as HTMLSelectElement).value).toBe("GOOD_TILL_CANCEL"),
    );
    expect((field("Order type") as HTMLSelectElement).value).toBe("LIMIT");
    expect((field("Limit price") as HTMLInputElement).value).toBe("90");
  });

  it("a prefilled price keeps Limit when the default type has no limit price", () => {
    const client = createQueryClient();
    client.setQueryData(settingsKey, { ...SETTINGS, defaultOrderType: "MARKET" });
    useTicketStore
      .getState()
      .openTicket({ symbol: "XLE", instrumentId: XLE_ID, limitPrice: "89.40" });
    renderWith(client);
    expect((field("Order type") as HTMLSelectElement).value).toBe("LIMIT");
    expect((field("Limit price") as HTMLInputElement).value).toBe("89.40");
  });
});
