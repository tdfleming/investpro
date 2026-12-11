import assert from "node:assert/strict";
import http from "node:http";
import { Readable } from "node:stream";
import { describe, it } from "node:test";

import { INSTRUMENT_IDS, TSLA_CALL_OSI, TSLA_OPTION_EXPIRIES, WATCHLIST_IDS } from "./seed.mjs";
import { newYorkToday } from "./expiring.mjs";
import { MARKET_ETF_IDS } from "./markets.mjs";
import { parseOrderText } from "./omni.mjs";
import { toCents } from "./prices.mjs";
import { RATE_LIMIT_RETRY_AFTER_SECS, createMockHandler } from "./stateful.mjs";

/** Invokes the handler in-process without opening sockets. */
function invoke(handler, { method = "GET", url, headers = {} }) {
  return new Promise((resolve) => {
    let status = 200;
    let resHeaders = {};
    let body = "";
    const req = { method, url, headers };
    const res = {
      headersSent: false,
      writeHead(code, hdrs = {}) {
        status = code;
        resHeaders = hdrs;
        this.headersSent = true;
      },
      end(chunk = "") {
        body += chunk;
        resolve({
          status,
          headers: resHeaders,
          body,
          json: body ? JSON.parse(body) : null,
        });
      },
    };
    handler(req, res);
  });
}

const AUTH = { authorization: "Bearer test-token" };

describe("stateful mock server (base, P0-11)", () => {
  it("requires a Bearer token on /v1/* routes", async () => {
    const { handler } = createMockHandler({
      proxy: () => assert.fail("should not proxy unauthenticated request"),
    });
    const res = await invoke(handler, { url: "/v1/accounts" });
    assert.equal(res.status, 401);
    assert.equal(res.json.error.code, 401);
    assert.ok(res.json.metadata.request_id);
  });

  it("returns the two seeded accounts (19816 margin, 22070 cash)", async () => {
    const { handler } = createMockHandler();
    const res = await invoke(handler, { url: "/v1/accounts", headers: AUTH });
    assert.equal(res.status, 200);
    assert.equal(res.json.error, null);
    assert.deepEqual(
      res.json.data.map((a) => [a.id, a.subtype]),
      [
        [19816, "MARGIN"],
        [22070, "CASH"],
      ],
    );
  });

  it("returns balances for both accounts and 404 for unknown accounts", async () => {
    const { handler } = createMockHandler();
    const margin = await invoke(handler, { url: "/v1/accounts/19816/balances", headers: AUTH });
    assert.equal(margin.status, 200);
    assert.equal(margin.json.data.margin_type, "REG_T");
    assert.equal(margin.json.data.equity, "125000.00");

    const cash = await invoke(handler, { url: "/v1/accounts/22070/balances", headers: AUTH });
    assert.equal(cash.status, 200);
    assert.equal(cash.json.data.margin_type, "NONE");

    const missing = await invoke(handler, { url: "/v1/accounts/99999/balances", headers: AUTH });
    assert.equal(missing.status, 404);
  });

  it("returns seeded positions including exact padded OSI option symbol", async () => {
    const { handler } = createMockHandler();
    const res = await invoke(handler, { url: "/v1/accounts/19816/positions", headers: AUTH });
    assert.equal(res.status, 200);
    const bySymbol = Object.fromEntries(res.json.data.map((p) => [p.symbol, p]));
    assert.equal(bySymbol.AAPL.quantity, "120");
    assert.equal(bySymbol.AAPL.position_type, "LONG");
    assert.equal(bySymbol.XLE.quantity, "-40");
    assert.equal(bySymbol.XLE.position_type, "SHORT");
    assert.equal(bySymbol[TSLA_CALL_OSI].quantity, "2");
    assert.equal(bySymbol[TSLA_CALL_OSI].instrument_type, "OPTION");
    assert.equal(TSLA_CALL_OSI.length, 21);

    const empty = await invoke(handler, { url: "/v1/accounts/22070/positions", headers: AUTH });
    assert.equal(empty.status, 200);
    assert.deepEqual(empty.json.data, []);
  });

  it("serves seeded instruments, search, and market-data snapshots", async () => {
    const { handler } = createMockHandler();

    const gme = await invoke(handler, {
      url: `/v1/instruments/${INSTRUMENT_IDS.GME}`,
      headers: AUTH,
    });
    assert.equal(gme.status, 200);
    assert.equal(gme.json.data.shortable_attribute, "HARD_TO_BORROW");

    const proh = await invoke(handler, {
      url: `/v1/instruments/${INSTRUMENT_IDS.PROH}`,
      headers: AUTH,
    });
    assert.equal(proh.status, 200);
    assert.equal(proh.json.data.is_short_prohibited, true);

    const nosh = await invoke(handler, {
      url: `/v1/instruments/${INSTRUMENT_IDS.NOSH}`,
      headers: AUTH,
    });
    assert.equal(nosh.status, 200);
    assert.equal(nosh.json.data.shortable_attribute, "NOT_SHORTABLE");

    const search = await invoke(handler, {
      url: "/v1/instruments/search?q=apple",
      headers: AUTH,
    });
    assert.equal(search.status, 200);
    assert.deepEqual(
      search.json.data.map((i) => i.symbol),
      ["AAPL"],
    );

    const snap = await invoke(handler, {
      url: `/v1/market-data/snapshot?instrument_ids=${INSTRUMENT_IDS.AAPL},${INSTRUMENT_IDS.GME},${INSTRUMENT_IDS.NOSH}`,
      headers: AUTH,
    });
    assert.equal(snap.status, 200);
    assert.deepEqual(
      snap.json.data.map((s) => [s.symbol, s.short_sale_restricted]),
      [
        ["AAPL", false],
        ["GME", true],
        ["NOSH", null],
      ],
    );
  });

  it("proxies unhandled paths to Prism", async () => {
    const proxied = [];
    const { handler } = createMockHandler({
      prismUrl: "http://127.0.0.1:4010",
      proxy: (req, res, prismOrigin) => {
        proxied.push({ method: req.method, url: req.url, prismOrigin });
        res.writeHead(200, { "content-type": "application/json" });
        res.end(JSON.stringify({ data: { is_open: true }, error: null, metadata: {} }));
      },
    });

    const res = await invoke(handler, { url: "/v1/clock", headers: AUTH });
    assert.equal(res.status, 200);
    assert.equal(res.json.data.is_open, true);
    assert.deepEqual(proxied, [
      { method: "GET", url: "/v1/clock", prismOrigin: "http://127.0.0.1:4010" },
    ]);
  });

  it("handles /__mock/expire-key and /__mock/reset", async () => {
    const { handler } = createMockHandler({
      proxy: () => assert.fail("expired key must block before proxying"),
    });

    const exp = await invoke(handler, { method: "POST", url: "/__mock/expire-key" });
    assert.equal(exp.status, 200);

    const blockedAccounts = await invoke(handler, { url: "/v1/accounts", headers: AUTH });
    assert.equal(blockedAccounts.status, 401);

    const blockedClock = await invoke(handler, { url: "/v1/clock", headers: AUTH });
    assert.equal(blockedClock.status, 401);

    const reset = await invoke(handler, { method: "POST", url: "/__mock/reset" });
    assert.equal(reset.status, 200);

    const okAccounts = await invoke(handler, { url: "/v1/accounts", headers: AUTH });
    assert.equal(okAccounts.status, 200);
    assert.equal(okAccounts.json.data.length, 2);
  });
});

/** A request with a JSON body (the handler reads it as a stream). */
function withBody(method, url, body) {
  const req = Readable.from([typeof body === "string" ? body : JSON.stringify(body)]);
  return Object.assign(req, { method, url, headers: {} });
}

function invokeReq(handler, req) {
  return new Promise((resolve) => {
    let status = 200;
    let resHeaders = {};
    const res = {
      headersSent: false,
      writeHead(code, hdrs = {}) {
        status = code;
        resHeaders = hdrs;
        this.headersSent = true;
      },
      end(chunk = "") {
        resolve({ status, headers: resHeaders, json: chunk ? JSON.parse(chunk) : null });
      },
    };
    handler(req, res);
  });
}

