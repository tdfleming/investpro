# InvestPro: testing and mock server

There is no ClearStreet sandbox. Everything except the final manual live checks runs
against fakes or a local mock. **No test, script or CI job may ever reach
`api.clearstreet.com` or `api-dev.clearstreet.com`.**

## 1. Test layers

| Layer | Tool | Where | Talks to |
|---|---|---|---|
| Rust unit | `cargo test` | `#[cfg(test)] mod tests` next to the code | `FakeApi`, `FakeDialog`, `FakeClock`, in-memory SQLite |
| Rust contract | `cargo test --features mock-it -- --ignored` | `src-tauri/tests/contract_*.rs` | Prism mock on `localhost:4010` |
| Frontend unit | `pnpm test` (vitest + Testing Library + jsdom) | `*.test.ts(x)` beside the file | mocked `src/lib/ipc.ts` |
| App manual | `pnpm mock` + `pnpm tauri dev` | — | stateful mock on `localhost:4011` |
| Live manual | the user only | — | production, tiny orders (SAFETY.md §8) |

CI (GitHub Actions, once a remote exists) runs Rust unit + frontend unit + lint on
Windows, macOS and Linux. Contract tests run on Linux only (needs Node for Prism).

## 2. Rust test seams

All three are traits injected through app state, so production code never checks "am I in
a test?".

```rust
// src-tauri/src/clearstreet/api.rs
#[async_trait::async_trait]
pub trait ClearStreetApi: Send + Sync {
    async fn get_json(&self, path: &str, query: &[(&str, String)]) -> Result<Envelope<serde_json::Value>, AppError>;
    async fn send_json(&self, method: Method, path: &str, body: Option<serde_json::Value>,
                       guard: Option<&TradingGuard>,  // SAFETY.md S-1
                       timeout: Duration) -> Result<Envelope<serde_json::Value>, AppError>;
}
// send_json: Ok(envelope) whenever ClearStreet answered with 2xx or a 4xx other than
// 401/403/429 (envelope.error + envelope.http_status tell which); Err for 401, 403, 429,
// 5xx, transport errors and Blocked (no TradingGuard). Never retried.
// send_instruction_json(path, body, guard, timeout): POST …/positions/instructions only
// (anything else is refused before sending); like send_json, except a 5xx whose body is an
// envelope with a `data` array comes back as Ok (the spec's REJECTED rows). Default impl
// forwards to send_json. Called only from safety/trading.rs.
// Typed helpers (get_positions, preview_orders, …) are free functions taking &dyn ClearStreetApi.

// src-tauri/src/safety/dialog.rs
pub trait ConfirmDialog: Send + Sync {
    /// Returns true only if the user pressed the confirm (non-default) button.
    fn confirm(&self, title: &str, message: &str, safe_label: &str, confirm_label: &str) -> bool;
}

// src-tauri/src/pollers/clock.rs
pub trait Clock: Send + Sync { fn now(&self) -> DateTime<Utc>; }
```

`async-trait` is acceptable as a dev convenience; if you'd rather avoid it, use native
async fn in traits with `Box<dyn …>` replaced by generics. Pick one and stay consistent.

**FakeApi** (`src-tauri/src/testing/fake_api.rs`, `#[cfg(test)]`):
- `FakeApi::new()` with builder methods: `.with_positions(vec![…])`,
  `.with_open_orders(vec![…])`, `.with_instrument(core)`, `.with_balances(b)`,
  `.on_submit(SubmitBehaviour::Ok | Timeout | Drop | RiskReject{subject_index, type} | Status(422))`.
- Records every call (`calls() -> Vec<RecordedCall { method, path, query, body }>`) so tests
  can assert "exactly one POST /orders with this body".
- Fixtures live in `src-tauri/tests/fixtures/*.json`, copied from the spec's examples
  (small hand-written JSON is fine; don't paste the spec).

**FakeDialog**: scripted answers queue: `FakeDialog::answers([true, false])`; records the
title/message it was shown so tests can assert dialog text.

**FakeClock**: settable time, `advance(Duration)`.

## 3. Prism (spec-driven mock)

Dev dependency: `@stoplight/prism-cli` (pinned version) in `package.json`.

```json
"scripts": {
  "mock:prism": "prism mock -p 4010 --dynamic=false docs/clearstreet-openapi.yaml",
  "mock:state": "node mock/stateful.mjs",
  "mock": "concurrently -k \"pnpm mock:prism\" \"pnpm mock:state\""
}
```
(`concurrently` is a dev dependency.) `--dynamic=false` makes Prism return the spec's
examples, so responses are stable for tests.

Prism checks requests against the spec: a 422 from Prism means **our request is wrong**,
fix the code, not the mock. It ignores auth content, so any `Bearer` value works.

Phase 1 contract check against real responses (only when the user runs it, with their
key, never in CI):
```bash
prism proxy docs/clearstreet-openapi.yaml https://api.clearstreet.com -p 4020 --errors
```
then point a debug build at `http://localhost:4020` and use the app read-only. Prism logs
any response that doesn't match the spec; copy mismatches into a note for the user.

## 4. Stateful order mock (`mock/stateful.mjs`)

Prism can't remember orders or simulate timeouts, so a tiny Node server (built-in
`node:http` only, **no dependencies**, ~300 lines) sits in front of it.

