// Stateful order, execution and position-instruction routes for the local mock
// (docs/TESTING.md §4, task P3-01). Node built-ins only.
//
// Shapes follow docs/clearstreet-openapi.yaml: `Order`, `OrderPreviewEntry`, `Execution`,
// `PositionInstruction`. Money and quantities stay decimal strings; arithmetic uses
// BigInt fixed-point (8 decimal places), never floats.

import { randomUUID } from "node:crypto";
import { setTimeout } from "node:timers";

// ---------------------------------------------------------------------------
// Fixed-point decimal helpers (scale 1e-8).
// ---------------------------------------------------------------------------

const SCALE = 8;
const ONE = 10n ** BigInt(SCALE);

/** Parses a plain decimal string ("120", "-40", "48.5") to scaled BigInt, or null. */
export function toUnits(value) {
  if (typeof value !== "string" || !/^-?\d+(\.\d+)?$/.test(value)) return null;
  const neg = value.startsWith("-");
  const [intPart, fracPart = ""] = (neg ? value.slice(1) : value).split(".");
  const units = BigInt(intPart) * ONE + BigInt(fracPart.slice(0, SCALE).padEnd(SCALE, "0"));
  return neg ? -units : units;
}

/** Formats scaled units: `dp` = fixed decimals (half-up), or omitted to strip zeros. */
export function fromUnits(units, dp) {
  const neg = units < 0n;
  let abs = neg ? -units : units;
  let out;
  if (dp === undefined) {
    const s = abs.toString().padStart(SCALE + 1, "0");
    const intPart = s.slice(0, -SCALE);
    const frac = s.slice(-SCALE).replace(/0+$/, "");
    out = frac ? `${intPart}.${frac}` : intPart;
  } else {
    const div = 10n ** BigInt(SCALE - dp);
    abs = (abs + div / 2n) / div;
    const s = abs.toString().padStart(dp + 1, "0");
    out = dp > 0 ? `${s.slice(0, -dp)}.${s.slice(-dp)}` : s;
  }
  return neg && /[1-9]/.test(out) ? `-${out}` : out;
}

const mul = (a, b) => (a * b) / ONE;
const div = (a, b) => (a * ONE) / b;
const abs = (a) => (a < 0n ? -a : a);
const money = (u) => fromUnits(u, 2);
const qty = (u) => fromUnits(u);

// ---------------------------------------------------------------------------
// Constants from the spec.
// ---------------------------------------------------------------------------

const ORDER_TYPES = [
  "MARKET",
  "LIMIT",
  "STOP",
  "STOP_LIMIT",
  "TRAILING_STOP",
  "TRAILING_STOP_LIMIT",
];
const TIME_IN_FORCE = [
  "DAY",
  "GOOD_TILL_CANCEL",
  "IMMEDIATE_OR_CANCEL",
  "FILL_OR_KILL",
  "GOOD_TILL_DATE",
  "AT_OPEN",
  "AT_CLOSE",
];
const SIDES = ["BUY", "SELL"];
const INSTRUCTION_TYPES = ["EXERCISE", "DO_NOT_EXERCISE", "CONTRARY_EXERCISE"];
/** Statuses after which an order can no longer be replaced, cancelled or filled. */
const TERMINAL = new Set([
  "FILLED",
  "CANCELED",
  "REJECTED",
  "EXPIRED",
  "REPLACED",
  "DONE_FOR_DAY",
  "STOPPED",
]);
/** Preview/fill reference price when an order has no limit price (TESTING.md §4). */
const DEFAULT_PRICE = toUnits("100.00");
const OPTION_MULTIPLIER = toUnits("100");
const RISK_DOMAIN = "com.clearstreet.oems.risk";
const EXERCISE_DOMAIN = "com.clearstreet.oems.exercise";

/** Current time in the spec's nanosecond timestamp format (millisecond precision). */
function nowIso() {
  return new Date().toISOString().replace(/\.(\d{3})Z$/, ".$1000000Z");
}

const isOpen = (order) => !TERMINAL.has(order.status);

/**
 * Builds the order routes. `ctx` supplies the shared response helpers and live state /
 * scenario getters from `createMockHandler`.
 */