describe("rateLimit scenario (P1-05)", () => {
  it("returns 429 with Retry-After: 5 on every API request until turned off", async () => {
    const { handler, getScenario } = createMockHandler({
      proxy: () => assert.fail("rate-limited requests must not be proxied"),
    });

    const on = await invokeReq(handler, withBody("POST", "/__mock/scenario", { rateLimit: true }));
    assert.equal(on.status, 200);
    assert.deepEqual(getScenario(), {
      submit: "ok",
      instruction: "ok",
      rateLimit: true,
      omni: "auto",
      prices: "static",
      coach: "ok",
    });

    for (const url of ["/v1/accounts", "/v1/clock"]) {
      const res = await invoke(handler, { url, headers: AUTH });
      assert.equal(res.status, 429);
      assert.equal(res.headers["retry-after"], String(RATE_LIMIT_RETRY_AFTER_SECS));
      assert.equal(RATE_LIMIT_RETRY_AFTER_SECS, 5);
      assert.equal(res.json.error.code, 429);
      assert.ok(res.json.metadata.request_id);
    }

    const off = await invokeReq(
      handler,
      withBody("POST", "/__mock/scenario", { rateLimit: false }),
    );
    assert.equal(off.status, 200);
    const ok = await invoke(handler, { url: "/v1/accounts", headers: AUTH });
    assert.equal(ok.status, 200);
  });

  it("is cleared by /__mock/reset", async () => {
    const { handler, getScenario } = createMockHandler();
    await invokeReq(handler, withBody("POST", "/__mock/scenario", { rateLimit: true }));
    await invoke(handler, { method: "POST", url: "/__mock/reset" });
    assert.deepEqual(getScenario(), {
      submit: "ok",
      instruction: "ok",
      rateLimit: false,
      omni: "auto",
      prices: "static",
      coach: "ok",
    });
    const ok = await invoke(handler, { url: "/v1/accounts", headers: AUTH });
    assert.equal(ok.status, 200);
  });

  it("rejects bad JSON, unknown keys and unknown values without changing anything", async () => {
    const { handler, getScenario } = createMockHandler();
    const bad = await invokeReq(handler, withBody("POST", "/__mock/scenario", "{nope"));
    assert.equal(bad.status, 400);
    const notBool = await invokeReq(
      handler,
      withBody("POST", "/__mock/scenario", { rateLimit: "yes" }),
    );
    assert.equal(notBool.status, 400);
    const unknownKey = await invokeReq(
      handler,
      withBody("POST", "/__mock/scenario", { cancel: "timeout" }),
    );
    assert.equal(unknownKey.status, 400);
    const badValue = await invokeReq(
      handler,
      withBody("POST", "/__mock/scenario", { submit: "timeout", instruction: "nope" }),
    );
    assert.equal(badValue.status, 400);
    assert.match(badValue.json.error.message, /instruction must be one of/);
    assert.deepEqual(getScenario(), {
      submit: "ok",
      instruction: "ok",
      rateLimit: false,
      omni: "auto",
      prices: "static",
      coach: "ok",
    });
  });
});

describe("TSLA option chain (P2-05)", () => {
  const noProxy = { proxy: () => assert.fail("should be served by the mock, not Prism") };

  it("lists contracts for both expiries with exact OSI symbols", async () => {
    const { handler } = createMockHandler(noProxy);
    const res = await invoke(handler, {
      url: `/v1/instruments/options/contracts?underlying_instrument_id=${INSTRUMENT_IDS.TSLA}`,
      headers: AUTH,
    });
    assert.equal(res.status, 200);
    assert.equal(res.json.data.length, 20);
    assert.deepEqual([...new Set(res.json.data.map((c) => c.expiry))], TSLA_OPTION_EXPIRIES);
    const call = res.json.data.find((c) => c.symbol === TSLA_CALL_OSI);
    assert.equal(call.id, INSTRUMENT_IDS.TSLA_CALL, "the seeded call is part of the chain");
    assert.equal(call.symbol.length, 21);
    assert.ok(res.json.data.every((c) => typeof c.strike_price === "string"));
  });

  it("filters by expiry and contract type, and accepts the ticker", async () => {
    const { handler } = createMockHandler(noProxy);
    const res = await invoke(handler, {
      url: "/v1/instruments/options/contracts?underlying_instrument_id=TSLA&expiry=2027-02-19&contract_type=PUT",
      headers: AUTH,
    });
    assert.equal(res.status, 200);
    assert.equal(res.json.data.length, 5);
    assert.ok(res.json.data.every((c) => c.expiry === "2027-02-19" && c.contract_type === "PUT"));
  });

  it("requires exactly one identifier", async () => {
    const { handler } = createMockHandler(noProxy);
    const res = await invoke(handler, { url: "/v1/instruments/options/contracts", headers: AUTH });
    assert.equal(res.status, 400);
  });

  it("serves chain-mode snapshots for one expiry, keeping the seeded call quote", async () => {
    const { handler } = createMockHandler(noProxy);
    const res = await invoke(handler, {
      url: `/v1/market-data/snapshot?underlying_instrument_id=${INSTRUMENT_IDS.TSLA}&expiry=2027-01-15`,
      headers: AUTH,
    });
    assert.equal(res.status, 200);
    assert.equal(res.json.data.length, 10);
    const call = res.json.data.find((s) => s.instrument_id === INSTRUMENT_IDS.TSLA_CALL);
    assert.equal(call.last_quote.bid, "3.95");
    assert.ok(res.json.data.every((s) => s.symbol.startsWith("TSLA  2701")));
  });

  it("proxies underliers without a seeded chain to Prism", async () => {
    let proxied = 0;
    const { handler } = createMockHandler({
      proxy: (_req, res) => {
        proxied += 1;
        res.writeHead(200);
        res.end("{}");
      },
    });
    await invoke(handler, {
      url: `/v1/instruments/options/contracts?underlying_instrument_id=${INSTRUMENT_IDS.AAPL}`,
      headers: AUTH,
    });
    await invoke(handler, {
      url: `/v1/market-data/snapshot?underlying_instrument_id=${INSTRUMENT_IDS.AAPL}&expiry=2026-03-20`,
      headers: AUTH,
    });
    assert.equal(proxied, 2);
  });
});

describe("watchlists (P2-04)", () => {
  const authed = (method, url, body) => {
    const req = body === undefined ? withBody(method, url, "") : withBody(method, url, body);
    req.headers = AUTH;
    return req;
  };

  it("lists the seeded watchlist and serves its items with full instruments", async () => {
    const { handler } = createMockHandler({ proxy: () => assert.fail("should not proxy") });
    const list = await invokeReq(handler, authed("GET", "/v1/watchlists"));
    assert.equal(list.status, 200);
    assert.deepEqual(
      list.json.data.map((w) => [w.id, w.name]),
      [[WATCHLIST_IDS.CORE, "Core"]],
    );
    assert.equal(list.json.data[0].items, undefined);

    const detail = await invokeReq(handler, authed("GET", `/v1/watchlists/${WATCHLIST_IDS.CORE}`));
    assert.equal(detail.status, 200);
    const symbols = detail.json.data.items.map((it) => it.instrument.symbol);
    assert.deepEqual(symbols, ["AAPL", "XLE", "TSLA", TSLA_CALL_OSI]);
  });

  it("creates, adds (by id and exact OSI symbol), removes and deletes, persisting state", async () => {
    const { handler } = createMockHandler({ proxy: () => assert.fail("should not proxy") });
    const created = await invokeReq(handler, authed("POST", "/v1/watchlists", { name: "Growth" }));
    assert.equal(created.status, 200);
    const id = created.json.data.id;
    assert.equal(created.json.data.name, "Growth");

    const dup = await invokeReq(handler, authed("POST", "/v1/watchlists", { name: "Growth" }));
    assert.equal(dup.status, 409);
    const blank = await invokeReq(handler, authed("POST", "/v1/watchlists", { name: "  " }));
    assert.equal(blank.status, 400);

    const byId = await invokeReq(
      handler,
      authed("POST", `/v1/watchlists/${id}/items`, { instrument_id: INSTRUMENT_IDS.GME }),
    );
    assert.equal(byId.status, 200);
    assert.ok(byId.json.data.item_id);
    const byOsi = await invokeReq(
      handler,
      authed("POST", `/v1/watchlists/${id}/items`, { instrument_id: TSLA_CALL_OSI }),
    );
    assert.equal(byOsi.status, 200);
    const trimmed = await invokeReq(
      handler,
      authed("POST", `/v1/watchlists/${id}/items`, { instrument_id: "TSLA 270115C00250000" }),
    );
    assert.equal(trimmed.status, 404, "a single-space OSI symbol is a different symbol");
    const again = await invokeReq(
      handler,
      authed("POST", `/v1/watchlists/${id}/items`, { instrument_id: "GME" }),
    );
    assert.equal(again.status, 409);

    let detail = await invokeReq(handler, authed("GET", `/v1/watchlists/${id}`));
    assert.deepEqual(
      detail.json.data.items.map((it) => it.instrument.symbol),
      ["GME", TSLA_CALL_OSI],
    );

    const removed = await invokeReq(
      handler,
      authed("DELETE", `/v1/watchlists/${id}/items/${byId.json.data.item_id}`),
    );
    assert.equal(removed.status, 200);
    const removedAgain = await invokeReq(
      handler,
      authed("DELETE", `/v1/watchlists/${id}/items/${byId.json.data.item_id}`),
    );
    assert.equal(removedAgain.status, 404);
    detail = await invokeReq(handler, authed("GET", `/v1/watchlists/${id}`));
    assert.equal(detail.json.data.items.length, 1);

    const deleted = await invokeReq(handler, authed("DELETE", `/v1/watchlists/${id}`));
    assert.equal(deleted.status, 200);
    assert.equal(deleted.json.data, null);
    const gone = await invokeReq(handler, authed("GET", `/v1/watchlists/${id}`));
    assert.equal(gone.status, 404);
  });

  it("returns 404 for unknown watchlists and instruments, and resets on /__mock/reset", async () => {
    const { handler } = createMockHandler({ proxy: () => assert.fail("should not proxy") });
    const missing = await invokeReq(
      handler,
      authed("POST", "/v1/watchlists/00000000-0000-0000-0000-000000000000/items", {
        instrument_id: "AAPL",
      }),
    );
    assert.equal(missing.status, 404);
    const noInst = await invokeReq(
      handler,
      authed("POST", `/v1/watchlists/${WATCHLIST_IDS.CORE}/items`, { instrument_id: "NOPE" }),
    );
    assert.equal(noInst.status, 404);
    assert.equal(noInst.json.error.message, "Instrument not found: NOPE");

    await invokeReq(handler, authed("DELETE", `/v1/watchlists/${WATCHLIST_IDS.CORE}`));
    const empty = await invokeReq(handler, authed("GET", "/v1/watchlists"));
    assert.equal(empty.json.data.length, 0);
    await invokeReq(handler, withBody("POST", "/__mock/reset", ""));
    const back = await invokeReq(handler, authed("GET", "/v1/watchlists"));
    assert.equal(back.json.data.length, 1);
  });

  it("requires auth like every other route", async () => {
    const { handler } = createMockHandler({ proxy: () => assert.fail("should not proxy") });
    const res = await invokeReq(handler, withBody("GET", "/v1/watchlists", ""));
    assert.equal(res.status, 401);
  });
});

