import { describe, expect, it } from "vitest";
import type { OmniResponseEvent } from "../../lib/types";
import { applyOmniResponse, attachSend, failSend, isPolling, pendingTurn } from "./turns";

function ev(overrides: Partial<OmniResponseEvent> = {}): OmniResponseEvent {
  return {
    responseId: "r-1",
    threadId: "t-1",
    status: "running",
    parts: [{ type: "thinking", thoughts: ["Reading your positions"] }],
    final: false,
    ...overrides,
  };
}

describe("omni turns", () => {
  it("attaches the send result, then applies events for that response", () => {
    const local = pendingTurn("Buy 1 AAPL at 150 limit", null);
    let turns = [local];
    expect(isPolling(local)).toBe(true);
    turns = attachSend(turns, local.turnId, { threadId: "t-1", responseId: "r-1" });
    expect(turns[0]).toMatchObject({ threadId: "t-1", responseId: "r-1", status: "queued" });

    turns = applyOmniResponse(turns, ev());
    expect(turns).toHaveLength(1);
    expect(turns[0].parts).toEqual([{ type: "thinking", thoughts: ["Reading your positions"] }]);
    expect(isPolling(turns[0])).toBe(true);

    turns = applyOmniResponse(
      turns,
      ev({ status: "succeeded", final: true, parts: [{ type: "text", text: "Done." }] }),
    );
    expect(turns[0]).toMatchObject({ final: true, status: "succeeded", interrupted: false });
    expect(turns[0].userText).toBe("Buy 1 AAPL at 150 limit");
    expect(isPolling(turns[0])).toBe(false);
  });

  it("keeps events that arrive before the send result and merges the user's text", () => {
    const local = pendingTurn("hello", "t-1");
    let turns = applyOmniResponse([local], ev());
    expect(turns).toHaveLength(2);
    turns = attachSend(turns, local.turnId, { threadId: "t-1", responseId: "r-1" });
    expect(turns).toHaveLength(1);
    expect(turns[0]).toMatchObject({ responseId: "r-1", userText: "hello" });
    expect(turns[0].parts).toHaveLength(1);
  });

  it("follows continuedInResponseId (steered/merged) into the same turn", () => {
    let turns = applyOmniResponse([], ev({ status: "steered", continuedInResponseId: "r-2" }));
    turns = applyOmniResponse(turns, ev({ responseId: "r-2", parts: [] }));
    expect(turns).toHaveLength(1);
    expect(turns[0].responseId).toBe("r-2");
    // No parts yet in the continuation: what was on screen stays.
    expect(turns[0].parts).toHaveLength(1);
    turns = applyOmniResponse(
      turns,
      ev({
        responseId: "r-2",
        status: "succeeded",
        final: true,
        parts: [{ type: "text", text: "ok" }],
      }),
    );
    expect(turns[0]).toMatchObject({ final: true, parts: [{ type: "text", text: "ok" }] });
  });

  it("treats failed (no error detail or execution_interrupted) as interrupted", () => {
    const a = applyOmniResponse([], ev({ status: "failed", final: true }));
    expect(a[0].interrupted).toBe(true);
    const b = applyOmniResponse(
      [],
      ev({ status: "failed", final: true, error: { code: "execution_interrupted", message: "x" } }),
    );
    expect(b[0].interrupted).toBe(true);
    const c = applyOmniResponse(
      [],
      ev({ status: "failed", final: true, error: { code: "other", message: "Omni is down." } }),
    );
    expect(c[0]).toMatchObject({ interrupted: false, errorMessage: "Omni is down." });
  });

  it("shows Rust's give-up message even when the last status was steered", () => {
    const local = pendingTurn("hi", "t-1");
    let turns = attachSend([local], local.turnId, { threadId: "t-1", responseId: "r-1" });
    turns = applyOmniResponse(
      turns,
      ev({
        status: "steered",
        final: true,
        error: { code: "timeout", message: "Omni took too long to answer. Try again." },
      }),
    );
    expect(turns[0]).toMatchObject({
      final: true,
      interrupted: false,
      errorMessage: "Omni took too long to answer. Try again.",
    });
  });

  it("marks a rejected send as final with its error", () => {
    const local = pendingTurn("hi", null);
    const turns = failSend([local], local.turnId, { kind: "network", message: "Can't reach." });
    expect(turns[0].final).toBe(true);
    expect(turns[0].sendError?.message).toBe("Can't reach.");
    expect(isPolling(turns[0])).toBe(false);
  });
});