export function createOrderRoutes(ctx) {
  const { getState, getScenario, holdMs, envelope, sendJson, sendApiError, readJsonBody } = ctx;

  // -------------------------------------------------------------------------
  // Shared lookups.
  // -------------------------------------------------------------------------

  /**
   * Seeded instrument or option-chain contract by UUID or exact symbol (OSI symbols keep
   * their spaces), normalised to include `underlying_instrument_id` for options.
   */
  function findInstrument(ref) {
    if (typeof ref !== "string" || ref === "") return null;
    const state = getState();
    const instruments = [...state.instruments, ...state.marketInstruments];
    const contract = state.optionContracts.find((c) => c.id === ref || c.symbol === ref);
    const inst = instruments.find((i) => i.id === ref) ?? instruments.find((i) => i.symbol === ref);
    if (inst) {
      return { ...inst, underlying_instrument_id: contract?.underlying_instrument_id ?? null };
    }
    if (contract) {
      return {
        id: contract.id,
        symbol: contract.symbol,
        instrument_type: "OPTION",
        venue: "OPRA",
        underlying_instrument_id: contract.underlying_instrument_id ?? null,
      };
    }
    return null;
  }

  /** Copy of an internal execution without the `account_id` bookkeeping field. */
  function publicExecution(e) {
    const out = { ...e };
    delete out.account_id;
    return out;
  }

  function multiplierFor(inst) {
    return inst?.instrument_type === "OPTION" ? OPTION_MULTIPLIER : ONE;
  }

  /** Reference price: last trade from the seeded snapshot, else 100.00. */
  function referencePrice(inst) {
    const last = inst ? getState().snapshots[inst.id]?.last_trade?.price : undefined;
    return toUnits(last ?? "") ?? DEFAULT_PRICE;
  }

  function accountOrders(accountId) {
    return getState().orders.filter((o) => o.account_id === accountId);
  }

  /** `id` always matches; `client_order_id` only while the order is open (spec). */
  function findOrderForPath(accountId, ref) {
    const orders = accountOrders(accountId);
    return (
      orders.find((o) => o.id === ref) ??
      orders.find((o) => o.client_order_id === ref && isOpen(o)) ??
      null
    );
  }

  function notFoundOrder(res, ref, accountId) {
    sendApiError(res, 404, `Order ${ref} not found for account ${accountId}`);
  }

  async function readBody(req, res) {
    try {
      return { ok: true, body: await readJsonBody(req) };
    } catch (err) {
      sendApiError(res, 400, `Failed to parse the request body as JSON: ${err.message}`);
      return { ok: false };
    }
  }

  /** Never answers; destroys the socket after `holdMs` (the `timeout` scenarios). */
  function hold(res) {
    const timer = setTimeout(() => res.destroy?.(), holdMs);
    timer.unref?.();
  }

  // -------------------------------------------------------------------------
  // Request validation (mirrors the spec's 422 deserialisation and 400 checks).
  // -------------------------------------------------------------------------

  /** Returns `{ status, message }` for an invalid NewOrderRequest, or null. */
  function validateNewOrder(o, index) {
    if (o === null || typeof o !== "object" || Array.isArray(o)) {
      return {
        status: 422,
        message: `Failed to deserialize the JSON body into the target type: [${index}]: expected an object`,
      };
    }
    for (const field of ["side", "quantity", "order_type", "time_in_force"]) {
      if (o[field] === undefined || o[field] === null) {
        return {
          status: 422,
          message: `Failed to deserialize the JSON body into the target type: [${index}]: missing field \`${field}\``,
        };
      }
    }
    const enums = [
      ["side", SIDES],
      ["order_type", ORDER_TYPES],
      ["time_in_force", TIME_IN_FORCE],
    ];
    for (const [field, allowed] of enums) {
      if (!allowed.includes(o[field])) {
        return {
          status: 422,
          message: `Failed to deserialize the JSON body into the target type: [${index}].${field}: unknown variant \`${o[field]}\``,
        };
      }
    }
    for (const field of [
      "quantity",
      "limit_price",
      "stop_price",
      "trailing_offset",
      "limit_offset",
    ]) {
      if (o[field] !== undefined && o[field] !== null && toUnits(o[field]) === null) {
        return {
          status: 422,
          message: `Failed to deserialize the JSON body into the target type: [${index}].${field}: invalid decimal`,
        };
      }
    }
    if (toUnits(o.quantity) <= 0n) {
      return { status: 400, message: "Order quantity must be greater than zero" };
    }
    if (!o.symbol && !o.instrument_id) {
      return { status: 400, message: "Either `symbol` or `instrument_id` must be provided" };
    }
    if (["LIMIT", "STOP_LIMIT"].includes(o.order_type) && !o.limit_price) {
      return { status: 400, message: `limit_price is required for ${o.order_type} orders` };
    }
    if (["STOP", "STOP_LIMIT"].includes(o.order_type) && !o.stop_price) {
      return { status: 400, message: `stop_price is required for ${o.order_type} orders` };
    }
    if (o.order_type.startsWith("TRAILING") && !o.trailing_offset) {
      return { status: 400, message: `trailing_offset is required for ${o.order_type} orders` };
    }
    if (o.time_in_force === "GOOD_TILL_DATE" && !o.expires_at) {
      return {
        status: 400,
        message: "expires_at is required when time_in_force is GOOD_TILL_DATE",
      };
    }
    if (typeof o.id === "string" && o.id.length > 64) {
      return {
        status: 422,
        message: `Failed to deserialize the JSON body into the target type: [${index}].id: longer than 64 characters`,
      };
    }
    return null;
  }

  /** Validates a batch body (non-empty array, unique ids). Sends the error and returns false. */
  function validateBatch(body, res, { requireIds }) {
    if (!Array.isArray(body)) {
      sendApiError(
        res,
        422,
        "Failed to deserialize the JSON body into the target type: expected a sequence",
      );
      return false;
    }
    if (body.length === 0) {
      sendApiError(res, 400, "Request must contain at least one order");
      return false;
    }
    for (let i = 0; i < body.length; i += 1) {
      const problem = validateNewOrder(body[i], i);
      if (problem) {
        sendApiError(res, problem.status, problem.message);
        return false;
      }
    }
    const ids = body.map((o) => o.id).filter((id) => typeof id === "string" && id !== "");
    if (requireIds && body.length > 1 && ids.length !== body.length) {
      sendApiError(
        res,
        400,
        "Every order must carry an `id` when the batch has more than one order",
      );
      return false;
    }
    if (new Set(ids).size !== ids.length) {
      sendApiError(res, 400, "Order ids must be unique within the request");
      return false;
    }
    return true;
  }

  // -------------------------------------------------------------------------
  // Orders.
  // -------------------------------------------------------------------------

  function buildOrder(accountId, req) {
    const inst = findInstrument(req.instrument_id ?? req.symbol);
    const ts = nowIso();
    const order = {
      account_id: accountId,
      average_fill_price: null,
      client_order_id: typeof req.id === "string" && req.id !== "" ? req.id : randomUUID(),
      created_at: ts,
      details: [],
      expires_at: req.expires_at ?? null,
      extended_hours: req.extended_hours ?? false,
      filled_quantity: "0",
      id: randomUUID(),
      instrument_id: inst?.id ?? null,
      instrument_type: inst?.instrument_type ?? null,
      leaves_quantity: qty(toUnits(req.quantity)),
      limit_offset: req.limit_offset ?? null,
      limit_price: req.limit_price ?? null,
      order_type: req.order_type,
      quantity: req.quantity,
      side: req.side,
      status: "NEW",
      stop_price: req.stop_price ?? null,
      // Exact symbol as sent (OSI symbols keep their spaces).
      symbol: inst?.symbol ?? req.symbol ?? null,
      time_in_force: req.time_in_force,
      trailing_offset: req.trailing_offset ?? null,
      trailing_offset_type: req.trailing_offset_type ?? null,
      underlying_instrument_id: inst?.underlying_instrument_id ?? null,
      underlying_instrument_type: inst?.underlying_instrument_id ? "COMMON_STOCK" : null,
      updated_at: ts,
      venue: inst?.instrument_type === "OPTION" ? "OPRA" : (inst?.venue ?? "XNAS"),
    };
    if (req.strategy) order.strategy = req.strategy;
    if (!inst) {
      // Unknown symbol: the engine accepts the request but rejects the order.
      order.status = "REJECTED";
      order.leaves_quantity = "0";
      order.details = [`Security not found: ${req.instrument_id ?? req.symbol}`];
    }
    return order;
  }

  // POST /v1/accounts/{id}/orders
  async function submitOrders(accountId, req, res) {
    const parsed = await readBody(req, res);
    if (!parsed.ok) return;
    const body = parsed.body;
    const scenario = getScenario();

    if (scenario.submit === "status_422") {
      sendApiError(
        res,
        422,
        "Failed to deserialize the JSON body into the target type: [0]: missing field `order_type` at line 1 column 1 (mock status_422 scenario)",
      );
      return;
    }
    if (!validateBatch(body, res, { requireIds: false })) return;

    const existing = new Set(accountOrders(accountId).map((o) => o.client_order_id));
    const dup = body.find((o) => typeof o.id === "string" && existing.has(o.id));
    if (dup) {
      sendApiError(res, 400, `Duplicate order id: ${dup.id}`);
      return;
    }

    const orders = body.map((o) => buildOrder(accountId, o));

    if (scenario.submit === "risk_reject_first") {
      const [first, ...rest] = orders;
      getState().orders.push(...rest);
      sendApiError(res, 400, "Risk check failed", [
        {
          description: "Buying Power: required > available",
          subject: `order:${first.client_order_id}`,
          type: "BUYING_POWER",
        },
        {
          domain: RISK_DOMAIN,
          metadata: {
            account_id: String(accountId),
            order_id: first.client_order_id,
            side: first.side === "BUY" ? "Buy" : "Sell",
            symbol: first.symbol ?? "",
          },
          reason: "BUYING_POWER",
        },
      ]);
      return;
    }

    getState().orders.push(...orders);

    if (scenario.submit === "timeout") {
      hold(res);
      return;
    }
    if (scenario.submit === "drop") {
      res.destroy?.();
      return;
    }
    sendJson(res, 200, envelope(orders));
  }

  // GET /v1/accounts/{id}/orders
  function listOrders(accountId, params, res, getListParam) {
    let orders = accountOrders(accountId);
    const statuses = getListParam(params, "status");
    if (statuses.length > 0) orders = orders.filter((o) => statuses.includes(o.status));
    const ids = getListParam(params, "order_ids");
    if (ids.length > 0) {
      orders = orders.filter((o) => ids.includes(o.id) || ids.includes(o.client_order_id));
    }
    const symbol = params.get("symbol");
    if (symbol) orders = orders.filter((o) => o.symbol === symbol);
    const instruments = getListParam(params, "instrument_ids");
    if (instruments.length > 0) {
      orders = orders.filter(
        (o) => instruments.includes(o.instrument_id) || instruments.includes(o.symbol),
      );
    }
    const type = params.get("instrument_type");
    if (type) orders = orders.filter((o) => o.instrument_type === type);
    sendJson(res, 200, envelope(orders));
  }

  // PATCH /v1/accounts/{id}/orders/{order_id}
  async function replaceOrder(accountId, ref, req, res) {
    const parsed = await readBody(req, res);
    if (!parsed.ok) return;
    const body = parsed.body;
    const order = findOrderForPath(accountId, ref);
    if (!order || !isOpen(order)) {
      notFoundOrder(res, ref, accountId);
      return;
    }
    const fields = [
      "quantity",
      "limit_price",
      "stop_price",
      "trailing_offset",
      "limit_offset",
      "trailing_offset_type",
    ];
    const given = fields.filter((f) => body?.[f] !== undefined && body[f] !== null);
    if (given.length === 0) {
      sendApiError(res, 400, "At least one field must be provided");
      return;
    }
    for (const f of given) {
      if (f !== "trailing_offset_type" && toUnits(body[f]) === null) {
        sendApiError(
          res,
          422,
          `Failed to deserialize the JSON body into the target type: ${f}: invalid decimal`,
        );
        return;
      }
    }
    if (body.quantity !== undefined && body.quantity !== null) {
      const newQty = toUnits(body.quantity);
      if (newQty <= toUnits(order.filled_quantity)) {
        sendApiError(res, 400, "New quantity must be greater than the filled quantity");
        return;
      }
      order.leaves_quantity = qty(newQty - toUnits(order.filled_quantity));
    }
    for (const f of given) order[f] = body[f];
    order.status = toUnits(order.filled_quantity) > 0n ? "PARTIALLY_FILLED" : "NEW";
    order.updated_at = nowIso();
    sendJson(res, 200, envelope(order));
  }

  function cancel(order) {
    order.status = "CANCELED";
    order.leaves_quantity = "0";
    order.updated_at = nowIso();
  }

  // DELETE /v1/accounts/{id}/orders/{order_id}
  function cancelOrder(accountId, ref, res) {
    const order = findOrderForPath(accountId, ref);
    if (!order) {
      notFoundOrder(res, ref, accountId);
      return;
    }
    if (!isOpen(order)) {
      sendApiError(res, 400, `Order ${order.id} is ${order.status} and cannot be canceled`);
      return;
    }
    cancel(order);
    sendJson(res, 200, envelope(order));
  }

  // DELETE /v1/accounts/{id}/orders (cancel all open, with the spec's filters)
  function cancelAll(accountId, params, res, getListParam) {
    let orders = accountOrders(accountId).filter(isOpen);
    const side = params.get("side");
    if (side) orders = orders.filter((o) => o.side === side);
    const type = params.get("type");
    if (type) orders = orders.filter((o) => o.order_type === type);
    const instType = params.get("instrument_type");
    if (instType) orders = orders.filter((o) => o.instrument_type === instType);
    const instruments = getListParam(params, "instrument_ids");
    if (instruments.length > 0) {
      orders = orders.filter(
        (o) => instruments.includes(o.instrument_id) || instruments.includes(o.symbol),
      );
    }
    if (orders.length === 0) {
      sendApiError(res, 404, "No orders match the specified filters");
      return;
    }
    orders.forEach(cancel);
    sendJson(res, 200, envelope(orders));
  }

  // -------------------------------------------------------------------------
  // Preview.
  // -------------------------------------------------------------------------

  function delta(before, change) {
    return { after: money(before + change), before: money(before), change: money(change) };
  }

  function previewOne(accountId, o) {
    const inst = findInstrument(o.instrument_id ?? o.symbol);
    if (!inst) {
      return {
        error: { code: 400, message: `Security not found: ${o.instrument_id ?? o.symbol}` },
      };
    }
    const state = getState();
    const balances = state.balances[accountId] ?? {};
    const md = balances.margin_details ?? {};
    const quantity = toUnits(o.quantity);
    const price = toUnits(o.limit_price ?? "") ?? DEFAULT_PRICE;
    const gross = mul(quantity, price);
    const isMargin = balances.margin_type && balances.margin_type !== "NONE";
    // Reg-T: 50% initial, 25% maintenance; cash accounts need the full amount.
    const initial = isMargin ? gross / 2n : gross;
    const maintenance = isMargin ? gross / 4n : gross;
    const units = (v) => toUnits(v ?? "0") ?? 0n;
    const held = state.positions[accountId]?.find((p) => p.instrument_id === inst.id);
    const before = toUnits(held?.quantity ?? "0");
    const signed = o.side === "BUY" ? quantity : -quantity;
    return {
      preview: {
        account_id: accountId,
        amount: { gross_amount: money(gross), net_amount: money(gross) },
        buying_power: delta(units(balances.buying_power), -gross),
        currency: balances.currency ?? "USD",
        equity: delta(units(balances.equity), 0n),
        errors: [],
        margin_details: {
          initial_margin_excess: delta(units(md.initial_margin_excess), -initial),
          initial_margin_requirement: delta(units(md.initial_margin_requirement), initial),
          maintenance_margin_excess: delta(units(md.maintenance_margin_excess), -maintenance),
          maintenance_margin_requirement: delta(
            units(md.maintenance_margin_requirement),
            maintenance,
          ),
          overnight_margin_excess: delta(units(md.overnight_margin_excess), -initial),
          overnight_margin_requirement: delta(units(md.overnight_margin_requirement), initial),
        },
        positions: [
          {
            instrument_id: inst.id,
            quantity: { after: qty(before + signed), before: qty(before), change: qty(signed) },
            symbol: inst.symbol,
          },
        ],
      },
    };
  }

  // POST /v1/accounts/{id}/orders/preview
  async function previewOrders(accountId, req, res) {
    const parsed = await readBody(req, res);
    if (!parsed.ok) return;
    if (!validateBatch(parsed.body, res, { requireIds: true })) return;
    const entries = parsed.body.map((o) => ({ id: o.id ?? null, ...previewOne(accountId, o) }));
    sendJson(res, 200, envelope(entries));
  }

  // -------------------------------------------------------------------------
  // Executions and fills.
  // -------------------------------------------------------------------------

  function listExecutions(accountId, params, res, getListParam) {
    let execs = getState().executions.filter((e) => e.account_id === accountId);
    const orderIds = getListParam(params, "order_ids");
    if (orderIds.length > 0) execs = execs.filter((e) => orderIds.includes(e.order_id));
    const instruments = getListParam(params, "instrument_ids");
    if (instruments.length > 0) {
      execs = execs.filter(
        (e) => instruments.includes(e.instrument_id) || instruments.includes(e.symbol),
      );
    }
    sendJson(res, 200, envelope(execs.map(publicExecution)));
  }

  /** Applies a signed fill to the account's position for `inst` (creates/removes rows). */
  function applyToPosition(accountId, inst, signedQty, price) {
    const state = getState();
    const list = (state.positions[accountId] ??= []);
    const mult = multiplierFor(inst);
    let pos = list.find((p) => p.instrument_id === inst.id);
    const oldQty = toUnits(pos?.quantity ?? "0");
    const newQty = oldQty + signedQty;
    if (newQty === 0n) {
      if (pos) state.positions[accountId] = list.filter((p) => p !== pos);
      return;
    }
    let avg;
    if (oldQty === 0n || oldQty > 0n !== newQty > 0n) {
      avg = price; // opened or flipped
    } else if (abs(newQty) > abs(oldQty)) {
      const oldAvg = toUnits(pos.avg_price);
      avg = div(mul(abs(oldQty), oldAvg) + mul(abs(signedQty), price), abs(newQty));
    } else {
      avg = toUnits(pos.avg_price); // reduced
    }
    if (!pos) {
      pos = {
        account_id: accountId,
        instrument_id: inst.id,
        instrument_type: inst.instrument_type,
        symbol: inst.symbol,
        closing_price: null,
        closing_price_date: null,
        daily_realized_pnl: "0.00",
        daily_unrealized_pnl: "0.00",
        daily_unrealized_pnl_pct: "0.0000",
      };
      if (inst.underlying_instrument_id) {
        pos.underlying_instrument_id = inst.underlying_instrument_id;
        pos.underlying_instrument_type = "COMMON_STOCK";
      }
      list.push(pos);
    }
    const mark = toUnits(pos.instrument_price ?? "") ?? price;
    const costBasis = mul(mul(newQty, avg), mult);
    const marketValue = mul(mul(newQty, mark), mult);
    const pnl = marketValue - costBasis;
    Object.assign(pos, {
      position_type: newQty > 0n ? "LONG" : "SHORT",
      quantity: qty(newQty),
      available_quantity: qty(abs(newQty)),
      avg_price: fromUnits(avg, 2),
      cost_basis: money(costBasis),
      instrument_price: money(mark),
      market_value: money(marketValue),
      unrealized_pnl: money(pnl),
      unrealized_pnl_pct:
        costBasis === 0n ? "0.0000" : fromUnits(div(pnl * 100n, abs(costBasis)), 4),
    });
  }

  // POST /__mock/fill  body { client_order_id | order_id, quantity?, price? }
  async function fill(req, res) {
    const parsed = await readBody(req, res);
    if (!parsed.ok) return;
    const body = parsed.body ?? {};
    const ref = body.client_order_id ?? body.order_id;
    if (typeof ref !== "string" || ref === "") {
      sendApiError(res, 400, "client_order_id (or order_id) is required.");
      return;
    }
    const state = getState();
    const order =
      state.orders.find((o) => o.client_order_id === ref) ?? state.orders.find((o) => o.id === ref);
    if (!order) {
      sendApiError(res, 404, `No order with client_order_id or id ${ref}.`);
      return;
    }
    if (!isOpen(order)) {
      sendApiError(res, 400, `Order ${ref} is ${order.status} and cannot be filled.`);
      return;
    }
    const leaves = toUnits(order.leaves_quantity);
    const fillQty = body.quantity === undefined ? leaves : toUnits(body.quantity);
    if (fillQty === null || fillQty <= 0n || fillQty > leaves) {
      sendApiError(
        res,
        400,
        `quantity must be a decimal string > 0 and <= leaves_quantity (${order.leaves_quantity}).`,
      );
      return;
    }
    const inst = findInstrument(order.instrument_id);
    const price =
      toUnits(body.price ?? "") ?? toUnits(order.limit_price ?? "") ?? referencePrice(inst);

    const filledBefore = toUnits(order.filled_quantity);
    const filled = filledBefore + fillQty;
    const prevAvg = toUnits(order.average_fill_price ?? "") ?? 0n;
    const avg = div(mul(filledBefore, prevAvg) + mul(fillQty, price), filled);
    const ts = nowIso();
    Object.assign(order, {
      filled_quantity: qty(filled),
      leaves_quantity: qty(leaves - fillQty),
      average_fill_price: fromUnits(avg, 2),
      status: leaves - fillQty === 0n ? "FILLED" : "PARTIALLY_FILLED",
      updated_at: ts,
    });

    const execution = {
      account_id: order.account_id,
      id: randomUUID(),
      instrument_id: order.instrument_id,
      order_id: order.id,
      price: fromUnits(price, 2),
      quantity: qty(fillQty),
      side: order.side,
      symbol: order.symbol,
      transaction_time: ts,
      underlying_instrument_id: order.underlying_instrument_id,
      underlying_instrument_type: order.underlying_instrument_type,
      venue: order.venue,
    };
    state.executions.push(execution);
    if (inst)
      applyToPosition(order.account_id, inst, order.side === "BUY" ? fillQty : -fillQty, price);

    sendJson(res, 200, { ok: true, order, execution: publicExecution(execution) });
  }

  // -------------------------------------------------------------------------
  // Position instructions.
  // -------------------------------------------------------------------------

  function rejectRow(row, reason, description, metadata = {}) {
    return {
      ...row,
      rejection: { description, domain: EXERCISE_DOMAIN, metadata, reason },
      rejection_reason: description,
      status: "REJECTED",
    };
  }

  // POST /v1/accounts/{id}/positions/instructions
  async function submitInstructions(accountId, req, res) {
    const parsed = await readBody(req, res);
    if (!parsed.ok) return;
    const body = parsed.body;
    if (!Array.isArray(body) || body.length === 0) {
      sendApiError(res, 400, "Request must be a non-empty array of instructions");
      return;
    }
    for (let i = 0; i < body.length; i += 1) {
      const it = body[i];
      for (const field of ["instruction_type", "instrument_id", "quantity"]) {
        if (it?.[field] === undefined || it?.[field] === null) {
          sendApiError(
            res,
            422,
            `Failed to deserialize the JSON body into the target type: [${i}]: missing field \`${field}\``,
          );
          return;
        }
      }
      if (!INSTRUCTION_TYPES.includes(it.instruction_type)) {
        sendApiError(
          res,
          422,
          `Failed to deserialize the JSON body into the target type: [${i}].instruction_type: unknown variant \`${it.instruction_type}\``,
        );
        return;
      }
      if (toUnits(it.quantity) === null || toUnits(it.quantity) <= 0n) {
        sendApiError(res, 400, `[${i}].quantity must be a positive number of contracts`);
        return;
      }
      const inst = findInstrument(it.instrument_id);
      if (!inst || inst.instrument_type !== "OPTION") {
        sendApiError(res, 404, `Instrument not found: ${it.instrument_id}`);
        return;
      }
    }

    const state = getState();
    const scenario = getScenario();
    const ts = nowIso();
    const rows = body.map((it) => {
      const inst = findInstrument(it.instrument_id);
      return {
        accepted_quantity: null,
        account_id: accountId,
        client_instruction_id: it.client_instruction_id || randomUUID(),
        created_at: ts,
        id: randomUUID(),
        instruction_type: it.instruction_type,
        instrument_id: inst.id,
        quantity: it.quantity,
        rejection: null,
        rejection_reason: null,
        status: "SENT",
        symbol: inst.symbol,
        underlying_instrument_id: inst.underlying_instrument_id ?? null,
        updated_at: ts,
      };
    });

    const mine = state.instructions.filter((x) => x.account_id === accountId);
    const decided = rows.map((row) => {
      const existing = mine.find((x) => x.client_instruction_id === row.client_instruction_id);
      if (scenario.instruction === "reject_duplicate" || existing) {
        const existingId = existing?.id ?? randomUUID();
        return rejectRow(
          row,
          "DUPLICATE_INSTRUCTION",
          `Duplicate exercise instruction; existing_id=${existingId}`,
          {
            existing_id: existingId,
          },
        );
      }
      const held = state.positions[accountId]?.find((p) => p.instrument_id === row.instrument_id);
      const available = toUnits(held?.available_quantity ?? "0");
      if (row.instruction_type !== "CONTRARY_EXERCISE" && toUnits(row.quantity) > available) {
        return rejectRow(
          row,
          "INSUFFICIENT_POSITION",
          "The position instruction quantity is greater than available position quantity.",
          { available: qty(available), requested: row.quantity },
        );
      }
      return row;
    });

    // Only accepted rows are persisted (spec: rejections surface only in the POST response).
    const accepted = decided.filter((r) => r.status === "SENT");
    state.instructions.push(...accepted);

    if (scenario.instruction === "timeout") {
      hold(res);
      return;
    }
    const rejected = decided.filter((r) => r.status === "REJECTED");
    if (rejected.length === 0) {
      sendJson(res, 200, envelope(decided));
      return;
    }
    const allDup = rejected.every((r) => r.rejection.reason === "DUPLICATE_INSTRUCTION");
    const summary = {
      code: allDup ? 409 : 400,
      message: allDup ? "Duplicate exercise instruction" : rejected[0].rejection_reason,
    };
    if (accepted.length > 0) {
      sendJson(res, 207, envelope(decided, summary));
      return;
    }
    sendJson(res, summary.code, envelope(decided, summary));
  }

  // GET /v1/accounts/{id}/positions/instructions
  function listInstructions(accountId, params, res) {
    let rows = getState().instructions.filter((x) => x.account_id === accountId);
    const instRef = params.get("instrument_id");
    if (instRef) {
      const inst = findInstrument(instRef);
      rows = rows.filter((x) => x.instrument_id === inst?.id);
    }
    const underRef = params.get("underlying_instrument_id");
    if (underRef) {
      const under = findInstrument(underRef);
      rows = rows.filter((x) => x.underlying_instrument_id === under?.id);
    }
    sendJson(res, 200, envelope(rows));
  }

  // DELETE /v1/accounts/{id}/positions/instructions/{instruction_id}
  function cancelInstruction(accountId, ref, res) {
    const row = getState().instructions.find((x) => x.account_id === accountId && x.id === ref);
    if (!row) {
      sendApiError(res, 404, `Position instruction ${ref} not found for account ${accountId}`);
      return;
    }
    if (row.status === "SENT") {
      row.status = "CANCEL_REQUESTED";
      row.updated_at = nowIso();
    }
    sendJson(res, 200, envelope(row));
  }

  // -------------------------------------------------------------------------
  // Router. Returns true when the route was handled (possibly asynchronously).
  // -------------------------------------------------------------------------

  function handle(method, segs, url, req, res, { parseAccountId, getListParam }) {
    if (segs[0] !== "v1" || segs[1] !== "accounts" || segs.length < 4) return false;
    const resource = segs[3];
    const isOrders = resource === "orders";
    const isExec = resource === "executions" && segs.length === 4;
    const isInstr = resource === "positions" && segs[4] === "instructions";
    if (!isOrders && !isExec && !isInstr) return false;

    const accountId = parseAccountId(segs[2]);
    if (accountId === null || !getState().accounts.some((a) => a.id === accountId)) {
      sendApiError(res, 404, `Account ${segs[2]} not found.`);
      return true;
    }
    const params = url.searchParams;
    const tail = segs.length > (isInstr ? 5 : 4) ? decodeURIComponent(segs[isInstr ? 5 : 4]) : null;

    if (isExec && method === "GET") {
      listExecutions(accountId, params, res, getListParam);
      return true;
    }
    if (isOrders && segs.length === 4 && method === "POST") {
      void submitOrders(accountId, req, res);
      return true;
    }
    if (isOrders && segs.length === 4 && method === "GET") {
      listOrders(accountId, params, res, getListParam);
      return true;
    }
    if (isOrders && segs.length === 4 && method === "DELETE") {
      cancelAll(accountId, params, res, getListParam);
      return true;
    }
    if (isOrders && segs.length === 5 && tail === "preview" && method === "POST") {
      void previewOrders(accountId, req, res);
      return true;
    }
    if (isOrders && segs.length === 5 && tail !== "preview") {
      if (method === "GET") {
        const order = findOrderForPath(accountId, tail);
        if (order) sendJson(res, 200, envelope(order));
        else notFoundOrder(res, tail, accountId);
        return true;
      }
      if (method === "PATCH") {
        void replaceOrder(accountId, tail, req, res);
        return true;
      }
      if (method === "DELETE") {
        cancelOrder(accountId, tail, res);
        return true;
      }
    }
    if (isInstr && segs.length === 5 && method === "POST") {
      void submitInstructions(accountId, req, res);
      return true;
    }
    if (isInstr && segs.length === 5 && method === "GET") {
      listInstructions(accountId, params, res);
      return true;
    }
    if (isInstr && segs.length === 6 && method === "DELETE") {
      cancelInstruction(accountId, tail, res);
      return true;
    }
    sendApiError(res, 405, `Method ${method} not allowed on /${segs.join("/")}`);
    return true;
  }

  return { handle, fill };
}