// ---------------------------------------------------------------------------
// Orders, fills and position instructions (P3-01)
// ---------------------------------------------------------------------------

/** Authenticated request with an optional JSON body. */
function api(method, url, body) {
  const req = withBody(method, url, body === undefined ? "" : body);
  req.headers = { ...AUTH };
  return req;
}

/** Like invokeReq, but also resolves when the handler destroys the response. */
function invokeOrDestroy(handler, req) {
  return new Promise((resolve) => {
    let status = 200;
    const res = {
      headersSent: false,
      writeHead(code) {
        status = code;
        this.headersSent = true;
      },
      end(chunk = "") {
        resolve({ status, destroyed: false, json: chunk ? JSON.parse(chunk) : null });
      },
      destroy() {
        resolve({ status: null, destroyed: true, json: null });
      },
    };
    handler(req, res);
  });
}

const ORDERS = "/v1/accounts/19816/orders";
const limitBuy = (id, extra = {}) => ({
  id,
  symbol: "AAPL",
  side: "BUY",
  quantity: "10",
  order_type: "LIMIT",
  limit_price: "150.00",
  time_in_force: "DAY",
  ...extra,
});
const noOrderProxy = { proxy: () => assert.fail("order routes must not reach Prism") };
const setScenario = (handler, body) =>
  invokeReq(handler, withBody("POST", "/__mock/scenario", body));

describe("orders (P3-01)", () => {
  it("submits orders as NEW, echoes id as client_order_id, and lists them", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    const res = await invokeReq(handler, api("POST", ORDERS, [limitBuy("c-1"), limitBuy("c-2")]));
    assert.equal(res.status, 200);
    assert.equal(res.json.error, null);
    assert.ok(res.json.metadata.request_id);
    assert.equal(res.json.data.length, 2);
    const [first] = res.json.data;
    assert.equal(first.status, "NEW");
    assert.equal(first.client_order_id, "c-1");
    assert.match(first.id, /^[0-9a-f-]{36}$/);
    assert.equal(first.account_id, 19816);
    assert.equal(first.instrument_id, INSTRUMENT_IDS.AAPL);
    assert.equal(first.filled_quantity, "0");
    assert.equal(first.leaves_quantity, "10");
    assert.equal(first.limit_price, "150.00");

    const all = await invokeReq(handler, api("GET", ORDERS));
    assert.deepEqual(
      all.json.data.map((o) => o.client_order_id),
      ["c-1", "c-2"],
    );
    // order_ids matches either id or client_order_id.
    const byIds = await invokeReq(handler, api("GET", `${ORDERS}?order_ids=${first.id},c-2`));
    assert.equal(byIds.json.data.length, 2);
    const byStatus = await invokeReq(handler, api("GET", `${ORDERS}?status=CANCELED`));
    assert.deepEqual(byStatus.json.data, []);
    // Other accounts don't see them.
    const other = await invokeReq(handler, api("GET", "/v1/accounts/22070/orders"));
    assert.deepEqual(other.json.data, []);

    const one = await invokeReq(handler, api("GET", `${ORDERS}/c-1`));
    assert.equal(one.status, 200);
    assert.equal(one.json.data.id, first.id);
  });

  it("keeps OSI symbols exactly and rejects unknown symbols per order", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    const res = await invokeReq(
      handler,
      api("POST", ORDERS, [
        limitBuy("opt", { symbol: TSLA_CALL_OSI, quantity: "1", limit_price: "4.00" }),
        limitBuy("bad", { symbol: "BADSYM" }),
      ]),
    );
    assert.equal(res.status, 200);
    const [opt, bad] = res.json.data;
    assert.equal(opt.symbol, TSLA_CALL_OSI);
    assert.equal(opt.instrument_type, "OPTION");
    assert.equal(opt.underlying_instrument_id, INSTRUMENT_IDS.TSLA);
    assert.equal(bad.status, "REJECTED");
    assert.match(bad.details[0], /BADSYM/);
  });

  it("validates like the spec (422 malformed, 400 invalid, 404 unknown account)", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    const missing = await invokeReq(
      handler,
      api("POST", ORDERS, [{ symbol: "AAPL", side: "BUY" }]),
    );
    assert.equal(missing.status, 422);
    const notArray = await invokeReq(handler, api("POST", ORDERS, limitBuy("x")));
    assert.equal(notArray.status, 422);
    const zero = await invokeReq(handler, api("POST", ORDERS, [limitBuy("z", { quantity: "0" })]));
    assert.equal(zero.status, 400);
    const noLimit = await invokeReq(
      handler,
      api("POST", ORDERS, [limitBuy("n", { limit_price: undefined })]),
    );
    assert.equal(noLimit.status, 400);
    const unknown = await invokeReq(
      handler,
      api("POST", "/v1/accounts/99999/orders", [limitBuy("u")]),
    );
    assert.equal(unknown.status, 404);
    await invokeReq(handler, api("POST", ORDERS, [limitBuy("dup")]));
    const dup = await invokeReq(handler, api("POST", ORDERS, [limitBuy("dup")]));
    assert.equal(dup.status, 400);
  });

  it("replaces an open order and keeps it NEW", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    await invokeReq(handler, api("POST", ORDERS, [limitBuy("r-1")]));
    const res = await invokeReq(
      handler,
      api("PATCH", `${ORDERS}/r-1`, { limit_price: "151.25", quantity: "12" }),
    );
    assert.equal(res.status, 200);
    assert.equal(res.json.data.status, "NEW");
    assert.equal(res.json.data.limit_price, "151.25");
    assert.equal(res.json.data.quantity, "12");
    assert.equal(res.json.data.leaves_quantity, "12");
    const empty = await invokeReq(handler, api("PATCH", `${ORDERS}/r-1`, {}));
    assert.equal(empty.status, 400);
    const missing = await invokeReq(handler, api("PATCH", `${ORDERS}/nope`, { quantity: "1" }));
    assert.equal(missing.status, 404);
  });

  it("cancels one order, then cancel-all cancels the rest (404 when none open)", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    const sub = await invokeReq(
      handler,
      api("POST", ORDERS, [limitBuy("k-1"), limitBuy("k-2"), limitBuy("k-3")]),
    );
    const k1 = sub.json.data[0];

    const one = await invokeReq(handler, api("DELETE", `${ORDERS}/${k1.id}`));
    assert.equal(one.status, 200);
    assert.equal(one.json.data.status, "CANCELED");
    assert.equal(one.json.data.leaves_quantity, "0");
    const again = await invokeReq(handler, api("DELETE", `${ORDERS}/${k1.id}`));
    assert.equal(again.status, 400);
    // client_order_id only resolves while the order is open (spec).
    const closedByClientId = await invokeReq(handler, api("GET", `${ORDERS}/k-1`));
    assert.equal(closedByClientId.status, 404);

    const all = await invokeReq(handler, api("DELETE", ORDERS));
    assert.equal(all.status, 200);
    assert.deepEqual(
      all.json.data.map((o) => [o.client_order_id, o.status]),
      [
        ["k-2", "CANCELED"],
        ["k-3", "CANCELED"],
      ],
    );
    const listed = await invokeReq(handler, api("GET", `${ORDERS}?status=CANCELED`));
    assert.equal(listed.json.data.length, 3);
    const none = await invokeReq(handler, api("DELETE", ORDERS));
    assert.equal(none.status, 404);
    assert.equal(none.json.error.message, "No orders match the specified filters");
  });

  it("previews orders with deterministic amounts and per-order errors", async () => {
    const { handler, getState } = createMockHandler(noOrderProxy);
    const res = await invokeReq(
      handler,
      api("POST", `${ORDERS}/preview`, [
        limitBuy("p-1", { quantity: "100", limit_price: "100.00" }),
        {
          id: "p-2",
          symbol: "XLE",
          side: "SELL",
          quantity: "3",
          order_type: "MARKET",
          time_in_force: "DAY",
        },
        limitBuy("p-3", { symbol: "BADSYM" }),
      ]),
    );
    assert.equal(res.status, 200);
    const [p1, p2, p3] = res.json.data;
    assert.equal(p1.id, "p-1");
    assert.equal(p1.preview.amount.gross_amount, "10000.00");
    assert.deepEqual(p1.preview.buying_power, {
      after: "170000.00",
      before: "180000.00",
      change: "-10000.00",
    });
    assert.deepEqual(p1.preview.positions[0].quantity, {
      after: "220",
      before: "120",
      change: "100",
    });
    assert.deepEqual(p1.preview.errors, []);
    assert.equal(p2.preview.amount.gross_amount, "300.00"); // MARKET -> 100.00 reference
    assert.deepEqual(p2.preview.positions[0].quantity, {
      after: "-43",
      before: "-40",
      change: "-3",
    });
    assert.equal(p3.error.code, 400);
    assert.match(p3.error.message, /BADSYM/);
    assert.equal(getState().orders.length, 0, "preview must not store orders");

    const noIds = await invokeReq(
      handler,
      api("POST", `${ORDERS}/preview`, [limitBuy(undefined), limitBuy(undefined)]),
    );
    assert.equal(noIds.status, 400);
  });

  it("/__mock/fill partially then fully fills, records executions, updates positions", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    await invokeReq(handler, api("POST", ORDERS, [limitBuy("f-1")]));

    const part = await invokeReq(
      handler,
      withBody("POST", "/__mock/fill", { client_order_id: "f-1", quantity: "4" }),
    );
    assert.equal(part.status, 200);
    assert.equal(part.json.order.status, "PARTIALLY_FILLED");
    assert.equal(part.json.order.filled_quantity, "4");
    assert.equal(part.json.order.leaves_quantity, "6");
    assert.equal(part.json.execution.price, "150.00");

    const rest = await invokeReq(
      handler,
      withBody("POST", "/__mock/fill", { client_order_id: "f-1" }),
    );
    assert.equal(rest.json.order.status, "FILLED");
    assert.equal(rest.json.order.average_fill_price, "150.00");

    const execs = await invokeReq(handler, api("GET", "/v1/accounts/19816/executions"));
    assert.deepEqual(
      execs.json.data.map((e) => e.quantity),
      ["4", "6"],
    );
    assert.equal(execs.json.data[0].account_id, undefined);

    const pos = await invokeReq(
      handler,
      api("GET", `/v1/accounts/19816/positions/${INSTRUMENT_IDS.AAPL}`),
    );
    assert.equal(pos.json.data.quantity, "130");
    // (120 x 198.50 + 10 x 150.00) / 130 = 194.769... -> 194.77
    assert.equal(pos.json.data.avg_price, "194.77");

    const over = await invokeReq(
      handler,
      withBody("POST", "/__mock/fill", { client_order_id: "f-1" }),
    );
    assert.equal(over.status, 400);

    // Covering the whole XLE short removes the position.
    await invokeReq(
      handler,
      api("POST", ORDERS, [
        limitBuy("cover", { symbol: "XLE", quantity: "40", limit_price: "92.00" }),
      ]),
    );
    await invokeReq(handler, withBody("POST", "/__mock/fill", { client_order_id: "cover" }));
    const after = await invokeReq(handler, api("GET", "/v1/accounts/19816/positions"));
    assert.ok(!after.json.data.some((p) => p.symbol === "XLE"));
  });
});

