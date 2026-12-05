import assert from "node:assert/strict";
import { Readable } from "node:stream";
import { describe, it } from "node:test";

import { INSTRUMENT_IDS, TSLA_CALL_OSI, TSLA_OPTION_EXPIRIES } from "./seed.mjs";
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
    assert.deepEqual(getScenario(), { rateLimit: true });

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
    assert.deepEqual(getScenario(), { rateLimit: false });
    const ok = await invoke(handler, { url: "/v1/accounts", headers: AUTH });
    assert.equal(ok.status, 200);
  });

  it("rejects bad JSON, non-boolean rateLimit, and scenarios that don't exist yet", async () => {
    const { handler, getScenario } = createMockHandler();
    const bad = await invokeReq(handler, withBody("POST", "/__mock/scenario", "{nope"));
    assert.equal(bad.status, 400);
    const notBool = await invokeReq(
      handler,
      withBody("POST", "/__mock/scenario", { rateLimit: "yes" }),
    );
    assert.equal(notBool.status, 400);
    const later = await invokeReq(
      handler,
      withBody("POST", "/__mock/scenario", { submit: "timeout" }),
    );
    assert.equal(later.status, 400);
    assert.match(later.json.error.message, /P3-01/);
    assert.deepEqual(getScenario(), { rateLimit: false });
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