- Listens on `http://localhost:4011`. The `mock` build profile's base URL is this.
- **Handles itself** (in-memory state, per account id):
  - `POST /v1/accounts/{id}/orders/preview` → one `{ id, preview: {...} }` entry per
    order; deterministic amounts = quantity × (limit_price or 100.00).
  - `POST /v1/accounts/{id}/orders` → stores orders with status `NEW`, generates `id`
    (uuid), copies request `id` into `client_order_id`, returns `{ data: Order[], error:
    null, metadata: { request_id } }`.
  - `GET /v1/accounts/{id}/orders` → stored orders; supports `status` and `order_ids`
    (matching `id` or `client_order_id`) filters.
  - `PATCH /v1/accounts/{id}/orders/{order_id}` → updates fields, status `NEW`.
  - `DELETE /v1/accounts/{id}/orders/{order_id}` and `DELETE /v1/accounts/{id}/orders` →
    status `CANCELED`.
  - `GET /v1/accounts/{id}/positions` → seeded positions (below), updated when an order
    is "filled" via the control endpoint.
  - `POST /v1/accounts/{id}/positions/instructions` → accept, or reject per scenario.
- **Everything else** is proxied unchanged to Prism on `localhost:4010`.
- **Control endpoints** (only on the mock):
  - `POST /__mock/scenario` body `{ "submit": "ok" | "timeout" | "drop" | "risk_reject_first" | "status_422", "instruction": "ok" | "reject_duplicate" | "timeout", "rateLimit": false }`
    - `timeout`: store the orders, then never respond (socket held 60 s) → app must
      reconcile and find them.
    - `drop`: store the orders, then destroy the socket → same.
    - `risk_reject_first`: respond 400 with `details[0].subject = "order:<first id>"`,
      `type: "BUYING_POWER"`; store the other orders (so reconcile finds them).
    - `rateLimit: true`: every request returns 429 with `Retry-After: 5`.
  - `POST /__mock/scenario` `{ "omni": "auto" | "modify" | "cancel" | "open_chart" | "open_screener" | "steered" | "interrupted" }`
    picks what the next Omni answers contain (Phase 4; see below).
  - `POST /__mock/scenario` `{ "prices": "static" | "ramp_up" | "ramp_down" }` (Phase 5,
    `mock/prices.mjs`): while ramping, each snapshot request moves every requested seeded
    stock by 1 % of its previous close (AAPL `210.12` → `212.20` → `214.28` → …); positions
    (market value, P&L) follow. Options never move.
  - `POST /__mock/price` `{ "symbol" | "instrument_id": "...", "price": "215.00" }` sets one
    seeded stock's price at once (Phase 5).
  - `POST /__mock/fill` body `{ "client_order_id": "...", "quantity": "..." }` → partial/
    full fill, creates an execution and updates positions.
  - `POST /__mock/expiring-option` `{ "strike": "245.00", "type": "CALL" | "PUT",
    "quantity": "1", "expiry"?: "YYYY-MM-DD" }` (P6-04/P6-05, `mock/expiring.mjs`) adds a
    TSLA contract expiring today (New York date, or `expiry`) to the chain and instruments
    and a LONG position in 19816. TSLA last is 247.50: a 245 call is ITM, a 250 call is
    near the money (1 %), a 300 call is far OTM. 400 on bad input.
  - `POST /__mock/reset` → reseed.
  - `POST /__mock/expire-key` → every request returns 401 until reset.
- Seed state: account `19816` (margin, `margin_type: REG_T`) with positions AAPL 120 long,
  XLE 40 short, one TSLA call 2 long; account `22070` (cash, `margin_type: NONE`) empty.
  Instruments: XLE `EASY_TO_BORROW`, GME `HARD_TO_BORROW`, a `NOT_SHORTABLE` symbol, one
  `is_short_prohibited: true` symbol. (Instrument/snapshot responses for these symbols are
  served by the stateful mock too, so short-sale scenarios are testable end to end.)