describe("submit scenarios (P3-01)", () => {
  it("drop: stores the orders, then destroys the socket", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    await setScenario(handler, { submit: "drop" });
    const res = await invokeOrDestroy(handler, api("POST", ORDERS, [limitBuy("d-1")]));
    assert.equal(res.destroyed, true);
    const found = await invokeReq(handler, api("GET", `${ORDERS}?order_ids=d-1`));
    assert.equal(found.json.data[0].status, "NEW");
  });

  it("risk_reject_first: 400 naming the first order; the others are stored", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    await setScenario(handler, { submit: "risk_reject_first" });
    const res = await invokeReq(handler, api("POST", ORDERS, [limitBuy("a"), limitBuy("b")]));
    assert.equal(res.status, 400);
    assert.equal(res.json.error.code, 400);
    assert.equal(res.json.error.details[0].subject, "order:a");
    assert.equal(res.json.error.details[0].type, "BUYING_POWER");
    const listed = await invokeReq(handler, api("GET", `${ORDERS}?order_ids=a,b`));
    assert.deepEqual(
      listed.json.data.map((o) => o.client_order_id),
      ["b"],
    );
  });

  it("status_422: rejects the whole batch and stores nothing; reset restores ok", async () => {
    const { handler, getState } = createMockHandler(noOrderProxy);
    await setScenario(handler, { submit: "status_422" });
    const res = await invokeReq(handler, api("POST", ORDERS, [limitBuy("q")]));
    assert.equal(res.status, 422);
    assert.equal(getState().orders.length, 0);
    await invokeReq(handler, withBody("POST", "/__mock/reset", ""));
    const ok = await invokeReq(handler, api("POST", ORDERS, [limitBuy("q")]));
    assert.equal(ok.status, 200);
  });

  it("timeout: stores the orders and never answers (real socket)", async () => {
    const server = http.createServer(createMockHandler({ ...noOrderProxy, holdMs: 400 }).handler);
    await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
    const { port } = server.address();
    const call = (method, path, body) =>
      new Promise((resolve, reject) => {
        const req = http.request(
          { host: "127.0.0.1", port, method, path, headers: AUTH, timeout: 150 },
          (res) => {
            let raw = "";
            res.on("data", (c) => (raw += c));
            res.on("end", () => resolve({ status: res.statusCode, json: JSON.parse(raw) }));
          },
        );
        req.on("timeout", () => {
          req.destroy();
          resolve({ timedOut: true });
        });
        req.on("error", reject);
        req.end(body === undefined ? "" : JSON.stringify(body));
      });
    try {
      await call("POST", "/__mock/scenario", { submit: "timeout" });
      const res = await call("POST", ORDERS, [limitBuy("t-1")]);
      assert.deepEqual(res, { timedOut: true });
      const found = await call("GET", `${ORDERS}?order_ids=t-1`);
      assert.equal(found.status, 200);
      assert.equal(found.json.data.length, 1);
      assert.equal(found.json.data[0].status, "NEW");
    } finally {
      server.closeAllConnections();
      await new Promise((resolve) => server.close(resolve));
    }
  });
});

describe("position instructions (P3-01)", () => {
  const INSTR = "/v1/accounts/19816/positions/instructions";
  const exercise = (id, quantity = "1") => ({
    client_instruction_id: id,
    instruction_type: "EXERCISE",
    instrument_id: INSTRUMENT_IDS.TSLA_CALL,
    quantity,
  });

  it("accepts (SENT), lists, rejects duplicates and oversize, cancels", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    const ok = await invokeReq(handler, api("POST", INSTR, [exercise("i-1")]));
    assert.equal(ok.status, 200);
    assert.equal(ok.json.data[0].status, "SENT");
    assert.equal(ok.json.data[0].symbol, TSLA_CALL_OSI);

    const listed = await invokeReq(handler, api("GET", INSTR));
    assert.equal(listed.json.data.length, 1);

    const partial = await invokeReq(
      handler,
      api("POST", INSTR, [exercise("i-1"), exercise("i-2")]),
    );
    assert.equal(partial.status, 207);
    assert.equal(partial.json.data[0].rejection.reason, "DUPLICATE_INSTRUCTION");
    assert.equal(partial.json.data[1].status, "SENT");

    const tooMany = await invokeReq(handler, api("POST", INSTR, [exercise("i-3", "5")]));
    assert.equal(tooMany.status, 400);
    assert.equal(tooMany.json.data[0].rejection.reason, "INSUFFICIENT_POSITION");
    // Rejected rows are never persisted.
    const after = await invokeReq(handler, api("GET", INSTR));
    assert.equal(after.json.data.length, 2);

    const cancel = await invokeReq(handler, api("DELETE", `${INSTR}/${ok.json.data[0].id}`));
    assert.equal(cancel.json.data.status, "CANCEL_REQUESTED");
  });

  it("reject_duplicate scenario: 409 with every row REJECTED", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    await setScenario(handler, { instruction: "reject_duplicate" });
    const res = await invokeReq(handler, api("POST", INSTR, [exercise("x-1")]));
    assert.equal(res.status, 409);
    assert.equal(res.json.error.code, 409);
    assert.equal(res.json.data[0].status, "REJECTED");
    assert.ok(res.json.data[0].rejection_reason.startsWith("Duplicate exercise instruction"));
  });

  it("timeout scenario stores the instruction and holds the response", async () => {
    const { handler, getState } = createMockHandler({ ...noOrderProxy, holdMs: 10 });
    await setScenario(handler, { instruction: "timeout" });
    const res = await invokeOrDestroy(handler, api("POST", INSTR, [exercise("t-1")]));
    assert.equal(res.destroyed, true);
    assert.equal(getState().instructions[0].client_instruction_id, "t-1");
  });

  it("timeout scenario: the held instruction is found by client_instruction_id (P6-04)", async () => {
    const { handler } = createMockHandler({ ...noOrderProxy, holdMs: 10 });
    await setScenario(handler, { instruction: "timeout" });
    const res = await invokeOrDestroy(handler, api("POST", INSTR, [exercise("ipi-t-2")]));
    assert.equal(res.destroyed, true);
    // What the app does next (SAFETY.md §5): GET the list filtered by contract and look
    // for its client_instruction_id. It is there, so the outcome is "accepted".
    const listed = await invokeReq(
      handler,
      api("GET", `${INSTR}?instrument_id=${INSTRUMENT_IDS.TSLA_CALL}`),
    );
    assert.deepEqual(
      listed.json.data.map((r) => [r.client_instruction_id, r.status]),
      [["ipi-t-2", "SENT"]],
    );
  });

  it("rejected instructions only appear in the POST response, never in the list", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    await setScenario(handler, { instruction: "reject_duplicate" });
    const res = await invokeReq(handler, api("POST", INSTR, [exercise("ipi-r-1")]));
    assert.equal(res.json.data[0].client_instruction_id, "ipi-r-1");
    assert.equal(res.json.data[0].rejection.reason, "DUPLICATE_INSTRUCTION");
    const listed = await invokeReq(handler, api("GET", INSTR));
    assert.deepEqual(listed.json.data, []);
  });
});

