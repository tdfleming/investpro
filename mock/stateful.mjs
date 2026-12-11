// Local stateful mock server sitting in front of Prism (docs/TESTING.md §4).
// Uses Node built-ins only (no external dependencies).
//
// Listens on http://127.0.0.1:4011 by default and proxies unhandled paths to Prism on
// http://127.0.0.1:4010. Order, execution and position-instruction routes live in
// ./orders.mjs (task P3-01), Omni AI routes in ./omni.mjs (Phase 4), the fake
// coach endpoint (/coach/*, docs/TESTING.md §7.2) in ./coach.mjs; scenarios are switched with POST /__mock/scenario.

import http from "node:http";
import { Buffer } from "node:buffer";
import { randomUUID } from "node:crypto";
import { fileURLToPath } from "node:url";

import { COACH_SCENARIOS, SLOW_HOLD_MS, createCoachRoutes, injectionNews } from "./coach.mjs";
import { addExpiringOption } from "./expiring.mjs";
import { createMarketsRoutes } from "./markets.mjs";
import { OMNI_SCENARIOS, createOmniRoutes } from "./omni.mjs";
import { createOrderRoutes } from "./orders.mjs";
import { createScreenerRoutes } from "./screeners.mjs";
import { PRICE_SCENARIOS, setPriceFromBody, stepPrices } from "./prices.mjs";
import { createSeedState } from "./seed.mjs";

const DEFAULT_PORT = 4011;
const DEFAULT_HOST = "127.0.0.1";
const DEFAULT_PRISM_URL = "http://127.0.0.1:4010";

function envelope(data, error = null) {
  return {
    data,
    error,
    metadata: {
      request_id: randomUUID(),
    },
  };
}

function sendJson(res, status, payload) {
  const body = JSON.stringify(payload);
  res.writeHead(status, {
    "content-type": "application/json; charset=utf-8",
    "content-length": String(Buffer.byteLength(body, "utf8")),
  });
  res.end(body);
}

function sendApiError(res, status, message, details = undefined) {
  const err = details ? { code: status, message, details } : { code: status, message };
  sendJson(res, status, envelope(null, err));
}

/** Seconds sent in `Retry-After` by the `rateLimit` scenario (docs/TESTING.md §4). */
export const RATE_LIMIT_RETRY_AFTER_SECS = 5;

function sendRateLimited(res) {
  const body = JSON.stringify(
    envelope(null, { code: 429, message: "Too many requests (mock rateLimit scenario)." }),
  );
  res.writeHead(429, {
    "content-type": "application/json; charset=utf-8",
    "content-length": String(Buffer.byteLength(body, "utf8")),
    "retry-after": String(RATE_LIMIT_RETRY_AFTER_SECS),
  });
  res.end(body);
}

function readJsonBody(req) {
  return new Promise((resolve, reject) => {
    let raw = "";
    req.on("data", (chunk) => {
      raw += chunk;
    });
    req.on("end", () => {
      if (!raw.trim()) {
        resolve({});
        return;
      }
      try {
        resolve(JSON.parse(raw));
      } catch (err) {
        reject(err);
      }
    });
    req.on("error", reject);
  });
}

function hasBearerAuth(headers) {
  const raw = headers.authorization;
  if (typeof raw !== "string") return false;
  const match = /^Bearer\s+(\S+)$/i.exec(raw.trim());
  return match !== null;
}

/** Collects comma-separated and repeated query values, e.g. ?instrument_ids=a,b&instrument_ids=c */
/** A copy of `snap` whose quote's present bid/ask carry `at` as their timestamps. */
function withQuoteTime(snap, at) {
  const q = snap.last_quote;
  if (!q) return snap;
  return {
    ...snap,
    last_quote: {
      ...q,
      ...(q.bid != null ? { bid_timestamp: at } : {}),
      ...(q.ask != null ? { ask_timestamp: at } : {}),
    },
  };
}