- **Omni AI** (`mock/omni.mjs`, Phase 4): stateful entitlements (Omni starts **not**
  enabled for both accounts so the consent flow can be exercised; agreements, consent and
  opt-out change it), threads, messages, feedback and cancel. Each
  `GET /v1/omni-ai/responses/{id}` advances a scripted response one step: `running` with a
  thinking part, then the final status. "Buy 1 AAPL at 150 limit" (scenario `auto`)
  ends `succeeded` with a `prefill_order` NEW action (BUY 1 AAPL LIMIT 150 DAY). Scenarios
  `modify` / `cancel` target the account's open orders, `open_chart` returns an
  `open_chart` action, `steered` ends the first response `steered` with
  `continued_in_response_id`, `interrupted` ends `failed` with
  `error.code = "execution_interrupted"`, `open_screener` (Phase 5) returns an
  `open_screener` action.

- **Screeners** (`mock/screeners.mjs`, Phase 5): a fixed catalog over the seed's equities;
  `POST /v1/screener` evaluates filters/sorts/columns and pages; saved screeners are
  stateful (seeded with "Over $10B") until reset. Done-when check: run the saved screener,
  "Send to watchlist…" → Core adds GME and skips AAPL, XLE, TSLA. See `mock/README.md`.

- **Markets** (`mock/markets.mjs`, P8-01): index ETFs SPY/QQQ/DIA/IWM (instrument by id or
  symbol + snapshot; not in lists, search or the screener universe), US economic events
  from today to 7 days ahead (`GET /v1/calendars/economic-events`, filters honoured) and
  general headlines (`GET /v1/news` without `instrument_ids`). See `mock/README.md`.

Write a short `mock/README.md` listing the control endpoints with `curl` examples.

## 5. Frontend tests

- `src/lib/format.test.ts`: every row of UI_SPEC §2's formatting table + negatives,
  zero, very large values, 4-decimal prices.
- `src/features/orders/schema.test.ts`: every V-rule (mirrors Rust).
- Components: each component in UI_SPEC §7 renders its states; `StatusBadge` maps every
  `OrderStatus`; `Change` shows sign + arrow; `LastUpdated` turns amber when stale.
- Screens: mock `ipc.ts` with `vi.mock('../lib/ipc')`; assert loading → data, empty, error
  (shows request ID + Retry).
- Event hooks: a fake `listen` that captures handlers; assert Query cache updates and
  that `unlisten` is called on unmount.
- Accessibility smoke: `@testing-library/jest-dom` + check every button has an accessible
  name (`getAllByRole('button')` names non-empty).

## 6. Manual test scripts (run before calling a phase done)

**Mock smoke (every phase from 2 on)**
1. `pnpm mock`, `pnpm tauri dev`. Connect with any key → dashboard shows account 19816.
2. Search "AAPL" → instrument page → quote updates every few seconds.
3. Turn on live trading (dialog) → ticket: BUY 1 AAPL LMT 150 → Preview → Submit →
   dialog → order appears under Open.
4. `curl -X POST localhost:4011/__mock/scenario -d '{"submit":"timeout"}'` → submit
   again → row shows UNKNOWN · CHECKING → becomes NEW within ~30 s.
5. SELL 100 XLE (hold −40 short already) → callout says adds a short; SELL 10 GME →
   blocked (hard to borrow). Switch to account 22070 → any short blocked (cash account).
   (P6-03) The XLE callout reads "This opens a short of 100 shares." and "Easy to borrow ·
   borrow rate 0.30% · Rule 201 not active." (seeded rate `0.0030`, snapshot `false`).
   SELL 3 `TSLA  270115C00250000` (2 held) → "Can't sell TSLA  270115C00250000 to open:
   writing options isn't supported in InvestPro."; SELL 2 → a plain CLOSE. The Rust side of
   this step runs over HTTP with `cargo test mock_smoke -- --ignored` while `pnpm mock` is
   up (set `INVESTPRO_SMOKE_MOCK_URL=http://127.0.0.1:<port>` to use another local port).
6. Cancel all → dialog lists open orders → all CANCELED.
7. `curl -X POST localhost:4011/__mock/expire-key` → 401 banner, pollers stop, live
   trading turns off.