describe("expiring option control (P6-04 / P6-05)", () => {
  const add = (handler, body) =>
    invokeReq(handler, withBody("POST", "/__mock/expiring-option", body));

  it("adds a contract expiring today (New York) and a long position in 19816", async () => {
    const { handler, getState } = createMockHandler(noOrderProxy);
    const res = await add(handler, { strike: "245.00", type: "CALL", quantity: "2" });
    assert.equal(res.status, 200);
    const today = newYorkToday();
    const yymmdd = today.slice(2).replaceAll("-", "");
    // Exact 21-char OSI with its two spaces.
    assert.equal(res.json.symbol, `TSLA  ${yymmdd}C00245000`);
    assert.equal(res.json.symbol.length, 21);
    assert.equal(res.json.expiry, today);

    const positions = await invokeReq(handler, api("GET", "/v1/accounts/19816/positions"));
    const held = positions.json.data.find((p) => p.symbol === res.json.symbol);
    assert.equal(held.position_type, "LONG");
    assert.equal(held.quantity, "2");
    assert.equal(held.underlying_instrument_id, INSTRUMENT_IDS.TSLA);
    assert.ok(getState().optionContracts.some((c) => c.id === res.json.instrument_id));

    // Adding it again increases the position; it can then be exercised.
    await add(handler, { strike: "245.00", type: "CALL", quantity: "1" });
    const after = getState().positions[19816].find((p) => p.symbol === res.json.symbol);
    assert.equal(after.quantity, "3");
    const ex = await invokeReq(
      handler,
      api("POST", "/v1/accounts/19816/positions/instructions", [
        {
          client_instruction_id: "ipi-e-1",
          instruction_type: "EXERCISE",
          instrument_id: res.json.instrument_id,
          quantity: "3",
        },
      ]),
    );
    assert.equal(ex.status, 200);
    assert.equal(ex.json.data[0].symbol, res.json.symbol);
  });

  it("puts with fractional strikes and explicit expiry; rejects bad input", async () => {
    const { handler } = createMockHandler(noOrderProxy);
    const put = await add(handler, { strike: "247.5", type: "PUT", expiry: "2026-12-18" });
    assert.equal(put.json.symbol, "TSLA  261218P00247500");
    for (const body of [
      { strike: 245 },
      { strike: "245", type: "STRADDLE" },
      { strike: "245", quantity: "1.5" },
      { strike: "245", expiry: "12/18/2026" },
    ]) {
      const bad = await add(handler, body);
      assert.equal(bad.status, 400, JSON.stringify(body));
    }
  });

  it("newYorkToday follows New York time, not UTC", () => {
    // 03:00 UTC on Dec 10 is still Dec 9 in New York (EST).
    assert.equal(newYorkToday(new Date("2026-12-10T03:00:00Z")), "2026-12-09");
    // 05:30 UTC is Dec 10 there.
    assert.equal(newYorkToday(new Date("2026-12-10T05:30:00Z")), "2026-12-10");
  });
});

// ---------------------------------------------------------------------------
// Omni AI (Phase 4)
// ---------------------------------------------------------------------------

