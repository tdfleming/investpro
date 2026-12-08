import { act, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import type { AppError, OrderDraft, PreviewResult } from "../../lib/types";
import {
  BatchPreview,
  BATCH_CLEARED,
  LIVE_OFF_TOOLTIP,
  msUntilExpiry,
  PREVIEW_EXPIRED,
} from "./BatchPreview";
import { useTicketStore } from "./useTicketStore";

type Listener = (e: { payload: unknown }) => void;
const listeners = new Map<string, Listener>();

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    return Promise.resolve(() => listeners.delete(event));
  }),
}));

vi.mock("../../lib/ipc", () => ({
  getLiveTrading: vi.fn(),
  submitBatch: vi.fn(),
}));

const getLive = vi.mocked(ipc.getLiveTrading);
const submitBatch = vi.mocked(ipc.submitBatch);

const OSI = "TSLA  250117C00190000";

function draft(id: string, symbol = "XLE"): OrderDraft {
  return {
    draftId: id,
    symbol,
    side: "SELL",
    quantity: "40",
    orderType: "LIMIT",
    limitPrice: "89.40",
    timeInForce: "DAY",
    strategy: "SOR",
    extendedHours: false,
    source: "ticket",
  };
}

function preview(over: Partial<PreviewResult> = {}): PreviewResult {
  return {
    token: "tok-1",
    expiresAt: new Date(Date.now() + 60_000).toISOString(),
    readyCount: 1,
    rejectedCount: 1,
    entries: [
      {
        clientOrderId: "ip-a",
        draftId: "a",
        ok: true,
        summary: "SELL 40 XLE LMT 89.40 DAY · CLOSE",
        netAmount: "3576.00",
        grossAmount: "3576.00",
        buyingPowerAfter: "152400.12",
        buyingPowerChange: "3576.00",
        equityAfter: "150000.00",
        errors: [],
      },
      {
        clientOrderId: "ip-b",
        draftId: "b",
        ok: false,
        summary: `BUY 1 ${OSI} LMT 1.25 DAY · OPEN`,
        errorType: "BUYING_POWER",
        errorMessage: "Not enough buying power",
      },
    ],
    ...over,
  };
}

function seed(p: PreviewResult = preview()) {
  const s = useTicketStore.getState();
  s.addToBatch({ draft: draft("a"), planned: [] });
  s.addToBatch({ draft: draft("b", OSI), planned: [] });
  s.setPreview(p);
}

async function renderCard(live = false) {
  getLive.mockResolvedValue(live);
  render(<BatchPreview />);
  await waitFor(() => expect(getLive).toHaveBeenCalled());
  await waitFor(() => expect(listeners.has("live-trading-changed")).toBe(true));
}

const submitButton = () => screen.getByRole("button", { name: /^Submit \d+ orders?…$/ });

function emit(event: string, payload: unknown) {
  act(() => listeners.get(event)?.({ payload }));
}

