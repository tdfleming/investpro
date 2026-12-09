// Stateful Omni AI routes for the local mock (docs/TESTING.md §4, Phase 4). Node built-ins
// only. Shapes follow docs/clearstreet-openapi.yaml: `Thread`, `Message`, `Response`,
// `EntitlementAgreementResource`, `EntitlementStatusResource`, `EntitlementResource`.
//
// Responses are scripted: every `GET /v1/omni-ai/responses/{id}` advances the response
// one step and returns it, so a poller sees
// `running` (with a thinking part) → `succeeded` (or `failed` / `steered` per scenario).
// What the final step contains is chosen from the message text and the `omni` scenario
// (see `mock/README.md`). Everything is in memory and cleared by `/__mock/reset`.

import { randomUUID } from "node:crypto";

/** The one signable agreement (spec example `SignableAgreements`). */
export const OMNI_AGREEMENT = {
  agreement_id: "01JZ0000000000000000000000",
  agreement_key: "omni_account_data_access",
  document_content:
    "By continuing, you consent to Omni AI reading your account data (balances, positions and orders) to answer your questions. Omni never places, changes or cancels orders: it only fills in forms for you to review.",
  document_sha256: "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b85",
  entitlement_codes: ["omni.account_data"],
  title: "Omni AI Account Data Access",
  version: 1,
};

export const OMNI_ENTITLEMENT = "omni.account_data";

/** Allowed values of the `omni` scenario key. */
export const OMNI_SCENARIOS = [
  "auto",
  "modify",
  "cancel",
  "open_chart",
  "open_screener",
  "steered",
  "interrupted",
];

const TERMINAL_RESPONSE = new Set(["succeeded", "failed", "canceled", "steered", "merged"]);
const TERMINAL_ORDER = new Set([
  "FILLED",
  "CANCELED",
  "REJECTED",
  "EXPIRED",
  "REPLACED",
  "DONE_FOR_DAY",
  "STOPPED",
]);
const OUTCOME = {
  succeeded: "completed",
  failed: "errored",
  canceled: "canceled",
  steered: "steered",
  merged: "merged",
};

/** Initial Omni state: no threads, and Omni **not** enabled for any account (so the
 * consent flow can be exercised; the real API defaults accounts to enabled). */
export function createOmniSeed(accountIds) {
  return {
    entitlements: Object.fromEntries(accountIds.map((id) => [id, false])),
    grants: {},
    threads: [],
    messages: {},
    responses: {},
  };
}

/**
 * Parses "Buy 1 AAPL at 150 limit", "sell 10 XLE @ 89.40", "buy 2 shares of TSLA".
 * Returns a spec `NewOrderRequest` (decimal strings exactly as typed) or null.
 */
export function parseOrderText(text) {
  const m =
    /^\s*(buy|sell)\s+(\d+(?:\.\d+)?)\s+(?:shares?\s+(?:of\s+)?)?([A-Za-z][A-Za-z.]{0,9})(?:\s+(?:at|@)\s+\$?(\d+(?:\.\d+)?))?(?:\s+(limit|lmt|market|mkt))?\s*\.?\s*$/i.exec(
      text,
    );
  if (!m) return null;
  const [, side, quantity, symbol, price, kind] = m;
  const market = !price || /^(market|mkt)$/i.test(kind ?? "");
  const order = {
    symbol: symbol.toUpperCase(),
    side: side.toUpperCase(),
    quantity,
    order_type: market ? "MARKET" : "LIMIT",
    time_in_force: "DAY",
  };
  if (!market) order.limit_price = price;
  return order;
}

const nowTs = () => new Date().toISOString();
const thinking = (thought) => ({ type: "thinking", thoughts: [thought] });
const text = (t) => ({ type: "text", text: t });
const actionPart = (action) => ({
  type: "structured_action",
  action_id: `act-${randomUUID()}`,
  clicked: false,
  clicked_item_ids: [],
  action,
});

function describeOrder(o) {
  const px = o.order_type === "LIMIT" ? ` at $${o.limit_price} limit` : " at market";
  return `${o.side === "BUY" ? "buy" : "sell"} ${o.quantity} ${o.symbol}${px} (day)`;
}

/**
 * Builds the routes. `ctx` supplies the shared response helpers and live state /
 * scenario getters from `createMockHandler`.
 */