describe("omni (P4)", () => {
  const OMNI = "/v1/omni-ai";
  const noOmniProxy = { proxy: () => assert.fail("omni routes must not reach Prism") };
  const CAPS = ["PREFILL_ORDER", "OPEN_CHART", "OPEN_SCREENER", "OPEN_ENTITLEMENT_CONSENT"];

  async function send(handler, text, threadId) {
    const path = threadId ? `${OMNI}/threads/${threadId}/messages` : `${OMNI}/threads`;
    const body = threadId
      ? { text, capabilities: CAPS, account_id: 19816 }
      : { type: "instant", text, capabilities: CAPS, account_id: 19816 };
    const res = await invokeReq(handler, api("POST", path, body));
    assert.equal(res.status, 200, JSON.stringify(res.json));
    return res.json.data;
  }

  const poll = (handler, id) => invokeReq(handler, api("GET", `${OMNI}/responses/${id}`));
  const actionOf = (response) =>
    response.content.parts.find((p) => p.type === "structured_action").action;

  it("parses order text exactly as typed", () => {
    assert.deepEqual(parseOrderText("Buy 1 AAPL at 150 limit"), {
      symbol: "AAPL",
      side: "BUY",
      quantity: "1",
      order_type: "LIMIT",
      time_in_force: "DAY",
      limit_price: "150",
    });
    assert.equal(parseOrderText("sell 10 xle @ 89.40").limit_price, "89.40");
    assert.equal(parseOrderText("buy 2 shares of TSLA").order_type, "MARKET");
    assert.equal(parseOrderText("how are markets today?"), null);
  });

  it("done-when: 'Buy 1 AAPL at 150 limit' → running (thinking) → succeeded with a NEW prefill", async () => {
    const { handler } = createMockHandler(noOmniProxy);
    const sent = await send(handler, "Buy 1 AAPL at 150 limit");
    assert.match(sent.response_id, /^[0-9a-f-]{36}$/);
    assert.equal(sent.user_message_seq, 1);

    // Before any poll the thread's active response is queued.
    const queued = await invokeReq(
      handler,
      api("GET", `${OMNI}/threads/${sent.thread_id}/response`),
    );
    assert.equal(queued.json.data.status, "queued");

    const first = await poll(handler, sent.response_id);
    assert.equal(first.json.data.status, "running");
    assert.equal(first.json.data.content.parts[0].type, "thinking");

    const done = await poll(handler, sent.response_id);
    assert.equal(done.json.data.status, "succeeded");
    const part = done.json.data.content.parts.find((p) => p.type === "structured_action");
    assert.match(part.action_id, /^act-/);
    assert.equal(part.clicked, false);
    assert.deepEqual(part.action, {
      prefill_order: {
        action_type: "NEW",
        orders: [
          {
            symbol: "AAPL",
            side: "BUY",
            quantity: "1",
            order_type: "LIMIT",
            time_in_force: "DAY",
            limit_price: "150",
          },
        ],
      },
    });

    // Terminal: polling again returns the same snapshot; the thread has both messages.
    const again = await poll(handler, sent.response_id);
    assert.deepEqual(again.json.data, done.json.data);
    const idle = await invokeReq(handler, api("GET", `${OMNI}/threads/${sent.thread_id}/response`));
    assert.equal(idle.json.data, null);
    const msgs = await invokeReq(handler, api("GET", `${OMNI}/threads/${sent.thread_id}/messages`));
    assert.deepEqual(
      msgs.json.data.map((m) => [m.seq, m.role, m.outcome]),
      [
        [1, "USER", "completed"],
        [2, "ASSISTANT", "completed"],
      ],
    );
    assert.equal(msgs.json.data[1].id, done.json.data.output_message_id);
    const threads = await invokeReq(handler, api("GET", `${OMNI}/threads?account_id=19816`));
    assert.deepEqual(
      threads.json.data.map((t) => t.title),
      ["Buy 1 AAPL at 150 limit"],
    );
    const unlinked = await invokeReq(handler, api("GET", `${OMNI}/threads`));
    assert.deepEqual(unlinked.json.data, []);
  });

  it("entitlements: not enabled → agreements → consent → enabled → opt-out", async () => {
    const { handler } = createMockHandler(noOmniProxy);
    const status = () =>
      invokeReq(handler, api("GET", `${OMNI}/entitlement-status?account_id=19816`));
    assert.deepEqual((await status()).json.data, [
      { account_id: 19816, enabled: false, entitlement_code: "omni.account_data" },
    ]);
    const agreements = await invokeReq(handler, api("GET", `${OMNI}/entitlement-agreements`));
    const [agreement] = agreements.json.data;
    assert.equal(agreement.agreement_key, "omni_account_data_access");

    const granted = await invokeReq(
      handler,
      api("POST", `${OMNI}/entitlements`, {
        agreement_id: agreement.agreement_id,
        entitlement_codes: agreement.entitlement_codes,
        account_ids: [19816],
      }),
    );
    assert.equal(granted.status, 200);
    assert.equal(granted.json.data[0].account_id, 19816);
    assert.equal((await status()).json.data[0].enabled, true);
    // The other account is untouched.
    const all = await invokeReq(handler, api("GET", `${OMNI}/entitlement-status`));
    assert.deepEqual(
      all.json.data.map((s) => [s.account_id, s.enabled]),
      [
        [19816, true],
        [22070, false],
      ],
    );

    const out = await invokeReq(
      handler,
      api("POST", `${OMNI}/entitlements/opt-out`, {
        account_ids: [19816],
        entitlement_codes: ["omni.account_data"],
      }),
    );
    assert.equal(out.json.data[0].enabled, false);
    assert.equal((await status()).json.data[0].enabled, false);

    // Validation: bad agreement 400, unknown account 403.
    const bad = await invokeReq(
      handler,
      api("POST", `${OMNI}/entitlements`, {
        agreement_id: "nope",
        entitlement_codes: ["omni.account_data"],
        account_ids: [19816],
      }),
    );
    assert.equal(bad.status, 400);
    const forbidden = await invokeReq(
      handler,
      api("POST", `${OMNI}/entitlements/opt-out`, {
        account_ids: [1],
        entitlement_codes: ["omni.account_data"],
      }),
    );
    assert.equal(forbidden.status, 403);
  });

  it("modify and cancel scenarios target the account's open orders", async () => {
    const { handler } = createMockHandler(noOmniProxy);
    await invokeReq(handler, api("POST", ORDERS, [limitBuy("c-1"), limitBuy("c-2")]));
    const open = (await invokeReq(handler, api("GET", ORDERS))).json.data;

    await setScenario(handler, { omni: "modify" });
    let sent = await send(handler, "Move my AAPL order to 151");
    await poll(handler, sent.response_id);
    let done = (await poll(handler, sent.response_id)).json.data;
    assert.deepEqual(actionOf(done).prefill_order, {
      action_type: "MODIFY",
      orders: [{ account_id: 19816, order_id: open[0].id, limit_price: "151.00" }],
    });

    await setScenario(handler, { omni: "cancel" });
    sent = await send(handler, "Cancel my orders", sent.thread_id);
    await poll(handler, sent.response_id);
    done = (await poll(handler, sent.response_id)).json.data;
    const cancel = actionOf(done).prefill_order;
    assert.equal(cancel.action_type, "CANCEL");
    assert.deepEqual(
      cancel.orders.map((o) => o.order_id),
      open.map((o) => o.id),
    );
    // Omni never changes orders itself.
    const after = (await invokeReq(handler, api("GET", ORDERS))).json.data;
    assert.deepEqual(
      after.map((o) => o.status),
      ["NEW", "NEW"],
    );
  });

  it("open_chart scenario returns an open_chart action", async () => {
    const { handler } = createMockHandler(noOmniProxy);
    await setScenario(handler, { omni: "open_chart" });
    const sent = await send(handler, "buy 1 TSLA");
    await poll(handler, sent.response_id);
    const done = (await poll(handler, sent.response_id)).json.data;
    assert.deepEqual(actionOf(done), { open_chart: { symbol: "TSLA", timeframe: "1D" } });
  });

  it("open_screener scenario returns an open_screener action (Phase 5)", async () => {
    const { handler } = createMockHandler(noOmniProxy);
    await setScenario(handler, { omni: "open_screener" });
    const sent = await send(handler, "show me big tech");
    await poll(handler, sent.response_id);
    const done = (await poll(handler, sent.response_id)).json.data;
    const action = actionOf(done).open_screener;
    assert.equal(action.filters.length, 3);
    assert.equal(action.filters[1].right[0].value, 10000000000);
    assert.deepEqual(action.sorts, [{ direction: "DESC", field: { name: "market_cap" } }]);
  });

  it("steered scenario continues in another response that succeeds", async () => {
    const { handler } = createMockHandler(noOmniProxy);
    await setScenario(handler, { omni: "steered" });
    const sent = await send(handler, "Buy 1 AAPL at 150 limit");
    assert.equal((await poll(handler, sent.response_id)).json.data.status, "running");
    const steered = (await poll(handler, sent.response_id)).json.data;
    assert.equal(steered.status, "steered");
    assert.match(steered.continued_in_response_id, /^[0-9a-f-]{36}$/);
    const next = steered.continued_in_response_id;
    assert.equal((await poll(handler, next)).json.data.status, "running");
    const done = (await poll(handler, next)).json.data;
    assert.equal(done.status, "succeeded");
    assert.equal(done.thread_id, sent.thread_id);
    assert.equal(actionOf(done).prefill_order.action_type, "NEW");
    const msgs = await invokeReq(handler, api("GET", `${OMNI}/threads/${sent.thread_id}/messages`));
    assert.deepEqual(
      msgs.json.data.map((m) => m.outcome),
      ["completed", "steered", "completed"],
    );
  });

  it("interrupted scenario fails with execution_interrupted", async () => {
    const { handler } = createMockHandler(noOmniProxy);
    await setScenario(handler, { omni: "interrupted" });
    const sent = await send(handler, "Buy 1 AAPL at 150 limit");
    await poll(handler, sent.response_id);
    const done = (await poll(handler, sent.response_id)).json.data;
    assert.equal(done.status, "failed");
    assert.equal(done.error.code, "execution_interrupted");
  });

  it("cancels a running response once, feedback on assistant messages, validation", async () => {
    const { handler } = createMockHandler(noOmniProxy);
    const sent = await send(handler, "hello");
    await poll(handler, sent.response_id);
    const del = () => invokeReq(handler, api("DELETE", `${OMNI}/responses/${sent.response_id}`));
    assert.deepEqual((await del()).json.data, { canceled: true });
    assert.deepEqual((await del()).json.data, { canceled: false });
    const r = (await poll(handler, sent.response_id)).json.data;
    assert.equal(r.status, "canceled");

    const fb = await invokeReq(
      handler,
      api("POST", `${OMNI}/messages/${r.output_message_id}/feedback`, {
        score: -1,
        comment: "stopped",
        account_id: 19816,
      }),
    );
    assert.equal(fb.status, 200);
    assert.ok(fb.json.data.feedback_id);
    const msgs = await invokeReq(handler, api("GET", `${OMNI}/threads/${sent.thread_id}/messages`));
    const user = msgs.json.data[0];
    const onUser = await invokeReq(
      handler,
      api("POST", `${OMNI}/messages/${user.id}/feedback`, { score: 1 }),
    );
    assert.equal(onUser.status, 400);

    const noType = await invokeReq(handler, api("POST", `${OMNI}/threads`, { text: "hi" }));
    assert.equal(noType.status, 422);
    const noText = await invokeReq(handler, api("POST", `${OMNI}/threads`, { type: "instant" }));
    assert.equal(noText.status, 400);
    const missing = await poll(handler, "00000000-0000-0000-0000-000000000000");
    assert.equal(missing.status, 404);
    const badScenario = await setScenario(handler, { omni: "nope" });
    assert.equal(badScenario.status, 400);
  });

  it("is cleared by /__mock/reset", async () => {
    const { handler, getState, getScenario } = createMockHandler(noOmniProxy);
    await send(handler, "hello");
    await setScenario(handler, { omni: "steered" });
    await invokeReq(handler, withBody("POST", "/__mock/reset", ""));
    assert.deepEqual(getState().omni.threads, []);
    assert.equal(getState().omni.entitlements[19816], false);
    assert.equal(getScenario().omni, "auto");
  });
});

