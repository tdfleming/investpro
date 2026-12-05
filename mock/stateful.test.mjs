import assert from "node:assert/strict";
import { describe, it } from "node:test";

import { INSTRUMENT_IDS, TSLA_CALL_OSI } from "./seed.mjs";
import { createMockHandler } from "./stateful.mjs";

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
