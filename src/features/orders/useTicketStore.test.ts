import { beforeEach, describe, expect, it } from "vitest";
import type { OrderDraft, PlannedOrder, PreviewResult } from "../../lib/types";
import {
  batchOrderCount,
  MAX_BATCH,
  splitDraftErrors,
  useTicketStore,
  type BatchItem,
} from "./useTicketStore";

function item(id: string, split = false): BatchItem {
  const draft: OrderDraft = {
    draftId: id,
    symbol: "XLE",
    side: "SELL",
    quantity: "10",
    orderType: "LIMIT",
    limitPrice: "89.40",
    timeInForce: "DAY",
    strategy: "SOR",
    extendedHours: false,
    source: "ticket",
  };
  const p = (intent: "OPEN" | "CLOSE"): PlannedOrder => ({
    draftId: id,
    clientOrderId: `ip-${id}-${intent}`,
    side: "SELL",
    quantity: "5",
    positionIntent: intent,
    summary: `SELL 5 XLE LMT 89.40 DAY · ${intent}`,
  });
  return { draft, planned: split ? [p("CLOSE"), p("OPEN")] : [p("CLOSE")] };
}

function preview(): PreviewResult {
  return {
    token: "tok-1",
    expiresAt: new Date(Date.now() + 60_000).toISOString(),
    readyCount: 1,
    rejectedCount: 1,
    entries: [
      {
        clientOrderId: "c1",
        draftId: "a",
        ok: true,
        summary: "SELL 10 XLE LMT 89.40 DAY · CLOSE",
        netAmount: "894.00",
        grossAmount: "894.00",
        buyingPowerAfter: "1000.00",
        buyingPowerChange: "0",
        equityAfter: "1000.00",
        errors: [],
      },
      {
        clientOrderId: "c2",
        draftId: "b",
        ok: false,
        summary: "SELL 10 XLE LMT 89.40 DAY · CLOSE",
        errorType: "BUYING_POWER",
        errorMessage: "Not enough buying power",
      },
    ],
  };
}

describe("useTicketStore", () => {
  beforeEach(() => useTicketStore.getState().reset());

  it("counts orders after splitting and caps the batch at 50 (S-14)", () => {
    const s = useTicketStore.getState();
    expect(s.addToBatch(item("a", true))).toBe(true);
    expect(batchOrderCount(useTicketStore.getState().batch)).toBe(2);
    for (let i = 0; i < MAX_BATCH - 2; i++) expect(s.addToBatch(item(`x${i}`))).toBe(true);
    expect(batchOrderCount(useTicketStore.getState().batch)).toBe(50);
    expect(s.addToBatch(item("over"))).toBe(false);
    expect(useTicketStore.getState().batch).toHaveLength(49);
  });

  it("any batch change drops the preview", () => {
    const s = useTicketStore.getState();
    s.addToBatch(item("a"));
    s.setPreview(preview());
    expect(useTicketStore.getState().previewStatus).toBe("fresh");
    s.addToBatch(item("b"));
    expect(useTicketStore.getState().preview).toBeNull();
    s.setPreview(preview());
    s.removeFromBatch("b");
    expect(useTicketStore.getState().preview).toBeNull();
  });

  it("setPreviewFor discards a preview of a batch that has since changed", () => {
    const s = useTicketStore.getState();
    s.addToBatch(item("a"));
    const previewed = useTicketStore.getState().batch;
    expect(s.setPreviewFor(previewed, preview())).toBe(true);
    expect(useTicketStore.getState().previewStatus).toBe("fresh");

    // In flight while the batch changes: discarded, stays expired.
    s.addToBatch(item("b"));
    expect(s.setPreviewFor(previewed, preview())).toBe(false);
    expect(useTicketStore.getState().preview).toBeNull();
    expect(useTicketStore.getState().previewStatus).toBe("expired");
  });

  it("expirePreview only expires the matching token", () => {
    const s = useTicketStore.getState();
    s.setPreview(preview());
    s.expirePreview("other");
    expect(useTicketStore.getState().previewStatus).toBe("fresh");
    s.expirePreview("tok-1");
    expect(useTicketStore.getState().previewStatus).toBe("expired");
  });

  it("removeRejected drops fully rejected drafts and keeps the token", () => {
    const s = useTicketStore.getState();
    s.addToBatch(item("a"));
    s.addToBatch(item("b"));
    s.setPreview(preview());
    s.removeRejected();
    const st = useTicketStore.getState();
    expect(st.batch.map((b) => b.draft.draftId)).toEqual(["a"]);
    expect(st.previewStatus).toBe("fresh");
    expect(st.hideRejected).toBe(true);
    expect(st.preview?.token).toBe("tok-1");
  });

  it("openTicket sets a new prefill each time", () => {
    const s = useTicketStore.getState();
    s.openTicket({ symbol: "XLE", side: "SELL" });
    const first = useTicketStore.getState().prefill?.nonce;
    s.openTicket({ symbol: "XLE", side: "SELL" });
    expect(useTicketStore.getState().prefill?.nonce).not.toBe(first);
    s.consumePrefill();
    expect(useTicketStore.getState().prefill).toBeNull();
  });
});

describe("preview_batch field errors", () => {
  beforeEach(() => useTicketStore.getState().reset());

  it("splits details keyed <draftId>.<field> per draft and ignores other keys", () => {
    expect(
      splitDraftErrors({
        "d1.quantity": "Enter a quantity greater than 0.",
        "d1.limitPrice": "Required for limit orders.",
        "d2.symbol": "Choose a tradable symbol.",
        batch: "ignored",
        ".x": "ignored",
        "d3.": "ignored",
      }),
    ).toEqual({
      d1: {
        quantity: "Enter a quantity greater than 0.",
        limitPrice: "Required for limit orders.",
      },
      d2: { symbol: "Choose a tradable symbol." },
    });
    expect(splitDraftErrors(undefined)).toEqual({});
  });

  it("clears them on any batch change or a successful preview", () => {
    const s = useTicketStore.getState();
    s.setDraftErrors({ "a.quantity": "x" });
    expect(useTicketStore.getState().draftErrors).toEqual({ a: { quantity: "x" } });
    s.removeFromBatch("zzz");
    expect(useTicketStore.getState().draftErrors).toEqual({});
    s.setDraftErrors({ "a.quantity": "x" });
    s.setPreview({ token: "t", expiresAt: "", entries: [], readyCount: 0, rejectedCount: 0 });
    expect(useTicketStore.getState().draftErrors).toEqual({});
    expect(useTicketStore.getState().previewOrigin).toBe("batch");
  });
});