describe("screeners (P5-01, P5-02)", () => {
  const authed = (method, url, body) => {
    const req = body === undefined ? withBody(method, url, "") : withBody(method, url, body);
    req.headers = AUTH;
    return req;
  };
  const noProxy = () => assert.fail("screener routes must not be proxied");
  const symbols = (res) =>
    res.json.data.map((row) => row.find((c) => c.field.name === "symbol").value);

  it("serves a catalog whose struct-of-arrays line up", async () => {
    const { handler } = createMockHandler({ proxy: noProxy });
    const res = await invokeReq(handler, authed("GET", "/v1/screener/catalog"));
    assert.equal(res.status, 200);
    const { fields, kinds, operators_by_value_type: ops } = res.json.data;
    assert.equal(fields.name.length, fields.display_name.length);
    assert.equal(fields.name.length, fields.kind.length);
    assert.ok(fields.kind.every((k) => k < kinds.length));
    assert.ok(fields.name.includes("market_cap"));
    assert.deepEqual(ops.ANALYST_RATING, ["EQUAL", "ONE_OF", "IS_NULL", "IS_NOT_NULL"]);
  });

  it("filters, sorts and prepends instrument_id; numbers stay strings", async () => {
    const { handler } = createMockHandler({ proxy: noProxy });
    const res = await invokeReq(
      handler,
      authed("POST", "/v1/screener", {
        filters: [
          {
            left: { name: "market_cap" },
            op: { name: "GREATER_OR_EQUAL" },
            right: [{ value: "10000000000" }],
          },
        ],
        sorts: [{ field: { name: "market_cap" }, direction: "DESC" }],
        columns: [
          { name: "symbol" },
          { name: "market_cap" },
          { name: "change_pct", lookback: "ONE_WEEK" },
        ],
      }),
    );
    assert.equal(res.status, 200);
    assert.deepEqual(symbols(res), ["AAPL", "TSLA", "XLE", "GME"]);
    const first = res.json.data[0];
    assert.deepEqual(first[0], {
      field: { name: "instrument_id" },
      name: "Instrument ID",
      value: INSTRUMENT_IDS.AAPL,
    });
    assert.equal(first[2].type, "CURR_USD");
    assert.equal(first[2].value, "3150000000000");
    assert.equal(first[3].name, "Change (Lookback) % (1w)");
    assert.equal(first[3].field.lookback, "ONE_WEEK");
    assert.equal(res.json.metadata.total_items, 4);
    assert.equal(res.json.metadata.next_page_token, null);
  });

  it("never includes options and supports text, ONE_OF, BETWEEN and IS_NULL", async () => {
    const { handler } = createMockHandler({ proxy: noProxy });
    const run = (filters) =>
      invokeReq(
        handler,
        authed("POST", "/v1/screener", {
          filters,
          sorts: [{ field: { name: "symbol" }, direction: "ASC" }],
        }),
      );
    assert.ok(!symbols(await run([])).includes(TSLA_CALL_OSI));
    assert.deepEqual(
      symbols(
        await run([
          {
            left: { name: "symbol" },
            op: { name: "BEGINS_WITH", args: ["CASE_INSENSITIVE"] },
            right: [{ value: "t" }],
          },
        ]),
      ),
      ["TSLA"],
    );
    assert.deepEqual(
      symbols(
        await run([
          {
            left: { name: "consensus_rating" },
            op: { name: "ONE_OF" },
            right: [{ value: "BUY" }, { value: "STRONG_BUY" }],
          },
        ]),
      ),
      ["AAPL", "TSLA"],
    );
    assert.deepEqual(
      symbols(
        await run([
          {
            left: { name: "price" },
            op: { name: "BETWEEN" },
            right: [{ value: "1" }, { value: "100" }],
          },
        ]),
      ),
      ["GME", "NOSH", "PROH", "XLE"],
    );
    assert.deepEqual(
      symbols(await run([{ left: { name: "consensus_rating" }, op: { name: "IS_NULL" } }])),
      ["XLE"],
    );
    // Unenabled filters are skipped.
    assert.equal(symbols(await run([{ left: { name: "sector" } }])).length, 6);
  });

  it("pages with page_size and an opaque page_token", async () => {
    const { handler } = createMockHandler({ proxy: noProxy });
    const sorts = [{ field: { name: "symbol" }, direction: "ASC" }];
    const p1 = await invokeReq(handler, authed("POST", "/v1/screener", { page_size: 4, sorts }));
    assert.deepEqual(symbols(p1), ["AAPL", "GME", "NOSH", "PROH"]);
    assert.equal(p1.json.metadata.total_items, 6);
    const token = p1.json.metadata.next_page_token;
    assert.ok(token);
    const p2 = await invokeReq(
      handler,
      authed("POST", "/v1/screener", { page_token: token, sorts }),
    );
    assert.deepEqual(symbols(p2), ["TSLA", "XLE"]);
    assert.equal(p2.json.metadata.next_page_token, null);
  });

  it("refuses unknown fields, wrong value counts and bad literals", async () => {
    const { handler } = createMockHandler({ proxy: noProxy });
    const run = (f) => invokeReq(handler, authed("POST", "/v1/screener", { filters: [f] }));
    const status = async (f) => (await run(f)).status;
    assert.equal(
      await status({ left: { name: "nope" }, op: { name: "EQUAL" }, right: [{ value: "1" }] }),
      400,
    );
    assert.equal(
      await status({ left: { name: "price" }, op: { name: "BETWEEN" }, right: [{ value: "1" }] }),
      400,
    );
    assert.equal(
      await status({
        left: { name: "symbol" },
        op: { name: "GREATER_THAN" },
        right: [{ value: "A" }],
      }),
      400,
    );
    assert.equal(
      await status({ left: { name: "price" }, op: { name: "EQUAL" }, right: [{ value: "abc" }] }),
      422,
    );
    assert.equal(
      await status({
        left: { name: "earnings_per_share", period: "ANNUAL" },
        op: { name: "EQUAL" },
        right: [{ value: "1" }],
      }),
      400,
    );
  });

  it("saved screener CRUD persists until reset", async () => {
    const { handler } = createMockHandler({ proxy: noProxy });
    const list = await invokeReq(handler, authed("GET", "/v1/saved-screeners"));
    assert.equal(list.status, 200);
    assert.deepEqual(
      list.json.data.map((s) => s.name),
      ["Over $10B"],
    );

    const created = await invokeReq(
      handler,
      authed("POST", "/v1/saved-screeners", {
        name: "Cheap",
        filters: [{ left: { name: "price" }, op: { name: "LESS_THAN" }, right: [{ value: "50" }] }],
        columns: [{ name: "symbol" }],
      }),
    );
    assert.equal(created.status, 200);
    const id = created.json.data.id;
    assert.equal(created.json.data.shared, false);
    assert.deepEqual(created.json.data.columns, [{ name: "symbol" }]);

    const patched = await invokeReq(
      handler,
      authed("PATCH", `/v1/saved-screeners/${id}`, { name: "Cheap stocks", columns: [] }),
    );
    assert.equal(patched.status, 200);
    assert.equal(patched.json.data.name, "Cheap stocks");
    assert.equal(patched.json.data.columns, undefined);
    assert.equal(patched.json.data.filters.length, 1, "absent = unchanged");

    const patchStatus = async (body) =>
      (await invokeReq(handler, authed("PATCH", `/v1/saved-screeners/${id}`, body))).status;
    assert.equal(await patchStatus({ name: "" }), 400);
    assert.equal(await patchStatus({ column: [] }), 422);
    assert.equal((await invokeReq(handler, authed("GET", "/v1/saved-screeners/123"))).status, 400);
    assert.equal(
      (
        await invokeReq(
          handler,
          authed("GET", "/v1/saved-screeners/00000000-0000-4000-8000-000000000000"),
        )
      ).status,
      404,
    );

    assert.equal(
      (await invokeReq(handler, authed("DELETE", `/v1/saved-screeners/${id}`))).status,
      200,
    );
    assert.equal(
      (await invokeReq(handler, authed("GET", `/v1/saved-screeners/${id}`))).status,
      404,
    );

    await invokeReq(handler, authed("POST", "/v1/saved-screeners", { name: "Temp", filters: [] }));
    await invoke(handler, { method: "POST", url: "/__mock/reset" });
    const after = await invokeReq(handler, authed("GET", "/v1/saved-screeners"));
    assert.deepEqual(
      after.json.data.map((s) => s.name),
      ["Over $10B"],
    );
  });

  it("Phase 5 done-when: a saved screener's results land in a watchlist (duplicates skipped)", async () => {
    const { handler } = createMockHandler({ proxy: noProxy });
    const [saved] = (await invokeReq(handler, authed("GET", "/v1/saved-screeners"))).json.data;
    const results = await invokeReq(
      handler,
      authed("POST", "/v1/screener", { filters: saved.filters, sorts: saved.sorts }),
    );
    const ids = results.json.data.map((row) => row[0].value);
    assert.equal(ids.length, 4);
    const statuses = [];
    for (const id of ids) {
      const r = await invokeReq(
        handler,
        authed("POST", `/v1/watchlists/${WATCHLIST_IDS.CORE}/items`, { instrument_id: id }),
      );
      statuses.push(r.status);
    }
    // Core already holds AAPL, XLE and TSLA: only GME is new.
    assert.deepEqual(statuses, [409, 409, 409, 200]);
    const detail = await invokeReq(handler, authed("GET", `/v1/watchlists/${WATCHLIST_IDS.CORE}`));
    assert.ok(detail.json.data.items.some((it) => it.instrument?.symbol === "GME"));
  });
});

describe("moving prices for alerts (P5-03)", () => {
  const AAPL = INSTRUMENT_IDS.AAPL;
  const snapshotUrl = `/v1/market-data/snapshot?instrument_ids=${AAPL}`;
  const aaplSnap = async (handler) =>
    (await invoke(handler, { url: snapshotUrl, headers: AUTH })).json.data[0];

  it("stamps each served quote with the request time (practice resting fills need it)", async () => {
    const { handler, getState } = createMockHandler();
    const before = Date.now();
    const snap = await aaplSnap(handler);
    const after = Date.now();
    for (const key of ["bid_timestamp", "ask_timestamp"]) {
      const t = new Date(snap.last_quote[key]).getTime();
      assert.ok(t >= before && t <= after, `${key} is the request time`);
    }
    assert.equal(getState().snapshots[AAPL].last_quote.bid_timestamp, undefined, "seed unchanged");
  });

  it("static by default: repeated polls return the same price", async () => {
    const { handler, getScenario } = createMockHandler();
    assert.equal(getScenario().prices, "static");
    assert.equal((await aaplSnap(handler)).last_trade.price, "210.12");
    assert.equal((await aaplSnap(handler)).last_trade.price, "210.12");
  });

  it("done-when: ramp_up walks AAPL across a 214.00 alert threshold over successive polls", async () => {
    const { handler, getState } = createMockHandler();
    const set = await invokeReq(
      handler,
      withBody("POST", "/__mock/scenario", { prices: "ramp_up" }),
    );
    assert.equal(set.status, 200);
    // Step = 1 % of the 208.10 previous close = 2.08 per poll.
    const seen = [];
    for (let i = 0; i < 3; i += 1) {
      seen.push((await aaplSnap(handler)).last_trade.price);
    }
    assert.deepEqual(seen, ["212.20", "214.28", "216.36"]);
    const crossedAt = seen.findIndex((p) => toCents(p) >= toCents("214.00"));
    assert.equal(crossedAt, 1, "below the threshold first, above it on a later poll");

    const snap = await aaplSnap(handler); // 218.44
    assert.equal(snap.session.change, "10.34");
    assert.equal(snap.session.change_percent, "4.9688");
    assert.equal(snap.last_quote.midpoint, "218.44");
    assert.equal(snap.last_quote.bid, "218.42");
    assert.equal(snap.session.high, "218.44");

    // The AAPL position follows: 120 × 218.44 = 26212.80; P&L vs the 23820.00 cost.
    const pos = getState().positions[19816].find((p) => p.instrument_id === AAPL);
    assert.equal(pos.instrument_price, "218.44");
    assert.equal(pos.market_value, "26212.80");
    assert.equal(pos.unrealized_pnl, "2392.80");
    // Option contracts are not moved.
    assert.equal(getState().snapshots[INSTRUMENT_IDS.TSLA_CALL].last_trade.price, "4.00");
  });

  it("ramp_down moves the other way; reset restores the seed", async () => {
    const { handler, getScenario } = createMockHandler();
    await invokeReq(handler, withBody("POST", "/__mock/scenario", { prices: "ramp_down" }));
    assert.equal((await aaplSnap(handler)).last_trade.price, "208.04");
    await invoke(handler, { method: "POST", url: "/__mock/reset" });
    assert.equal(getScenario().prices, "static");
    assert.equal((await aaplSnap(handler)).last_trade.price, "210.12");
  });

  it("POST /__mock/price sets a stock's price (short position P&L included)", async () => {
    const { handler, getState } = createMockHandler();
    const ok = await invokeReq(
      handler,
      withBody("POST", "/__mock/price", { symbol: "XLE", price: "90.5" }),
    );
    assert.equal(ok.status, 200);
    assert.deepEqual(ok.json, { ok: true, instrument_id: INSTRUMENT_IDS.XLE, price: "90.50" });
    const xle = getState().positions[19816].find((p) => p.symbol === "XLE");
    // −40 × 90.50 = −3620.00; P&L = −3620.00 − (−3780.00) = 160.00
    assert.equal(xle.market_value, "-3620.00");
    assert.equal(xle.unrealized_pnl, "160.00");
    assert.equal(xle.unrealized_pnl_pct, "4.2328");

    const byId = await invokeReq(
      handler,
      withBody("POST", "/__mock/price", { instrument_id: AAPL, price: "199.99" }),
    );
    assert.equal(byId.status, 200);
    assert.equal((await aaplSnap(handler)).session.change_percent, "-3.8972");

    for (const body of [
      { symbol: "AAPL", price: "1e3" },
      { symbol: "AAPL", price: 5 },
      { symbol: "AAPL", price: "0" },
      "nope",
    ]) {
      const bad = await invokeReq(handler, withBody("POST", "/__mock/price", body));
      assert.equal(bad.status, 400, JSON.stringify(body));
    }
    const option = await invokeReq(
      handler,
      withBody("POST", "/__mock/price", { symbol: TSLA_CALL_OSI, price: "5.00" }),
    );
    assert.equal(option.status, 404);
    const unknown = await invokeReq(
      handler,
      withBody("POST", "/__mock/price", { symbol: "ZZZZ", price: "5.00" }),
    );
    assert.equal(unknown.status, 404);
  });

  it("rejects unknown prices scenario values", async () => {
    const { handler } = createMockHandler();
    const bad = await invokeReq(handler, withBody("POST", "/__mock/scenario", { prices: "moon" }));
    assert.equal(bad.status, 400);
    assert.match(bad.json.error.message, /prices must be one of static, ramp_up, ramp_down/);
  });
});