beforeEach(() => {
  vi.clearAllMocks();
  listeners.clear();
  useTicketStore.getState().reset();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("BatchPreview (UI_SPEC §5.4)", () => {
  it("empty state when nothing is batched", async () => {
    await renderCard();
    expect(screen.getByText("Add orders to the batch, then preview them.")).toBeInTheDocument();
  });

  it("lists batched drafts with Remove before preview", async () => {
    useTicketStore.getState().addToBatch({
      draft: draft("a"),
      planned: [
        {
          draftId: "a",
          clientOrderId: "ip-1",
          side: "SELL",
          quantity: "40",
          positionIntent: "CLOSE",
          summary: "SELL 40 XLE LMT 89.40 DAY · CLOSE",
        },
      ],
    });
    await renderCard();
    await userEvent.click(
      screen.getByRole("button", { name: "Remove SELL 40 XLE LMT 89.40 DAY · CLOSE from batch" }),
    );
    expect(useTicketStore.getState().batch).toHaveLength(0);
  });

  it("header, READY / REJECTED rows and notes", async () => {
    seed();
    await renderCard(true);
    expect(
      screen.getByRole("heading", { name: "Batch preview · 1 ready, 1 rejected" }),
    ).toBeInTheDocument();
    const rows = screen.getAllByTestId("preview-row");
    expect(rows[0]).toHaveTextContent("READY");
    expect(rows[0]).toHaveTextContent("SELL 40 XLE LMT 89.40 DAY · CLOSE");
    expect(rows[0]).toHaveTextContent("Proceeds $3,576.00 · BP after $152,400.12");
    expect(rows[1]).toHaveTextContent("REJECTED");
    expect(rows[1]).toHaveTextContent("BUYING_POWER: Not enough buying power");
    // OSI symbol kept exactly in a pre-formatted mono span.
    const osiLine = screen.getByText(`BUY 1 ${OSI} LMT 1.25 DAY · OPEN`, { normalizer: (s) => s });
    expect(osiLine).toHaveClass("whitespace-pre");
  });

  it("Submit is disabled with the spec tooltip while live trading is off", async () => {
    seed();
    await renderCard(false);
    expect(submitButton()).toBeDisabled();
    expect(submitButton()).toHaveAttribute("title", LIVE_OFF_TOOLTIP);
    expect(screen.getByText(LIVE_OFF_TOOLTIP)).toBeInTheDocument();
    emit("live-trading-changed", { on: true });
    expect(submitButton()).toBeEnabled();
    emit("live-trading-changed", { on: false });
    expect(submitButton()).toBeDisabled();
  });

  it("expires after 60 s and disables Submit", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    seed();
    await renderCard(true);
    expect(submitButton()).toBeEnabled();
    act(() => {
      vi.advanceTimersByTime(60_001);
    });
    expect(submitButton()).toBeDisabled();
    expect(screen.getByText(PREVIEW_EXPIRED)).toBeInTheDocument();
  });

  it("preview-invalidated for this token disables Submit; other tokens are ignored", async () => {
    seed();
    await renderCard(true);
    await waitFor(() => expect(listeners.has("preview-invalidated")).toBe(true));
    emit("preview-invalidated", { token: "old", reason: "edited" });
    expect(submitButton()).toBeEnabled();
    emit("preview-invalidated", { token: "tok-1", reason: "edited" });
    expect(submitButton()).toBeDisabled();
    expect(screen.getByText(PREVIEW_EXPIRED)).toBeInTheDocument();
  });

  it("msUntilExpiry never exceeds 60 s", () => {
    const now = Date.parse("2026-12-07T10:00:00Z");
    expect(msUntilExpiry("2026-12-07T10:00:30Z", now)).toBe(30_000);
    expect(msUntilExpiry("2026-12-07T11:00:00Z", now)).toBe(60_000);
    expect(msUntilExpiry("2026-12-07T09:00:00Z", now)).toBe(0);
    expect(msUntilExpiry("garbage", now)).toBe(60_000);
  });

  it("Remove rejected hides rejected rows and drops their drafts", async () => {
    seed();
    await renderCard(true);
    await userEvent.click(screen.getByRole("button", { name: "Remove rejected" }));
    expect(screen.getAllByTestId("preview-row")).toHaveLength(1);
    expect(useTicketStore.getState().batch.map((b) => b.draft.draftId)).toEqual(["a"]);
    expect(submitButton()).toBeEnabled(); // token still valid; only READY orders are sent
  });

  it("the safe dialog button changes nothing", async () => {
    const cancelled: AppError = { kind: "cancelled_by_user", message: "Cancelled." };
    submitBatch.mockRejectedValue(cancelled);
    seed();
    await renderCard(true);
    await userEvent.click(submitButton());
    expect(submitBatch).toHaveBeenCalledWith("tok-1");
    await waitFor(() => expect(submitButton()).toBeEnabled());
    expect(screen.queryByRole("alert")).toBeNull();
    expect(useTicketStore.getState().batch).toHaveLength(2);
  });

  it("an uncertain failure clears the batch so it can't be sent twice", async () => {
    const err: AppError = { kind: "network", message: "Couldn't reach ClearStreet." };
    submitBatch.mockRejectedValue(err);
    seed();
    await renderCard(true);
    await userEvent.click(submitButton());
    expect(await screen.findByRole("alert")).toHaveTextContent(BATCH_CLEARED);
    expect(useTicketStore.getState().batch).toHaveLength(0);
    expect(submitBatch).toHaveBeenCalledTimes(1); // never retried
  });

  it("a Send again… preview never clears the batch's own drafts", async () => {
    submitBatch.mockResolvedValue({ accepted: [], rejected: [], unknown: [] });
    const s = useTicketStore.getState();
    s.addToBatch({ draft: draft("a"), planned: [] });
    s.setPreview(preview(), "resubmit");
    await renderCard(true);
    await userEvent.click(submitButton());
    expect(submitBatch).toHaveBeenCalledWith("tok-1");
    await waitFor(() => expect(useTicketStore.getState().previewStatus).toBe("used"));
    expect(useTicketStore.getState().batch).toHaveLength(1);
  });

  it("an uncertain failure of a Send again… preview uses up the token but keeps the batch", async () => {
    const err: AppError = { kind: "network", message: "Couldn't reach ClearStreet." };
    submitBatch.mockRejectedValue(err);
    const s = useTicketStore.getState();
    s.addToBatch({ draft: draft("a"), planned: [] });
    s.setPreview(preview(), "resubmit");
    await renderCard(true);
    await userEvent.click(submitButton());
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Couldn't reach ClearStreet.");
    expect(alert).not.toHaveTextContent(BATCH_CLEARED);
    expect(useTicketStore.getState().previewStatus).toBe("used");
    expect(useTicketStore.getState().batch).toHaveLength(1);
    expect(submitBatch).toHaveBeenCalledTimes(1);
  });

  it("a blocked submit keeps the batch and asks for a new preview", async () => {
    const err: AppError = { kind: "blocked", message: "Turn on live trading to submit." };
    submitBatch.mockRejectedValue(err);
    seed();
    await renderCard(true);
    await userEvent.click(submitButton());
    expect(await screen.findByRole("alert")).toHaveTextContent("Turn on live trading to submit.");
    expect(submitButton()).toBeDisabled();
    expect(useTicketStore.getState().batch).toHaveLength(2);
  });

  it("shows unknown outcomes from the submit result", async () => {
    submitBatch.mockResolvedValue({
      accepted: [],
      rejected: [],
      unknown: [{ clientOrderId: "ip-0193abcd-0000-7000-8000-00000000a7f2" }],
    });
    seed();
    await renderCard(true);
    await userEvent.click(submitButton());
    const out = await screen.findByTestId("submit-outcome");
    expect(out).toHaveTextContent("Outcome unknown for 1 order(s).");
    expect(out).toHaveTextContent("never resubmits on its own");
  });
});
