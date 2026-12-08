import assert from "node:assert/strict";
import http from "node:http";
import { Readable } from "node:stream";
import { describe, it } from "node:test";

import { INSTRUMENT_IDS, TSLA_CALL_OSI, TSLA_OPTION_EXPIRIES, WATCHLIST_IDS } from "./seed.mjs";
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
    assert.deepEqual(getScenario(), { submit: "ok", instruction: "ok", rateLimit: true });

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
    assert.deepEqual(getScenario(), { submit: "ok", instruction: "ok", rateLimit: false });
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
    assert.deepEqual(getScenario(), { submit: "ok", instruction: "ok", rateLimit: false });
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
});
