import { describe, expect, it } from "vitest";
import type { OmniResponseEvent } from "../../lib/types";
import { applyOmniResponse, attachSend, failSend, isPolling, pendingTurn } from "./turns";

const A = 19816;
const B = 22070;

function ev(overrides: Partial<OmniResponseEvent> = {}): OmniResponseEvent {
  return {
    accountId: A,
    responseId: "r-1",
    threadId: "t-1",
    status: "running",
    parts: [{ type: "thinking", thoughts: ["Reading your positions"] }],
    final: false,
    ...overrides,
  };
}

/** A turn whose send returned `responseId` (what every polled response starts from). */
function sent(responseId = "r-1") {
  const local = pendingTurn("question", "t-1", A);
  return attachSend([local], local.turnId, { threadId: "t-1", responseId });
}

describe("omni turns", () => {
  it("attaches the send result, then applies events for that response", () => {
    const local = pendingTurn("Buy 1 AAPL at 150 limit", null, A);
    let turns = [local];
    expect(isPolling(local)).toBe(true);
    turns = attachSend(turns, local.turnId, { threadId: "t-1", responseId: "r-1" });
    expect(turns[0]).toMatchObject({ threadId: "t-1", responseId: "r-1", status: "queued" });

    turns = applyOmniResponse(turns, ev(), A);
    expect(turns).toHaveLength(1);
    expect(turns[0].parts).toEqual([{ type: "thinking", thoughts: ["Reading your positions"] }]);
    expect(isPolling(turns[0])).toBe(true);

    turns = applyOmniResponse(
      turns,
      ev({ status: "succeeded", final: true, parts: [{ type: "text", text: "Done." }] }),
      A,
    );
    expect(turns[0]).toMatchObject({ final: true, status: "succeeded", interrupted: false });
    expect(turns[0].userText).toBe("Buy 1 AAPL at 150 limit");
    expect(isPolling(turns[0])).toBe(false);
  });

  it("keeps events that arrive before the send result and merges the user's text", () => {
    const local = pendingTurn("hello", "t-1", A);
    let turns = applyOmniResponse([local], ev(), A);
    expect(turns).toHaveLength(2);
    turns = attachSend(turns, local.turnId, { threadId: "t-1", responseId: "r-1" });
    expect(turns).toHaveLength(1);
    expect(turns[0]).toMatchObject({ responseId: "r-1", userText: "hello" });
    expect(turns[0].parts).toHaveLength(1);
  });

  it("follows continuedInResponseId (steered/merged) into the same turn", () => {
    let turns = applyOmniResponse(
      sent(),
      ev({ status: "steered", continuedInResponseId: "r-2" }),
      A,
    );
    turns = applyOmniResponse(turns, ev({ responseId: "r-2", parts: [] }), A);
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
      A,
    );
    expect(turns[0]).toMatchObject({ final: true, parts: [{ type: "text", text: "ok" }] });
  });

  it("treats failed (no error detail or execution_interrupted) as interrupted", () => {
    const a = applyOmniResponse(sent(), ev({ status: "failed", final: true }), A);
    expect(a[0].interrupted).toBe(true);
    const b = applyOmniResponse(
      sent(),
      ev({ status: "failed", final: true, error: { code: "execution_interrupted", message: "x" } }),
      A,
    );
    expect(b[0].interrupted).toBe(true);
    const c = applyOmniResponse(
      sent(),
      ev({ status: "failed", final: true, error: { code: "other", message: "Omni is down." } }),
      A,
    );
    expect(c[0]).toMatchObject({ interrupted: false, errorMessage: "Omni is down." });
  });

  it("shows Rust's give-up message even when the last status was steered", () => {
    const local = pendingTurn("hi", "t-1", A);
    let turns = attachSend([local], local.turnId, { threadId: "t-1", responseId: "r-1" });
    turns = applyOmniResponse(
      turns,
      ev({
        status: "steered",
        final: true,
        error: { code: "timeout", message: "Omni took too long to answer. Try again." },
      }),
      A,
    );
    expect(turns[0]).toMatchObject({
      final: true,
      interrupted: false,
      errorMessage: "Omni took too long to answer. Try again.",
    });
  });

  it("marks a rejected send as final with its error", () => {
    const local = pendingTurn("hi", null, A);
    const turns = failSend([local], local.turnId, { kind: "network", message: "Can't reach." });
    expect(turns[0].final).toBe(true);
    expect(turns[0].sendError?.message).toBe("Can't reach.");
    expect(isPolling(turns[0])).toBe(false);
  });

  it("ignores events for another account (no turn is created)", () => {
    const local = pendingTurn("hi", "t-1", A);
    const turns = attachSend([local], local.turnId, { threadId: "t-1", responseId: "r-1" });
    expect(applyOmniResponse(turns, ev({ accountId: B }), A)).toEqual(turns);
    expect(applyOmniResponse([], ev({ accountId: B }), A)).toEqual([]);
    expect(applyOmniResponse([], ev(), undefined)).toEqual([]);
  });

  it("keeps the id the shown parts came from while a continuation has no parts", () => {
    let turns = applyOmniResponse(
      sent(),
      ev({
        status: "steered",
        continuedInResponseId: "r-2",
        parts: [{ type: "text", text: "Here." }],
      }),
      A,
    );
    expect(turns[0].partsResponseId).toBe("r-1");
    turns = applyOmniResponse(turns, ev({ responseId: "r-2", parts: [], final: true }), A);
    expect(turns[0]).toMatchObject({ responseId: "r-2", partsResponseId: "r-1" });
    expect(turns[0].parts).toEqual([{ type: "text", text: "Here." }]);
    turns = applyOmniResponse(
      turns,
      ev({ responseId: "r-2", parts: [{ type: "text", text: "New." }], final: true }),
      A,
    );
    expect(turns[0].partsResponseId).toBe("r-2");
  });

  it("a steered chain never moves a new answer onto an old turn (send result first)", () => {
    const first = pendingTurn("Buy AAPL?", "t-1", A);
    let turns = attachSend([first], first.turnId, { threadId: "t-1", responseId: "r-1" });
    turns = applyOmniResponse(turns, ev({ parts: [{ type: "text", text: "Looking…" }] }), A);
    // The user steers: a second message whose own response is r-2.
    const second = pendingTurn("Actually MSFT", "t-1", A);
    turns = attachSend([...turns, second], second.turnId, { threadId: "t-1", responseId: "r-2" });
    turns = applyOmniResponse(
      turns,
      ev({
        status: "steered",
        continuedInResponseId: "r-2",
        parts: [{ type: "text", text: "Looking…" }],
      }),
      A,
    );
    turns = applyOmniResponse(
      turns,
      ev({
        responseId: "r-2",
        status: "succeeded",
        final: true,
        parts: [{ type: "text", text: "MSFT." }],
      }),
      A,
    );
    expect(turns).toHaveLength(2);
    expect(turns[0]).toMatchObject({
      userText: "Buy AAPL?",
      responseId: "r-1",
      final: true,
      parts: [{ type: "text", text: "Looking…" }],
    });
    expect(turns[1]).toMatchObject({
      userText: "Actually MSFT",
      responseId: "r-2",
      partsResponseId: "r-2",
      parts: [{ type: "text", text: "MSFT." }],
    });
  });

  it("a steered chain never moves a new answer onto an old turn (events first)", () => {
    const first = pendingTurn("Buy AAPL?", "t-1", A);
    let turns = attachSend([first], first.turnId, { threadId: "t-1", responseId: "r-1" });
    turns = applyOmniResponse(turns, ev({ parts: [{ type: "text", text: "Looking…" }] }), A);
    const second = pendingTurn("Actually MSFT", "t-1", A);
    turns = [...turns, second];
    // r-1 is steered into r-2 and r-2 answers before omni_send returns for the second turn.
    turns = applyOmniResponse(
      turns,
      ev({
        status: "steered",
        continuedInResponseId: "r-2",
        parts: [{ type: "text", text: "Looking…" }],
      }),
      A,
    );
    turns = applyOmniResponse(
      turns,
      ev({ responseId: "r-2", status: "running", parts: [{ type: "text", text: "MSFT…" }] }),
      A,
    );
    turns = attachSend(turns, second.turnId, { threadId: "t-1", responseId: "r-2" });
    expect(turns).toHaveLength(2);
    expect(turns[0]).toMatchObject({
      userText: "Buy AAPL?",
      responseId: "r-1",
      partsResponseId: "r-1",
      final: true,
      status: "steered",
      parts: [{ type: "text", text: "Looking…" }],
    });
    expect(turns[1]).toMatchObject({
      userText: "Actually MSFT",
      responseId: "r-2",
      partsResponseId: "r-2",
      final: false,
      parts: [{ type: "text", text: "MSFT…" }],
    });
    // Later events for r-2 go to the second turn only.
    turns = applyOmniResponse(
      turns,
      ev({
        responseId: "r-2",
        status: "succeeded",
        final: true,
        parts: [{ type: "text", text: "MSFT." }],
      }),
      A,
    );
    expect(turns[0].parts).toEqual([{ type: "text", text: "Looking…" }]);
    expect(turns[1]).toMatchObject({ final: true, parts: [{ type: "text", text: "MSFT." }] });
  });

  it("merging an early event turn never overwrites text a turn already has", () => {
    const local = pendingTurn("second", "t-1", A);
    const orphan = { ...applyOmniResponse([local], ev(), A)[1], userText: "first" };
    const turns = attachSend([orphan, local], local.turnId, { threadId: "t-1", responseId: "r-1" });
    expect(turns).toHaveLength(1);
    expect(turns[0].userText).toBe("first");
  });

  it("ignores parts that aren't an array", () => {
    const bad = { ...ev(), parts: "nope" } as unknown as OmniResponseEvent;
    const turns = applyOmniResponse(sent(), bad, A);
    expect(turns[0].parts).toEqual([]);
  });

  it("never starts a turn for a response this dock didn't send", () => {
    // No send in flight: an unknown response is dropped.
    expect(applyOmniResponse([], ev(), A)).toEqual([]);
    const done = sent("r-1");
    expect(applyOmniResponse(done, ev({ responseId: "r-9" }), A)).toEqual(done);
    // One send in flight: at most one early turn.
    const local = pendingTurn("hi", "t-1", A);
    let turns = applyOmniResponse([local], ev({ responseId: "r-5" }), A);
    expect(turns).toHaveLength(2);
    turns = applyOmniResponse(turns, ev({ responseId: "r-6" }), A);
    expect(turns).toHaveLength(2);
  });
});