function getListParam(searchParams, key) {
  const raw = searchParams.getAll(key);
  if (raw.length === 0) return [];
  return raw
    .flatMap((v) => v.split(","))
    .map((v) => v.trim())
    .filter(Boolean);
}

function parseAccountId(segment) {
  if (!/^\d+$/.test(segment)) return null;
  const id = Number.parseInt(segment, 10);
  return Number.isSafeInteger(id) ? id : null;
}

function proxyToPrism(req, res, prismOrigin) {
  const target = new URL(req.url || "/", prismOrigin);
  const headers = { ...req.headers, host: target.host };
  // Avoid stale content-length issues only if needed; otherwise forward headers as-is.
  const upstream = http.request(
    {
      protocol: target.protocol,
      hostname: target.hostname,
      port: target.port || (target.protocol === "https:" ? 443 : 80),
      method: req.method,
      path: `${target.pathname}${target.search}`,
      headers,
    },
    (upRes) => {
      res.writeHead(upRes.statusCode ?? 502, upRes.headers);
      upRes.pipe(res);
    },
  );

  upstream.on("error", (err) => {
    if (!res.headersSent) {
      sendApiError(
        res,
        502,
        `Mock upstream (Prism) is unreachable at ${prismOrigin}: ${err.message}`,
      );
    } else {
      res.destroy(err);
    }
  });

  req.pipe(upstream);
}

/** How long the `timeout` scenarios hold a socket before destroying it (TESTING.md §4). */
export const TIMEOUT_HOLD_MS = 60_000;

/** Allowed values per `/__mock/scenario` key (docs/TESTING.md §4). */
export const SCENARIO_VALUES = {
  submit: ["ok", "timeout", "drop", "risk_reject_first", "status_422"],
  instruction: ["ok", "reject_duplicate", "timeout"],
  rateLimit: [false, true],
  omni: OMNI_SCENARIOS,
  prices: PRICE_SCENARIOS,
  coach: COACH_SCENARIOS,
};

function defaultScenario() {
  return {
    submit: "ok",
    instruction: "ok",
    rateLimit: false,
    omni: "auto",
    prices: "static",
    coach: "ok",
  };
}

/**
 * Builds the request handler and mutable mock state. Exposed for unit testing.
 * `holdMs` shortens the `timeout` scenarios in tests; `coachSlowMs` / `coachDeltaMs` the
 * coach's `slow` scenario and streaming pace.
 */