8. (Phase 5) Alerts → New alert: AAPL, Price above `214.00`, Every time → `curl -X POST
   localhost:4011/__mock/scenario -d '{"prices":"ramp_up"}'` → within a few quote polls one
   OS notification like "AAPL is at 214.28, above 214.00.", the row highlights and LAST FIRED
   fills in; no second notification while it stays above. `{"prices":"static"}`, then
   `curl -X POST localhost:4011/__mock/price -d '{"symbol":"AAPL","price":"205.00"}'` and
   `…"215.00"…` → fires again (hysteresis). With Settings → tray mode on, close the window
   → tray icon stays, another crossing still notifies; tray "Show InvestPro" restores the
   window, "Quit" exits.
9. (Phase 6) AAPL instrument page → Overview shows market cap "$2.80T"; News shows
   "Apple announces new hardware lineup"; pressing it opens `https://example.com/news/1`
   in the system browser (not inside InvestPro); Events lists earnings / dividends /
   splits. "Research" → every tab renders from the Prism examples (statements: one
   "Q1 2025" column; "Show older periods" re-serves the same example). **Known mock
   limitation:** News "Load more" against Prism answers 400, because the spec's own
   example `next_page_token` for `/v1/news` (`cGFnZT0y…TM0E`, unpadded) fails the spec's
   `format: byte`; Rust passes tokens through unchanged. Statement / transcript tokens
   work.
10. (Phase 6, instructions) Turn on live trading. Portfolio → the TSLA call row →
   "Instruction…" → Exercise 1 → Review instruction… → native dialog shows the account,
   exact OSI and quantity → Cancel → "Cancelled. Nothing was sent." Again → Send
   instruction → "Instruction sent."; Orders page → Option instructions lists it as SENT.
   Quantity 3 → "You hold 2 contracts available to instruct…" before any dialog.
   `curl -X POST localhost:4011/__mock/scenario -d '{"instruction":"reject_duplicate"}'` →
   send → red callout with the reason, row REJECTED in the list (still there after
   Refresh). `{"instruction":"timeout"}` → after ~15 s the result comes from the lookup
   (found → SENT); nothing is sent twice (mock log shows one POST). Live trading off →
   "Turn on live trading to submit."
11. (Phase 6, expiry) Settings → Notifications: expiry reminders on. `curl -X POST
   localhost:4011/__mock/expiring-option -d '{"strike":"245.00","type":"CALL","quantity":"1"}'`
   and the same with `"250.00"` and `"300.00"`, then restart the app after 09:00 ET (the
   reminder runs once per New York day) → two notifications "TSLA  …C00245000 expires
   today (ITM). Review instructions." and "… (near the money) …", none for 300. To repeat,
   delete the kv rows `last_expiry_reminder_date:{account_id}` and
   `expiry_reminded:{account_id}` from the app DB, or wait a day. Switching to another
   account that holds an expiring contract the same day reminds for it too.
12. (Phase 8, Options screen P8-02) Side nav → Options: "Option positions" lists the seeded
   `TSLA  270115C00250000` (two spaces kept) with an "Instruction…" button; "Expiring in
   the next 7 days" says none expire. `curl -X POST localhost:4011/__mock/expiring-option
   -d '{"strike":"245.00","type":"CALL","quantity":"1"}'` (and `"250.00"`, `"300.00"`;
   add `"expiry":"YYYY-MM-DD"` up to 7 days ahead to test later days), press Refresh →
   245 flagged "ITM", 250 "Near the money", 300 "—". Searching "TSLA" in "Find an
   underlying" opens `/options/<TSLA id>`. Nothing on the screen sends anything except
   through the instruction dialog's native confirm.
13. (Phase 8, Markets screen P8-01) Markets → market hours show the status line and today's / next
   sessions in ET; four ETF tiles (SPY 601.25 ▲, QQQ 527.80 ▼, DIA, IWM unchanged) fill in
   within one quote poll; the economic calendar lists ten events grouped by day; Top
   headlines lists six items ("Dow industrials hold near record" has no button); a
   headline button opens `https://example.com/markets/…` in the system browser.

**Prod catalog check (user, once, before relying on screeners)**: check the real prod
screener catalog once (a read-only `GET /v1/screener/catalog`, e.g. open Screeners in the
prod build and look in the log for "screener catalog lists no operators") lists
operators in `operators_by_value_type` for every value type. A type without an entry
can't be filtered (Rust refuses it and the builder offers no operator; the spec's own
example only lists `ANALYST_RATING`).

**Live (user only, Phase 3)**: see SAFETY.md §8.