describe("short selling data (P6-03, TESTING.md §6 step 5)", () => {
  it("serves cached borrow rates as fractions, by id or symbol; 404 when none is cached", async () => {
    const { handler } = createMockHandler({
      proxy: () => assert.fail("seeded instruments are not proxied"),
    });
    const xle = await invoke(handler, {
      url: `/v1/locates/rates/${INSTRUMENT_IDS.XLE}`,
      headers: AUTH,
    });
    assert.equal(xle.status, 200);
    assert.equal(xle.json.data.instrument_id, INSTRUMENT_IDS.XLE);
    assert.equal(xle.json.data.rate, "0.0030");

    const bySymbol = await invoke(handler, { url: "/v1/locates/rates/GME", headers: AUTH });
    assert.equal(bySymbol.status, 200);
    assert.equal(bySymbol.json.data.instrument_id, INSTRUMENT_IDS.GME);

    const none = await invoke(handler, {
      url: `/v1/locates/rates/${INSTRUMENT_IDS.NOSH}`,
      headers: AUTH,
    });
    assert.equal(none.status, 404);
    assert.equal(none.json.error.code, 404);
  });

  it("proxies borrow rates of unknown instruments to Prism", async () => {
    let proxied = 0;
    const { handler } = createMockHandler({
      proxy: (_req, res) => {
        proxied += 1;
        res.writeHead(200);
        res.end("{}");
      },
    });
    await invoke(handler, { url: "/v1/locates/rates/NOPE", headers: AUTH });
    assert.equal(proxied, 1);
  });

  it("seeds the smoke-test facts: XLE short, Rule 201 per snapshot, 22070 cash", async () => {
    const { handler } = createMockHandler();
    const snaps = await invoke(handler, {
      url: `/v1/market-data/snapshot?instrument_ids=${INSTRUMENT_IDS.XLE},${INSTRUMENT_IDS.GME},${INSTRUMENT_IDS.NOSH}`,
      headers: AUTH,
    });
    const rule201 = Object.fromEntries(
      snaps.json.data.map((s) => [s.symbol, s.short_sale_restricted]),
    );
    assert.deepEqual(rule201, { XLE: false, GME: true, NOSH: null });

    const xle = await invoke(handler, {
      url: `/v1/instruments/${INSTRUMENT_IDS.XLE}`,
      headers: AUTH,
    });
    assert.equal(xle.json.data.shortable_attribute, "EASY_TO_BORROW");
    assert.equal(xle.json.data.is_short_prohibited, false);

    const positions = await invoke(handler, {
      url: "/v1/accounts/19816/positions",
      headers: AUTH,
    });
    const xlePos = positions.json.data.find((p) => p.symbol === "XLE");
    assert.equal(xlePos.position_type, "SHORT");
    assert.equal(xlePos.quantity, "-40");

    const cash = await invoke(handler, { url: "/v1/accounts/22070/balances", headers: AUTH });
    assert.equal(cash.json.data.margin_type, "NONE");
  });
});

describe("markets screen data (P8-01)", () => {
  it("serves the index ETFs by symbol and their snapshots by UUID", async () => {
    const { handler } = createMockHandler({
      proxy: () => assert.fail("seeded ETFs are not proxied"),
    });
    const ids = [];
    for (const symbol of ["SPY", "QQQ", "DIA", "IWM"]) {
      const res = await invoke(handler, { url: `/v1/instruments/${symbol}`, headers: AUTH });
      assert.equal(res.status, 200);
      assert.equal(res.json.data.symbol, symbol);
      assert.equal(res.json.data.id, MARKET_ETF_IDS[symbol]);
      ids.push(res.json.data.id);
    }
    const snaps = await invoke(handler, {
      url: `/v1/market-data/snapshot?instrument_ids=${ids.join(",")}`,
      headers: AUTH,
    });
    assert.deepEqual(
      snaps.json.data.map((s) => [s.symbol, s.last_trade.price, s.session.change]),
      [
        ["SPY", "601.25", "2.85"],
        ["QQQ", "527.80", "-2.15"],
        ["DIA", "441.10", "0.90"],
        ["IWM", "232.45", "0.00"],
      ],
    );
  });

  it("serves US economic events from today to 7 days ahead, honouring filters", async () => {
    const { handler } = createMockHandler({
      proxy: () => assert.fail("economic events are not proxied"),
    });
    const all = await invoke(handler, { url: "/v1/calendars/economic-events", headers: AUTH });
    assert.equal(all.status, 200);
    const events = all.json.data;
    assert.equal(events.length, 10);
    const times = events.map((e) => e.timestamp);
    assert.deepEqual([...times].sort(), times, "sorted by time");
    assert.equal(newYorkToday(new Date(times[0])), newYorkToday());
    for (const e of events) {
      assert.equal(e.country, "US");
      assert.ok(e.estimate === null || typeof e.estimate === "string");
    }

    const high = await invoke(handler, {
      url: "/v1/calendars/economic-events?impact=HIGH",
      headers: AUTH,
    });
    assert.ok(high.json.data.length > 0);
    assert.ok(high.json.data.every((e) => e.impact === "HIGH"));

    const gte = encodeURIComponent(times[2]);
    const lt = encodeURIComponent(times[4]);
    const windowed = await invoke(handler, {
      url: `/v1/calendars/economic-events?timestamp.gte=${gte}&timestamp.lt=${lt}`,
      headers: AUTH,
    });
    assert.deepEqual(
      windowed.json.data.map((e) => e.timestamp),
      times.slice(2, 4),
    );

    const eu = await invoke(handler, {
      url: "/v1/calendars/economic-events?country=EU",
      headers: AUTH,
    });
    assert.deepEqual(eu.json.data, []);

    const bad = await invoke(handler, {
      url: "/v1/calendars/economic-events?timestamp.gte=nope",
      headers: AUTH,
    });
    assert.equal(bad.status, 400);
  });

  it("serves general headlines without instrument_ids and proxies filtered news", async () => {
    let proxied = 0;
    const { handler } = createMockHandler({
      proxy: (_req, res) => {
        proxied += 1;
        res.writeHead(200);
        res.end("{}");
      },
    });
    const res = await invoke(handler, { url: "/v1/news?page_size=20", headers: AUTH });
    assert.equal(res.status, 200);
    assert.equal(res.json.data.length, 6);
    assert.ok(res.json.data[0].published_at > res.json.data[1].published_at, "newest first");
    assert.ok(
      res.json.data.some((n) => !n.url.startsWith("https://")),
      "one link the app must refuse",
    );
    assert.equal(proxied, 0);

    await invoke(handler, { url: `/v1/news?instrument_ids=${INSTRUMENT_IDS.AAPL}`, headers: AUTH });
    assert.equal(proxied, 1);
  });
});
