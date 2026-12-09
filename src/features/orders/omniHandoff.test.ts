import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import type { Order, OrderDraft, ValidationResult } from "../../lib/types";
import { loadOmniDraftsIntoBatch } from "./omniHandoff";
import { initialValues } from "./ReplaceTicket";
import { useTicketStore } from "./useTicketStore";

vi.mock("../../lib/ipc", () => ({
  validateOrder: vi.fn(),
  previewBatch: vi.fn(),
  submitBatch: vi.fn(),
}));

function draft(id: string, overrides: Partial<OrderDraft> = {}): OrderDraft {
  return {
    draftId: id,
    symbol: "AAPL",
    side: "BUY",
    quantity: "1",
    orderType: "LIMIT",
    limitPrice: "150.00",
    timeInForce: "DAY",
    strategy: "SOR",
    extendedHours: false,
    source: "omni",
    ...overrides,
  };
}

function ok(d: OrderDraft): ValidationResult {
  return {
    ok: true,
    fieldErrors: {},
    planned: [
      {
        draftId: d.draftId,
        clientOrderId: "ip-x",
        side: d.side,
        quantity: d.quantity,
        positionIntent: "OPEN",
        summary: `BUY 1 ${d.symbol} LMT 150.00 DAY · OPEN`,
      },
    ],
    short: null,
  };
}

beforeEach(() => {
  vi.mocked(ipc.validateOrder).mockReset();
  vi.mocked(ipc.previewBatch).mockReset();
  vi.mocked(ipc.submitBatch).mockReset();
  useTicketStore.getState().reset();
});

describe("loadOmniDraftsIntoBatch", () => {
  it("adds valid drafts as source 'omni', skips invalid and duplicate ones, sends nothing", async () => {
    vi.mocked(ipc.validateOrder).mockImplementation((d) =>
      Promise.resolve(
        d.draftId === "bad"
          ? {
              ok: false,
              fieldErrors: { limitPrice: "Required for LIMIT orders." },
              planned: [],
              short: null,
            }
          : ok(d),
      ),
    );
    const result = await loadOmniDraftsIntoBatch([
      // Rust always marks Omni drafts; the hand-off enforces it anyway.
      draft("d-1", { source: "ticket" }),
      draft("bad"),
    ]);
    expect(result.added).toHaveLength(1);
    expect(result.notAdded).toEqual([
      { draft: expect.objectContaining({ draftId: "bad" }), reason: "Required for LIMIT orders." },
    ]);
    const batch = useTicketStore.getState().batch;
    expect(batch.map((b) => [b.draft.draftId, b.draft.source])).toEqual([["d-1", "omni"]]);

    const again = await loadOmniDraftsIntoBatch([draft("d-1")]);
    expect(again.added).toHaveLength(0);
    expect(useTicketStore.getState().batch).toHaveLength(1);
    expect(ipc.previewBatch).not.toHaveBeenCalled();
    expect(ipc.submitBatch).not.toHaveBeenCalled();
  });

  it("reports a validation call failure as not added", async () => {
    vi.mocked(ipc.validateOrder).mockRejectedValue({ kind: "network", message: "Offline." });
    const result = await loadOmniDraftsIntoBatch([draft("d-1")]);
    expect(result.notAdded[0].reason).toBe("Offline.");
    expect(useTicketStore.getState().batch).toHaveLength(0);
  });
});

describe("replace with Omni's suggested values", () => {
  const o = {
    quantity: "10",
    limit_price: "170.00",
    stop_price: null,
    trailing_offset: null,
    trailing_offset_type: null,
    limit_offset: null,
  } as unknown as Order;

  it("starts from the order's values with the suggestion on top", () => {
    expect(initialValues(o)).toMatchObject({ quantity: "10", limitPrice: "170.00" });
    expect(initialValues(o, { limitPrice: "178.00" })).toMatchObject({
      quantity: "10",
      limitPrice: "178.00",
    });
  });

  it("openReplace stores the suggestion and bumps the nonce", () => {
    const before = useTicketStore.getState().replaceNonce;
    useTicketStore.getState().openReplace(o, { limitPrice: "178.00" });
    expect(useTicketStore.getState().replaceSuggested).toEqual({ limitPrice: "178.00" });
    expect(useTicketStore.getState().replaceNonce).toBe(before + 1);
    useTicketStore.getState().closeReplace();
    expect(useTicketStore.getState().replaceSuggested).toBeNull();
  });
});