export function createOmniRoutes(ctx) {
  const { getState, getScenario, envelope, sendJson, sendApiError, readJsonBody } = ctx;
  const omni = () => getState().omni;
  const accountIds = () => getState().accounts.map((a) => a.id);

  async function readBody(req, res) {
    try {
      return { ok: true, body: await readJsonBody(req) };
    } catch {
      sendApiError(res, 400, "Failed to parse the request body as JSON.");
      return { ok: false };
    }
  }

  /** `account_id` from a query or body: undefined when absent, null when invalid. */
  function accountParam(raw) {
    if (raw === undefined || raw === null) return undefined;
    const n = typeof raw === "number" ? raw : /^\d+$/.test(String(raw)) ? Number(raw) : NaN;
    return Number.isSafeInteger(n) && n > 0 ? n : null;
  }

  /** Validates an optional account id; sends 400/403 and returns false when bad. */
  function checkAccount(res, accountId) {
    if (accountId === null) {
      sendApiError(res, 400, "account_id must be positive");
      return false;
    }
    if (accountId !== undefined && !accountIds().includes(accountId)) {
      sendApiError(
        res,
        403,
        "The caller does not have permission to execute the specified operation",
      );
      return false;
    }
    return true;
  }

  function openOrders(accountId) {
    return getState().orders.filter(
      (o) => o.account_id === accountId && !TERMINAL_ORDER.has(o.status),
    );
  }

  // -------------------------------------------------------------------------
  // Response scripts
  // -------------------------------------------------------------------------

  /** Final parts for a message, per the `omni` scenario. */
  function answerParts(message, accountId) {
    const scenario = getScenario().omni;
    const order = parseOrderText(message);
    const fallbackAccount = accountId ?? accountIds()[0];
    if (scenario === "modify") {
      const target = openOrders(fallbackAccount)[0];
      const orderId = target?.id ?? "00000000-0000-4000-8000-000000000001";
      return [
        text(
          target
            ? `I can move your ${target.symbol} order's limit to $151.00. Review the change before replacing it.`
            : "I can change that order's limit to $151.00. (Mock: no open order, placeholder id.)",
        ),
        actionPart({
          prefill_order: {
            action_type: "MODIFY",
            orders: [{ account_id: fallbackAccount, order_id: orderId, limit_price: "151.00" }],
          },
        }),
      ];
    }
    if (scenario === "cancel") {
      const open = openOrders(fallbackAccount);
      const ids =
        open.length > 0 ? open.map((o) => o.id) : ["00000000-0000-4000-8000-000000000002"];
      return [
        text(
          `I can cancel ${ids.length === 1 ? "this order" : `these ${ids.length} orders`}. Review before cancelling.`,
        ),
        actionPart({
          prefill_order: {
            action_type: "CANCEL",
            orders: ids.map((id) => ({ account_id: fallbackAccount, order_id: id })),
          },
        }),
      ];
    }
    if (scenario === "open_chart") {
      const symbol = order?.symbol ?? "AAPL";
      return [
        text(`Here is the ${symbol} chart.`),
        actionPart({ open_chart: { symbol, timeframe: "1D" } }),
      ];
    }
    if (scenario === "open_screener") {
      // Phase 5: an OPEN_SCREENER action in the spec's example shape: a string literal, a
      // number literal, and a field the mock catalog doesn't have (the builder ignores it
      // with a notice).
      return [
        text("Here is a screener for large technology companies."),
        actionPart({
          open_screener: {
            filters: [
              { left: { name: "sector" }, op: { name: "EQUAL" }, right: [{ value: "Technology" }] },
              {
                left: { name: "market_cap" },
                op: { name: "GREATER_OR_EQUAL" },
                right: [{ value: 10000000000 }],
              },
              {
                left: { name: "dividend_yield" },
                op: { name: "GREATER_THAN" },
                right: [{ value: "1" }],
              },
            ],
            sorts: [{ direction: "DESC", field: { name: "market_cap" } }],
          },
        }),
      ];
    }
    if (order) {
      return [
        text(
          `Here's an order to ${describeOrder(order)}. It's filled in for you to review; nothing is sent until you preview and confirm it.`,
        ),
        actionPart({ prefill_order: { action_type: "NEW", orders: [order] } }),
      ];
    }
    return [
      text(
        `This is the InvestPro mock Omni. Try "Buy 1 AAPL at 150 limit" to get an order suggestion.`,
      ),
    ];
  }

  function newResponse({ threadId, userMessage, steps }) {
    const id = randomUUID();
    const response = {
      id,
      thread_id: threadId,
      status: "queued",
      content: { parts: [] },
      output_message_id: randomUUID(),
      output_message_seq: null,
      user_message_id: userMessage?.id ?? null,
      user_message_seq: userMessage?.seq ?? null,
      steps,
      step: 0,
    };
    omni().responses[id] = response;
    return response;
  }

  /** Creates the response(s) answering `message`; returns the one the client polls. */
  function startResponse(threadId, userMessage, accountId) {
    const scenario = getScenario().omni;
    const think = thinking("Reading your message and checking market data…");
    if (scenario === "interrupted") {
      return newResponse({
        threadId,
        userMessage,
        steps: [
          { status: "running", parts: [think] },
          {
            status: "failed",
            parts: [think],
            error: {
              code: "execution_interrupted",
              message: "The response was interrupted before it finished.",
            },
          },
        ],
      });
    }
    const final = answerParts(userMessage.content.parts[0].text, accountId);
    if (scenario === "steered") {
      const next = newResponse({
        threadId,
        userMessage,
        steps: [
          { status: "running", parts: [thinking("Picking up where I left off…")] },
          { status: "succeeded", parts: [think, ...final] },
        ],
      });
      return newResponse({
        threadId,
        userMessage,
        steps: [
          { status: "running", parts: [think] },
          {
            status: "steered",
            parts: [think, text("Let me look at that again…")],
            continued_in_response_id: next.id,
          },
        ],
      });
    }
    return newResponse({
      threadId,
      userMessage,
      steps: [
        { status: "running", parts: [think] },
        { status: "succeeded", parts: [think, ...final] },
      ],
    });
  }

  function publicResponse(r) {
    const out = {
      id: r.id,
      thread_id: r.thread_id,
      status: r.status,
      content: { parts: r.content.parts },
      output_message_id: r.output_message_id,
      output_message_seq: r.output_message_seq,
    };
    if (r.user_message_id) {
      out.user_message_id = r.user_message_id;
      out.user_message_seq = r.user_message_seq;
    }
    if (r.continued_in_response_id) out.continued_in_response_id = r.continued_in_response_id;
    if (r.error) out.error = r.error;
    return out;
  }

  function appendMessage(threadId, role, outcome, parts, id = randomUUID(), error = undefined) {
    const list = (omni().messages[threadId] ??= []);
    const message = {
      id,
      thread_id: threadId,
      seq: list.length + 1,
      role,
      outcome,
      content: { parts },
      created_at: nowTs(),
    };
    if (error) message.error = error;
    list.push(message);
    const thread = omni().threads.find((t) => t.id === threadId);
    if (thread) thread.updated_at = message.created_at;
    return message;
  }

  /** Moves a response to a terminal snapshot and records its assistant message. */
  function finish(r, snapshot) {
    r.status = snapshot.status;
    r.content = { parts: snapshot.parts };
    if (snapshot.error) r.error = snapshot.error;
    if (snapshot.continued_in_response_id) {
      r.continued_in_response_id = snapshot.continued_in_response_id;
    }
    const msg = appendMessage(
      r.thread_id,
      "ASSISTANT",
      OUTCOME[r.status] ?? "completed",
      r.status === "merged" ? [] : snapshot.parts,
      r.output_message_id,
      snapshot.error,
    );
    r.output_message_seq = msg.seq;
  }

  /** Returns the current snapshot, then advances one step. */
  function advance(r) {
    if (TERMINAL_RESPONSE.has(r.status)) return;
    const snapshot = r.steps[Math.min(r.step, r.steps.length - 1)];
    r.step += 1;
    if (TERMINAL_RESPONSE.has(snapshot.status)) {
      finish(r, snapshot);
    } else {
      r.status = snapshot.status;
      r.content = { parts: snapshot.parts };
    }
  }

  // -------------------------------------------------------------------------
  // Handlers
  // -------------------------------------------------------------------------

  function threadView(t) {
    return { id: t.id, title: t.title, created_at: t.created_at, updated_at: t.updated_at };
  }

  async function createThread(req, res) {
    const parsed = await readBody(req, res);
    if (!parsed.ok) return;
    const body = parsed.body ?? {};
    if (body.type === undefined) {
      sendApiError(
        res,
        422,
        "Failed to deserialize the JSON body into the target type: missing field `type`",
      );
      return;
    }
    if (body.type !== "instant" && body.type !== "deep_insights") {
      sendApiError(
        res,
        422,
        `unknown variant \`${body.type}\`, expected \`instant\` or \`deep_insights\``,
      );
      return;
    }
    if (body.type === "instant" && (typeof body.text !== "string" || body.text.trim() === "")) {
      sendApiError(res, 400, "text is required for instant mode");
      return;
    }
    if (body.type === "deep_insights") {
      sendApiError(res, 400, "deep_insights is not supported by the InvestPro mock");
      return;
    }
    const accountId = accountParam(body.account_id);
    if (!checkAccount(res, accountId)) return;
    const created = nowTs();
    const thread = {
      id: randomUUID(),
      title: body.text.length > 60 ? `${body.text.slice(0, 57)}…` : body.text,
      created_at: created,
      updated_at: created,
      account_id: accountId ?? null,
      capabilities: Array.isArray(body.capabilities) ? body.capabilities : [],
    };
    omni().threads.push(thread);
    const user = appendMessage(thread.id, "USER", "completed", [text(body.text)]);
    const response = startResponse(thread.id, user, thread.account_id);
    sendJson(
      res,
      200,
      envelope({
        response_id: response.id,
        thread_id: thread.id,
        user_message_id: user.id,
        user_message_seq: user.seq,
      }),
    );
  }

  async function createMessage(thread, req, res) {
    const parsed = await readBody(req, res);
    if (!parsed.ok) return;
    const body = parsed.body ?? {};
    if (typeof body.text !== "string") {
      sendApiError(
        res,
        422,
        "Failed to deserialize the JSON body into the target type: missing field `text`",
      );
      return;
    }
    const accountId = accountParam(body.account_id);
    if (!checkAccount(res, accountId)) return;
    // The first selected-account message links an unlinked thread; a link never changes.
    if (thread.account_id === null && accountId !== undefined) thread.account_id = accountId;
    const user = appendMessage(thread.id, "USER", "completed", [text(body.text)]);
    const response = startResponse(thread.id, user, thread.account_id);
    sendJson(
      res,
      200,
      envelope({
        response_id: response.id,
        thread_id: thread.id,
        user_message_id: user.id,
        user_message_seq: user.seq,
      }),
    );
  }

  function cancelResponse(r, res) {
    let target = r;
    // Cancelling a steered/merged response stops the one continuing its work.
    for (let hops = 0; hops < 20 && target.continued_in_response_id; hops += 1) {
      const next = omni().responses[target.continued_in_response_id];
      if (!next) break;
      target = next;
    }
    if (TERMINAL_RESPONSE.has(target.status)) {
      sendJson(res, 200, envelope({ canceled: false }));
      return;
    }
    finish(target, { status: "canceled", parts: target.content.parts });
    sendJson(res, 200, envelope({ canceled: true }));
  }

  async function feedback(messageId, req, res) {
    const parsed = await readBody(req, res);
    if (!parsed.ok) return;
    const body = parsed.body ?? {};
    const message = Object.values(omni().messages)
      .flat()
      .find((m) => m.id === messageId);
    if (!message) {
      sendApiError(res, 404, "Resource not found");
      return;
    }
    if (message.role !== "ASSISTANT") {
      sendApiError(res, 400, "Feedback is only valid for assistant messages");
      return;
    }
    if (!Number.isInteger(body.score) || ![-1, 0, 1, 2, 3, 4, 5].includes(body.score)) {
      sendApiError(res, 400, "score must be -1, 0, +1 or 1-5");
      return;
    }
    message.feedback = { score: body.score, comment: body.comment ?? null };
    sendJson(res, 200, envelope({ feedback_id: randomUUID(), created_at: nowTs() }));
  }

  function statusList(ids) {
    return ids.map((id) => ({
      account_id: id,
      enabled: omni().entitlements[id] === true,
      entitlement_code: OMNI_ENTITLEMENT,
    }));
  }

  /** Validates `{ account_ids, entitlement_codes }`; returns the ids or null (error sent). */
  function entitlementTargets(body, res) {
    const ids = body?.account_ids;
    const codes = body?.entitlement_codes;
    if (!Array.isArray(ids) || ids.length === 0 || !Array.isArray(codes) || codes.length === 0) {
      sendApiError(res, 400, "account_ids and entitlement_codes are required");
      return null;
    }
    if (codes.some((c) => c !== OMNI_ENTITLEMENT)) {
      sendApiError(res, 400, `Unknown entitlement code (expected ${OMNI_ENTITLEMENT})`);
      return null;
    }
    if (ids.some((id) => !accountIds().includes(id))) {
      sendApiError(
        res,
        403,
        "The caller does not have permission to execute the specified operation",
      );
      return null;
    }
    return ids;
  }

  async function grant(req, res) {
    const parsed = await readBody(req, res);
    if (!parsed.ok) return;
    const body = parsed.body ?? {};
    if (body.agreement_id !== OMNI_AGREEMENT.agreement_id) {
      sendApiError(res, 400, "Unknown or inactive agreement_id");
      return;
    }
    const ids = entitlementTargets(body, res);
    if (!ids) return;
    const grants = ids.map((id) => {
      omni().entitlements[id] = true;
      omni().grants[id] ??= {
        account_id: id,
        agreement_id: OMNI_AGREEMENT.agreement_id,
        entitlement_code: OMNI_ENTITLEMENT,
        entitlement_id: randomUUID(),
        granted_at: nowTs(),
      };
      return omni().grants[id];
    });
    sendJson(res, 200, envelope(grants));
  }

  async function optOut(req, res) {
    const parsed = await readBody(req, res);
    if (!parsed.ok) return;
    const ids = entitlementTargets(parsed.body ?? {}, res);
    if (!ids) return;
    for (const id of ids) {
      omni().entitlements[id] = false;
      delete omni().grants[id];
    }
    sendJson(res, 200, envelope(statusList(ids)));
  }

  /** Router. Returns true when the route was handled (possibly asynchronously). */
  function handle(method, segs, url, req, res) {
    if (segs[0] !== "v1" || segs[1] !== "omni-ai") return false;
    const params = url.searchParams;
    const rest = segs.slice(2).map((s) => decodeURIComponent(s));
    const route = rest.join("/");

    if (method === "GET" && route === "entitlement-agreements") {
      sendJson(res, 200, envelope([OMNI_AGREEMENT]));
      return true;
    }
    if (method === "GET" && route === "entitlement-status") {
      const accountId = accountParam(params.get("account_id") ?? undefined);
      if (!checkAccount(res, accountId)) return true;
      sendJson(res, 200, envelope(statusList(accountId ? [accountId] : accountIds())));
      return true;
    }
    if (method === "GET" && route === "entitlements") {
      const accountId = accountParam(params.get("account_id") ?? undefined);
      if (!checkAccount(res, accountId)) return true;
      const grants = Object.values(omni().grants).filter(
        (g) => accountId === undefined || g.account_id === accountId,
      );
      sendJson(res, 200, envelope(grants));
      return true;
    }
    if (method === "POST" && route === "entitlements") {
      void grant(req, res);
      return true;
    }
    if (method === "POST" && route === "entitlements/opt-out") {
      void optOut(req, res);
      return true;
    }

    if (rest[0] === "threads" && rest.length === 1) {
      if (method === "GET") {
        const accountId = accountParam(params.get("account_id") ?? undefined);
        if (!checkAccount(res, accountId)) return true;
        const threads = omni()
          .threads.filter((t) => t.account_id === (accountId ?? null))
          .sort((a, b) => b.updated_at.localeCompare(a.updated_at))
          .map(threadView);
        sendJson(res, 200, envelope(threads));
        return true;
      }
      if (method === "POST") {
        void createThread(req, res);
        return true;
      }
    }

    if (rest[0] === "threads" && rest.length >= 2) {
      const thread = omni().threads.find((t) => t.id === rest[1]);
      if (!thread) {
        sendApiError(res, 404, "Resource not found");
        return true;
      }
      if (rest.length === 2 && method === "GET") {
        sendJson(res, 200, envelope(threadView(thread)));
        return true;
      }
      if (rest.length === 3 && rest[2] === "messages" && method === "GET") {
        sendJson(res, 200, envelope(omni().messages[thread.id] ?? []));
        return true;
      }
      if (rest.length === 3 && rest[2] === "messages" && method === "POST") {
        void createMessage(thread, req, res);
        return true;
      }
      if (rest.length === 3 && rest[2] === "response" && method === "GET") {
        const active = Object.values(omni().responses).find(
          (r) => r.thread_id === thread.id && !TERMINAL_RESPONSE.has(r.status),
        );
        sendJson(res, 200, envelope(active ? publicResponse(active) : null));
        return true;
      }
    }

    if (rest[0] === "responses" && rest.length === 2) {
      const r = omni().responses[rest[1]];
      if (!r) {
        sendApiError(res, 404, "Resource not found");
        return true;
      }
      if (method === "GET") {
        // Each poll moves the script one step: running + thinking, then the final status.
        advance(r);
        sendJson(res, 200, envelope(publicResponse(r)));
        return true;
      }
      if (method === "DELETE") {
        cancelResponse(r, res);
        return true;
      }
    }

    if (
      rest[0] === "messages" &&
      rest.length === 3 &&
      rest[2] === "feedback" &&
      method === "POST"
    ) {
      void feedback(rest[1], req, res);
      return true;
    }

    // Anything else under /v1/omni-ai (e.g. GET /messages/{id}) goes to Prism.
    return false;
  }

  return { handle };
}