export function createMockHandler({
  prismUrl = DEFAULT_PRISM_URL,
  proxy = proxyToPrism,
  holdMs = TIMEOUT_HOLD_MS,
  coachSlowMs = SLOW_HOLD_MS,
  coachDeltaMs = undefined,
} = {}) {
  let state = createSeedState();
  // `/__mock/scenario` switches; they persist until changed or `/__mock/reset`.
  let scenario = defaultScenario();

  const orderRoutes = createOrderRoutes({
    getState: () => state,
    getScenario: () => scenario,
    holdMs,
    envelope,
    sendJson,
    sendApiError,
    readJsonBody,
  });

  const omniRoutes = createOmniRoutes({
    getState: () => state,
    getScenario: () => scenario,
    envelope,
    sendJson,
    sendApiError,
    readJsonBody,
  });

  // Screener catalog/search and saved screeners (Phase 5): ./screeners.mjs.
  const screenerRoutes = createScreenerRoutes({
    getState: () => state,
    envelope,
    sendJson,
    sendApiError,
    readJsonBody,
  });

  // Markets screen (P8-01): economic calendar and general headlines, ./markets.mjs.
  const marketsRoutes = createMarketsRoutes({ envelope, sendJson, sendApiError });

  const coachRoutes = createCoachRoutes({
    getScenario: () => scenario,
    sendJson,
    readJsonBody,
    slowMs: coachSlowMs,
    deltaMs: coachDeltaMs,
  });

  async function handleScenario(req, res) {
    let body;
    try {
      body = await readJsonBody(req);
    } catch {
      sendApiError(res, 400, "Scenario body must be JSON.");
      return;
    }
    if (body === null || typeof body !== "object" || Array.isArray(body)) {
      sendApiError(res, 400, "Scenario body must be a JSON object.");
      return;
    }
    const unknown = Object.keys(body).filter((k) => !(k in SCENARIO_VALUES));
    if (unknown.length > 0) {
      sendApiError(
        res,
        400,
        `Unknown scenario keys: ${unknown.join(", ")} (expected ${Object.keys(SCENARIO_VALUES).join(", ")}).`,
      );
      return;
    }
    for (const [key, allowed] of Object.entries(SCENARIO_VALUES)) {
      if (key in body && !allowed.includes(body[key])) {
        const expected = key === "rateLimit" ? "true or false" : `one of ${allowed.join(", ")}`;
        sendApiError(res, 400, `${key} must be ${expected}.`);
        return;
      }
    }
    // Apply only after every key validated, so a bad request changes nothing.
    scenario = { ...scenario, ...body };
    sendJson(res, 200, { ok: true, scenario });
  }

  function findAccount(id) {
    return state.accounts.find((a) => a.id === id) ?? null;
  }

  function findInstrument(idOrSymbol) {
    const decoded = decodeURIComponent(idOrSymbol);
    // Seeded instruments first, then the Markets index ETFs (P8-01).
    const all = [...state.instruments, ...state.marketInstruments];
    return (
      all.find((inst) => inst.id === decoded) ?? all.find((inst) => inst.symbol === decoded) ?? null
    );
  }

  function contractsFor(underlyingId) {
    return state.optionContracts.filter((c) => c.underlying_instrument_id === underlyingId);
  }

  /** Max items per watchlist (spec: "Watchlist cannot exceed 1000 items"). */
  const WATCHLIST_CAPACITY = 1000;

  function watchlistEntry(w) {
    return { id: w.id, name: w.name, created_at: w.created_at };
  }

  function watchlistDetail(w) {
    return {
      ...watchlistEntry(w),
      items: w.items.map((it) => ({
        id: it.id,
        added_at: it.added_at,
        added_price: it.added_price,
        instrument: state.instruments.find((inst) => inst.id === it.instrument_id) ?? null,
      })),
    };
  }

  // Stateful watchlist routes (task P2-04): create/delete/add/remove persist until
  // /__mock/reset. `instrument_id` in the add body is a UUID or an exact symbol (OSI
  // symbols keep their spaces; nothing is trimmed).
  async function handleWatchlists(method, segs, req, res) {
    const findList = (id) => state.watchlists.find((w) => w.id === decodeURIComponent(id));

    // GET /v1/watchlists
    if (segs.length === 2 && method === "GET") {
      sendJson(res, 200, envelope(state.watchlists.map(watchlistEntry)));
      return;
    }

    // POST /v1/watchlists
    if (segs.length === 2 && method === "POST") {
      let body;
      try {
        body = await readJsonBody(req);
      } catch {
        sendApiError(res, 400, "Failed to parse the request body as JSON.");
        return;
      }
      const name = body?.name;
      if (typeof name !== "string" || name.trim() === "") {
        sendApiError(res, 400, "name is required.");
        return;
      }
      if (state.watchlists.some((w) => w.name === name)) {
        sendApiError(res, 409, "Resource already exists");
        return;
      }
      const w = { id: randomUUID(), name, created_at: new Date().toISOString(), items: [] };
      state.watchlists.push(w);
      sendJson(res, 200, envelope(watchlistEntry(w)));
      return;
    }

    const list = segs.length >= 3 ? findList(segs[2]) : undefined;

    // GET / DELETE /v1/watchlists/{id}
    if (segs.length === 3 && (method === "GET" || method === "DELETE")) {
      if (!list) {
        sendApiError(res, 404, "Watchlist not found");
        return;
      }
      if (method === "GET") {
        sendJson(res, 200, envelope(watchlistDetail(list)));
      } else {
        state.watchlists = state.watchlists.filter((w) => w !== list);
        sendJson(res, 200, envelope(null));
      }
      return;
    }

    // POST /v1/watchlists/{id}/items
    if (segs.length === 4 && segs[3] === "items" && method === "POST") {
      let body;
      try {
        body = await readJsonBody(req);
      } catch {
        sendApiError(res, 400, "Failed to parse the request body as JSON.");
        return;
      }
      if (!list) {
        sendApiError(res, 404, "Watchlist not found");
        return;
      }
      const ref = body?.instrument_id;
      if (typeof ref !== "string" || ref.length === 0) {
        sendApiError(res, 400, "instrument_id is required.");
        return;
      }
      const inst =
        state.instruments.find((i) => i.id === ref) ??
        state.instruments.find((i) => i.symbol === ref);
      if (!inst) {
        sendApiError(res, 404, `Instrument not found: ${ref}`);
        return;
      }
      if (list.items.some((it) => it.instrument_id === inst.id)) {
        sendApiError(res, 409, "Instrument already exists in watchlist");
        return;
      }
      if (list.items.length >= WATCHLIST_CAPACITY) {
        sendApiError(res, 400, `Watchlist cannot exceed ${WATCHLIST_CAPACITY} items`);
        return;
      }
      const snapshot = state.snapshots[inst.id];
      const newItem = {
        id: randomUUID(),
        added_at: new Date().toISOString(),
        added_price: snapshot?.last_trade?.price ?? null,
        instrument_id: inst.id,
      };
      list.items.push(newItem);
      sendJson(res, 200, envelope({ item_id: newItem.id }));
      return;
    }

    // DELETE /v1/watchlists/{id}/items/{item_id}
    if (segs.length === 5 && segs[3] === "items" && method === "DELETE") {
      const itemId = decodeURIComponent(segs[4]);
      if (!list || !list.items.some((it) => it.id === itemId)) {
        sendApiError(res, 404, "Watchlist or watchlist item was not found");
        return;
      }
      list.items = list.items.filter((it) => it.id !== itemId);
      sendJson(res, 200, envelope(null));
      return;
    }

    sendApiError(res, 404, `Unknown watchlist route: ${method} /${segs.join("/")}`);
  }

  function handleControl(method, pathname, res) {
    if (method === "POST" && pathname === "/__mock/reset") {
      state = createSeedState();
      scenario = defaultScenario();
      sendJson(res, 200, { ok: true });
      return true;
    }
    if (method === "POST" && pathname === "/__mock/expire-key") {
      state.keyExpired = true;
      sendJson(res, 200, { ok: true, keyExpired: true });
      return true;
    }
    return false;
  }

  function handleApi(method, url, res) {
    const pathname = url.pathname.replace(/\/+$/, "") || "/";
    const segs = pathname.split("/").filter(Boolean);
    const params = url.searchParams;

    // GET /v1/accounts
    if (method === "GET" && segs.length === 2 && segs[0] === "v1" && segs[1] === "accounts") {
      let accounts = state.accounts;
      const accountIdParam = params.get("account_id");
      if (accountIdParam !== null) {
        const id = parseAccountId(accountIdParam);
        accounts = id === null ? [] : accounts.filter((a) => a.id === id);
      }
      const nameParam = params.get("account_name");
      if (nameParam) {
        const needle = nameParam.toLowerCase();
        accounts = accounts.filter(
          (a) =>
            a.full_name.toLowerCase().includes(needle) ||
            a.short_name.toLowerCase().includes(needle),
        );
      }
      sendJson(res, 200, envelope(accounts));
      return true;
    }

    // GET /v1/accounts/{account_id}
    if (method === "GET" && segs.length === 3 && segs[0] === "v1" && segs[1] === "accounts") {
      const id = parseAccountId(segs[2]);
      const account = id === null ? null : findAccount(id);
      if (!account) {
        sendApiError(res, 404, `Account ${segs[2]} not found.`);
        return true;
      }
      sendJson(res, 200, envelope(account));
      return true;
    }

    // GET /v1/accounts/{account_id}/balances
    if (
      method === "GET" &&
      segs.length === 4 &&
      segs[0] === "v1" &&
      segs[1] === "accounts" &&
      segs[3] === "balances"
    ) {
      const id = parseAccountId(segs[2]);
      if (id === null || !state.balances[id]) {
        sendApiError(res, 404, `Balances for account ${segs[2]} not found.`);
        return true;
      }
      sendJson(res, 200, envelope(state.balances[id]));
      return true;
    }

    // GET /v1/accounts/{account_id}/positions
    if (
      method === "GET" &&
      segs.length === 4 &&
      segs[0] === "v1" &&
      segs[1] === "accounts" &&
      segs[3] === "positions"
    ) {
      const id = parseAccountId(segs[2]);
      if (id === null || !state.positions[id]) {
        sendApiError(res, 404, `Positions for account ${segs[2]} not found.`);
        return true;
      }
      let positions = state.positions[id];
      const filterIds = getListParam(params, "instrument_ids");
      if (filterIds.length > 0) {
        positions = positions.filter((p) => filterIds.includes(p.instrument_id));
      }
      const filterTypes = getListParam(params, "instrument_type");
      if (filterTypes.length > 0) {
        positions = positions.filter((p) => filterTypes.includes(p.instrument_type));
      }
      sendJson(res, 200, envelope(positions));
      return true;
    }

    // GET /v1/accounts/{account_id}/positions/{instrument_id}
    if (
      method === "GET" &&
      segs.length === 5 &&
      segs[0] === "v1" &&
      segs[1] === "accounts" &&
      segs[3] === "positions" &&
      segs[4] !== "instructions"
    ) {
      const id = parseAccountId(segs[2]);
      if (id === null || !state.positions[id]) {
        sendApiError(res, 404, `Account ${segs[2]} not found.`);
        return true;
      }
      const targetId = decodeURIComponent(segs[4]);
      const position = state.positions[id].find((p) => p.instrument_id === targetId);
      if (!position) {
        sendApiError(res, 404, `Position ${targetId} not found.`);
        return true;
      }
      sendJson(res, 200, envelope(position));
      return true;
    }

    // GET /v1/instruments
    if (method === "GET" && segs.length === 2 && segs[0] === "v1" && segs[1] === "instruments") {
      let items = state.instruments;
      const filterIds = getListParam(params, "instrument_ids");
      if (filterIds.length > 0) {
        items = items.filter((i) => filterIds.includes(i.id));
      }
      const filterTypes = getListParam(params, "instrument_type");
      if (filterTypes.length > 0) {
        items = items.filter((i) => filterTypes.includes(i.instrument_type));
      }
      const marginable = params.get("is_marginable");
      if (marginable === "true" || marginable === "false") {
        const flag = marginable === "true";
        items = items.filter((i) => i.is_marginable === flag);
      }
      const etb = params.get("easy_to_borrow");
      if (etb === "true" || etb === "false") {
        const flag = etb === "true";
        items = items.filter((i) => i.easy_to_borrow === flag);
      }
      sendJson(res, 200, envelope(items));
      return true;
    }

    // GET /v1/instruments/search
    if (
      method === "GET" &&
      segs.length === 3 &&
      segs[0] === "v1" &&
      segs[1] === "instruments" &&
      segs[2] === "search"
    ) {
      const q = (params.get("q") ?? "").trim().toLowerCase();
      const matches = q
        ? state.instruments.filter(
            (i) => i.symbol.toLowerCase().includes(q) || (i.name ?? "").toLowerCase().includes(q),
          )
        : state.instruments;
      sendJson(res, 200, envelope(matches));
      return true;
    }

    // GET /v1/instruments/options/contracts (seeded chains only; other underliers go to Prism,
    // whose spec example is an AAPL chain). One page; `expiry` / `contract_type` filter.
    if (
      method === "GET" &&
      segs.length === 4 &&
      segs[0] === "v1" &&
      segs[1] === "instruments" &&
      segs[2] === "options" &&
      segs[3] === "contracts"
    ) {
      const underlierParam = params.get("underlying_instrument_id") ?? params.get("root");
      const contractIds = getListParam(params, "contract_ids");
      if ((underlierParam === null) === (contractIds.length === 0)) {
        sendApiError(
          res,
          400,
          "Exactly one identifier must be provided: root, underlying_instrument_id, or contract_ids",
        );
        return true;
      }
      let items;
      if (underlierParam !== null) {
        const underlier = findInstrument(underlierParam);
        items = underlier ? contractsFor(underlier.id) : [];
        if (items.length === 0) return false;
      } else {
        items = state.optionContracts.filter(
          (c) => contractIds.includes(c.id) || contractIds.includes(c.symbol),
        );
        if (items.length === 0) return false;
      }
      const expiry = params.get("expiry");
      if (expiry) items = items.filter((c) => c.expiry === expiry);
      const type = params.get("contract_type");
      if (type) items = items.filter((c) => c.contract_type === type);
      sendJson(res, 200, envelope(items));
      return true;
    }

    // GET /v1/instruments/{instrument_id} (only for seeded instruments; unknown paths go to Prism)
    if (
      method === "GET" &&
      segs.length === 3 &&
      segs[0] === "v1" &&
      segs[1] === "instruments" &&
      segs[2] !== "events"
    ) {
      const inst = findInstrument(segs[2]);
      if (inst) {
        sendJson(res, 200, envelope(inst));
        return true;
      }
      return false;
    }

    // GET /v1/locates/rates/{instrument_id} (seeded instruments: their cached rate, or 404
    // "no rate cached" like the real API; unknown instruments go to Prism)
    if (
      method === "GET" &&
      segs.length === 4 &&
      segs[0] === "v1" &&
      segs[1] === "locates" &&
      segs[2] === "rates"
    ) {
      const inst = findInstrument(segs[3]);
      if (!inst) return false;
      const rate = state.borrowRates[inst.id];
      if (rate) {
        sendJson(res, 200, envelope(rate));
      } else {
        sendApiError(res, 404, `No locate rate cached for ${inst.symbol}`);
      }
      return true;
    }

    // GET /v1/market-data/snapshot (seeded IDs and seeded chains; anything else goes to Prism)
    if (
      method === "GET" &&
      segs.length === 3 &&
      segs[0] === "v1" &&
      segs[1] === "market-data" &&
      segs[2] === "snapshot"
    ) {
      if (params.has("underlying_instrument_id")) {
        // Chain mode: serve seeded chains (TSLA); other underliers go to Prism.
        const underlier = findInstrument(params.get("underlying_instrument_id") ?? "");
        const expiry = params.get("expiry");
        const seeded = underlier ? contractsFor(underlier.id) : [];
        if (!expiry || seeded.length === 0) {
          return false;
        }
        const chain = seeded
          .filter((c) => c.expiry === expiry)
          .map((c) => state.snapshots[c.id])
          .filter(Boolean);
        sendJson(res, 200, envelope(chain));
        return true;
      }
      const ids = getListParam(params, "instrument_ids");
      if (ids.length === 0) {
        return false;
      }
      // `prices` ramp scenarios move seeded stocks one step per poll (./prices.mjs).
      stepPrices(state, scenario, ids);
      // Each served quote is "live": its bid/ask timestamps are the time of this request
      // (the practice engine fills a resting order only from a quote at or after the
      // order was placed, and skips quotes without a time). The stored seed is unchanged.
      const quotedAt = new Date().toISOString();
      const matched = ids
        .map((id) => state.snapshots[id])
        .filter(Boolean)
        .map((s) => withQuoteTime(s, quotedAt));
      if (matched.length > 0) {
        sendJson(res, 200, envelope(matched));
        return true;
      }
      return false;
    }

    return false;
  }

  function handler(req, res) {
    const method = (req.method ?? "GET").toUpperCase();
    const url = new URL(req.url ?? "/", "http://localhost");
    const pathname = url.pathname.replace(/\/+$/, "") || "/";

    // Control endpoints are always accessible (no auth required).
    if (pathname.startsWith("/__mock/")) {
      if (method === "POST" && pathname === "/__mock/scenario") {
        void handleScenario(req, res);
        return;
      }
      if (method === "POST" && pathname === "/__mock/fill") {
        void orderRoutes.fill(req, res);
        return;
      }
      if (method === "POST" && pathname === "/__mock/price") {
        void readJsonBody(req)
          .then((body) => setPriceFromBody(state, body))
          .catch(() => ({ status: 400, error: "Body must be JSON." }))
          .then((r) =>
            r.error ? sendApiError(res, r.status, r.error) : sendJson(res, r.status, r.data),
          );
        return;
      }
      if (method === "POST" && pathname === "/__mock/expiring-option") {
        void readJsonBody(req)
          .then((body) => addExpiringOption(state, body))
          .catch(() => ({ status: 400, error: "Body must be JSON." }))
          .then((r) =>
            r.error ? sendApiError(res, r.status, r.error) : sendJson(res, r.status, r.data),
          );
        return;
      }
      if (!handleControl(method, pathname, res)) {
        sendApiError(res, 404, `Unknown mock control endpoint: ${method} ${pathname}`);
      }
      return;
    }

    const segs = pathname.split("/").filter(Boolean);
    // The coach stands in for another company's API: its own key and errors, none of
    // ClearStreet's.
    if (coachRoutes.handle(method, segs, req, res)) {
      return;
    }

    // Auth / expired-key gate applies to every API request, including proxied ones.
    if (state.keyExpired) {
      sendApiError(res, 401, "API key expired or revoked (mock).");
      return;
    }
    if (!hasBearerAuth(req.headers)) {
      sendApiError(res, 401, "Missing or invalid Authorization: Bearer <token> header.");
      return;
    }
    if (scenario.rateLimit) {
      sendRateLimited(res);
      return;
    }

    if (segs[0] === "v1" && segs[1] === "watchlists") {
      void handleWatchlists(method, segs, req, res);
      return;
    }

    if (screenerRoutes.handle(method, segs, req, res)) {
      return;
    }

    if (omniRoutes.handle(method, segs, url, req, res)) {
      return;
    }

    if (orderRoutes.handle(method, segs, url, req, res, { parseAccountId, getListParam })) {
      return;
    }

    const newsIds = getListParam(url.searchParams, "instrument_ids");
    if (
      scenario.coach === "injection" &&
      method === "GET" &&
      pathname === "/v1/news" &&
      newsIds.length > 0
    ) {
      sendJson(res, 200, envelope(injectionNews(newsIds)));
      return;
    }

    if (marketsRoutes.handle(method, segs, url, res)) {
      return;
    }

    if (handleApi(method, url, res)) {
      return;
    }

    proxy(req, res, prismUrl);
  }

  return {
    handler,
    getState: () => state,
    getScenario: () => scenario,
  };
}

export function createMockServer(options = {}) {
  const { handler } = createMockHandler(options);
  return http.createServer(handler);
}

// Run as a CLI server when invoked directly (`node mock/stateful.mjs`).
const isMain = process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1];
if (isMain) {
  const port = Number.parseInt(process.env.MOCK_PORT ?? String(DEFAULT_PORT), 10);
  const host = process.env.MOCK_HOST ?? DEFAULT_HOST;
  const prismUrl = process.env.PRISM_URL ?? DEFAULT_PRISM_URL;
  const server = createMockServer({ prismUrl });
  server.listen(port, host, () => {
    console.log(`[mock] stateful proxy listening on http://${host}:${port} -> Prism ${prismUrl}`);
  });
}
