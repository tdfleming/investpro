# InvestPro Local Mock Servers

InvestPro builds against a two-process local mock stack (see `docs/TESTING.md` §3–§4):

1. **Prism** (`http://127.0.0.1:4010`): spec-driven mock from `docs/clearstreet-openapi.yaml` (`--dynamic=false` for deterministic spec examples).
2. **Stateful proxy** (`http://127.0.0.1:4011`, `mock/stateful.mjs`): sits in front of Prism and serves seeded accounts, balances, positions, instruments, and snapshots, plus mock control endpoints. Everything else is proxied unchanged to Prism.

The app's default (`mock`) build profile points at `http://localhost:4011`.

## Running

Start both servers together:

```bash
pnpm mock
```

Or run each individually:

```bash
pnpm mock:prism   # Prism on :4010
pnpm mock:state   # Stateful proxy on :4011 -> :4010
```

Environment overrides (optional): `MOCK_PORT` (default `4011`), `MOCK_HOST` (default `127.0.0.1`), `PRISM_URL` (default `http://127.0.0.1:4010`).

## Seeded Data

- **Account `19816`** — Margin (`REG_T`), equity `125000.00`, buying power `180000.00`
  - Positions: `AAPL` (`120` long), `XLE` (`-40` short), `TSLA  270115C00250000` (`2` long, exact 21-char padded OSI symbol)
- **Account `22070`** — Cash (`NONE`), equity `25000.00`, no positions
- **Instruments** (served at `/v1/instruments`, `/v1/instruments/search`, `/v1/instruments/{id}`, and `/v1/market-data/snapshot`):
  - `AAPL`, `XLE`, `TSLA` — `EASY_TO_BORROW`
  - `TSLA  270115C00250000` — option contract (`NOT_SHORTABLE`)
  - `GME` — `HARD_TO_BORROW`, `short_sale_restricted: true`
  - `NOSH` — `NOT_SHORTABLE`, `short_sale_restricted: null`
  - `PROH` — `EASY_TO_BORROW` with `is_short_prohibited: true`
  - `/v1/market-data/snapshot?instrument_ids=…` stamps each served quote's
    `bid_timestamp` / `ask_timestamp` with the request time (the practice engine fills a
    resting order only from a quote at or after the order was placed).
- **Borrow rates** (`/v1/locates/rates/{id or symbol}`, a decimal fraction as in the spec):
  `AAPL` `0.0025`, `XLE` `0.0030`, `TSLA` `0.0040`, `GME` `0.4500`; other seeded instruments
  answer 404 ("no rate cached"); unknown ones go to Prism.
- **TSLA option chain** (served at `/v1/instruments/options/contracts` and chain-mode
  `/v1/market-data/snapshot?underlying_instrument_id=…&expiry=…`): expiries `2027-01-15` and
  `2027-02-19`, strikes 230–270, calls and puts, each with a snapshot (quote, last, delta, OI).
  The `2027-01-15` 250 call is the seeded `TSLA  270115C00250000`. Other underliers go to
  Prism (its example is an AAPL chain).
- **Watchlist `Core`** (`9a1b2c3d-…`): `AAPL`, `XLE`, `TSLA`, `TSLA  270115C00250000`. The
  watchlist routes (`GET/POST /v1/watchlists`, `GET/DELETE /v1/watchlists/{id}`,
  `POST /v1/watchlists/{id}/items`, `DELETE /v1/watchlists/{id}/items/{item_id}`) are
  stateful: changes persist until `/__mock/reset`. Duplicate names and duplicate
  instruments return 409; `instrument_id` may be a UUID or an exact symbol.
- **Markets screen** (P8-01, `mock/markets.mjs`):
  - Index ETFs `SPY`, `QQQ`, `DIA`, `IWM` (`5b1a0000-…-00000000000{1..4}`) are served at
    `/v1/instruments/{id or symbol}` and `/v1/market-data/snapshot` (static prices). They are
    kept out of `/v1/instruments`, search and the screener universe.
  - `GET /v1/calendars/economic-events`: ten US events dated from today (New York) to 7 days
    ahead (CPI, FOMC, payrolls…), sorted by time; honours `country`, `impact` and
    `timestamp.gte/gt/lt/lte` (bad timestamp → 400).
  - `GET /v1/news` **without** `instrument_ids`: six general headlines, newest first (one has a
    `javascript:` link the app must show without a button). With `instrument_ids` → Prism.
- **Orders, executions, position instructions**: none at start; see below.
- **Omni AI**: no threads; Omni not enabled for either account; see below.

## Orders (stateful, `mock/orders.mjs`)

All state is in memory, per account, and cleared by `/__mock/reset`. Shapes follow the spec
(`Order`, `OrderPreviewEntry`, `Execution`, `PositionInstruction`).

| Route                                                              | Behaviour                                                                                                                                                                                                                                                                                                  |
| ------------------------------------------------------------------ | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `POST /v1/accounts/{id}/orders/preview`                            | One `{ id, preview }` per order, in order. Amount = quantity × (`limit_price` or `100.00`). Unknown symbol → that entry carries `error` (still 200). Batches of >1 need unique `id`s (else 400). Stores nothing.                                                                                           |
| `POST /v1/accounts/{id}/orders`                                    | Body is an array. Stores each order as `NEW` with a generated `id`; request `id` → `client_order_id`. Returns `{ data: Order[], error: null, metadata }`. Unknown symbol → that order is `REJECTED`. Missing required field → 422; quantity ≤ 0, missing limit/stop price, reused `id` → 400.              |
| `GET /v1/accounts/{id}/orders`                                     | Filters: `status`, `order_ids` (matches `id` or `client_order_id`), `symbol`, `instrument_ids`, `instrument_type`.                                                                                                                                                                                         |
| `GET /v1/accounts/{id}/orders/{order_id}`                          | By `id`, or by `client_order_id` while the order is open (spec). 404 otherwise.                                                                                                                                                                                                                            |
| `PATCH /v1/accounts/{id}/orders/{order_id}`                        | Updates `quantity`, `limit_price`, `stop_price`, trailing fields; status `NEW` (`PARTIALLY_FILLED` if it already has fills). Empty body → 400; unknown or closed order → 404.                                                                                                                              |
| `DELETE /v1/accounts/{id}/orders/{order_id}`                       | Status `CANCELED`, `leaves_quantity` `0`. Already closed → 400; unknown → 404.                                                                                                                                                                                                                             |
| `DELETE /v1/accounts/{id}/orders`                                  | Cancels every open order (filters `side`, `type`, `instrument_type`, `instrument_ids`) and returns them. None open → 404 `No orders match the specified filters` (spec).                                                                                                                                   |
| `GET /v1/accounts/{id}/executions`                                 | Fills created by `/__mock/fill`. Filters `order_ids`, `instrument_ids`.                                                                                                                                                                                                                                    |
| `POST /v1/accounts/{id}/positions/instructions`                    | Accepted rows are stored with status `SENT` (200). A reused `client_instruction_id` or a quantity above the held position is `REJECTED` with `rejection_reason` + `rejection`; mixed → 207, all duplicates → 409, otherwise 400. Rejected rows are not stored (spec). Unknown/non-option instrument → 404. |
| `GET /v1/accounts/{id}/positions/instructions`                     | Stored instructions; filters `instrument_id`, `underlying_instrument_id`.                                                                                                                                                                                                                                  |
| `DELETE /v1/accounts/{id}/positions/instructions/{instruction_id}` | `SENT` → `CANCEL_REQUESTED`.                                                                                                                                                                                                                                                                               |

```bash
H='Authorization: Bearer test'
# Preview, then submit a limit buy (request "id" becomes client_order_id)
curl -s -H "$H" -X POST http://localhost:4011/v1/accounts/19816/orders/preview \
  -d '[{"id":"cli-1","symbol":"AAPL","side":"BUY","quantity":"10","order_type":"LIMIT","limit_price":"150.00","time_in_force":"DAY"}]' | jq
curl -s -H "$H" -X POST http://localhost:4011/v1/accounts/19816/orders \
  -d '[{"id":"cli-1","symbol":"AAPL","side":"BUY","quantity":"10","order_type":"LIMIT","limit_price":"150.00","time_in_force":"DAY"}]' | jq

# List open orders, or find by client/broker id
curl -s -H "$H" 'http://localhost:4011/v1/accounts/19816/orders?status=NEW,PARTIALLY_FILLED' | jq
curl -s -H "$H" 'http://localhost:4011/v1/accounts/19816/orders?order_ids=cli-1' | jq

# Replace, cancel one, cancel all
curl -s -H "$H" -X PATCH http://localhost:4011/v1/accounts/19816/orders/cli-1 -d '{"limit_price":"151.00"}' | jq
curl -s -H "$H" -X DELETE http://localhost:4011/v1/accounts/19816/orders/cli-1 | jq
curl -s -H "$H" -X DELETE http://localhost:4011/v1/accounts/19816/orders | jq

# Exercise 1 of the seeded TSLA call (symbol keeps its two spaces)
curl -s -H "$H" -X POST http://localhost:4011/v1/accounts/19816/positions/instructions \
  -d '[{"client_instruction_id":"ex-1","instruction_type":"EXERCISE","instrument_id":"e5e6e7e8-f5f6-a5a6-b5b6-b7b8b9babcbe","quantity":"1"}]' | jq
```

## Omni AI (stateful, `mock/omni.mjs`)

All state is in memory and cleared by `/__mock/reset`. Shapes follow the spec (`Thread`,
`Message`, `Response`, `EntitlementAgreementResource`, `EntitlementStatusResource`).

**Entitlements.** Omni starts **not enabled** for both seeded accounts (the real API
defaults accounts to enabled; the mock starts off so the not-entitled → consent → enabled
flow can be exercised).

| Route                                        | Behaviour                                                                                                        |
| -------------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `GET /v1/omni-ai/entitlement-agreements`     | The one agreement: `agreement_key: omni_account_data_access`, `agreement_id: 01JZ0000000000000000000000`.        |
| `GET /v1/omni-ai/entitlement-status`         | `{ account_id, enabled, entitlement_code: "omni.account_data" }` for `?account_id=` or every account.            |
| `POST /v1/omni-ai/entitlements`              | Consent: enables the accounts and returns grants. Unknown `agreement_id` / codes → 400; unknown account → 403.   |
| `POST /v1/omni-ai/entitlements/opt-out`      | Disables the accounts; returns their status.                                                                     |
| `GET /v1/omni-ai/entitlements`               | Active grants (deprecated endpoint).                                                                             |
| `GET/POST /v1/omni-ai/threads`               | List (`?account_id=`; without it, unlinked threads only), newest first / create with `type: "instant"` + `text`. |
| `GET/POST /v1/omni-ai/threads/{id}/messages` | Finalized messages, chronological / append a user message and start a response.                                  |
| `GET /v1/omni-ai/threads/{id}/response`      | The active (queued/running) response, or `data: null`.                                                           |
| `GET /v1/omni-ai/responses/{id}`             | Advances the scripted response one step, then returns it (see below).                                            |
| `DELETE /v1/omni-ai/responses/{id}`          | Cancels a running response (`{ canceled: true }`; terminal → `false`; steered → cancels its continuation).       |
| `POST /v1/omni-ai/messages/{id}/feedback`    | Assistant messages only (`score` −1, 0, 1–5); returns `feedback_id`.                                             |

**Scripted responses.** A new response is `queued`. The first poll returns `running` with a
thinking part; the second returns the final status, and the assistant message is added to
the thread. What the final answer contains depends on the message and the `omni` scenario:

| `omni` scenario  | Final answer                                                                                                                                                        |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `auto` (default) | Text like "Buy 1 AAPL at 150 limit" / "sell 10 XLE @ 89.40" / "buy 2 TSLA" → `succeeded` with a `prefill_order` `NEW` action (decimals as typed, `DAY`). Else text. |
| `modify`         | `prefill_order` `MODIFY` for the account's first open order (`limit_price: "151.00"`; placeholder id when none is open).                                            |
| `cancel`         | `prefill_order` `CANCEL` listing all of the account's open orders (placeholder id when none).                                                                       |
| `open_chart`     | `open_chart` for the parsed symbol (else `AAPL`), `timeframe: "1D"`.                                                                                                |
| `open_screener`  | `open_screener` with three filters (one a JSON number, one on a field the mock catalog lacks) and a market-cap sort (Phase 5; see Screeners below).                 |
| `steered`        | First response ends `steered` with `continued_in_response_id`; that response then runs and succeeds with the `auto` answer.                                         |
| `interrupted`    | Ends `failed` with `error.code: "execution_interrupted"` (the app shows "Omni was interrupted. Send your message again.").                                          |

The mock never touches orders on Omni's behalf: actions only describe them.

```bash
H='Authorization: Bearer test'
# Consent flow
curl -s -H "$H" 'http://localhost:4011/v1/omni-ai/entitlement-status?account_id=19816' | jq
curl -s -H "$H" -X POST http://localhost:4011/v1/omni-ai/entitlements \
  -d '{"agreement_id":"01JZ0000000000000000000000","entitlement_codes":["omni.account_data"],"account_ids":[19816]}' | jq

# Phase 4 done-when: start a thread, then poll the response twice
R=$(curl -s -H "$H" -X POST http://localhost:4011/v1/omni-ai/threads \
  -d '{"type":"instant","text":"Buy 1 AAPL at 150 limit","account_id":19816,"capabilities":["PREFILL_ORDER","OPEN_CHART","OPEN_SCREENER","OPEN_ENTITLEMENT_CONSENT"]}' | jq -r .data.response_id)
curl -s -H "$H" http://localhost:4011/v1/omni-ai/responses/$R | jq .data.status   # "running"
curl -s -H "$H" http://localhost:4011/v1/omni-ai/responses/$R | jq .data.content.parts

# Other scenarios
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"omni":"steered"}'
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"omni":"interrupted"}'
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"omni":"auto"}'
```

## Screeners (stateful, `mock/screeners.mjs`)

Phase 5. The catalog is fixed; searches run over the seed's equities (AAPL, XLE, TSLA,
GME, NOSH, PROH; never the option). Price, volume and 1-day change come from the seeded
snapshots; sector, market cap, beta, EPS, consensus rating, next earnings date and the
1-week/1-month changes from a small table in `screeners.mjs` (XLE has no EPS, rating or
earnings date, to exercise `IS_NULL`). Decimals are compared as strings, never floats.

| Route                                  | Behaviour                                                                                                                                                       |
| -------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `GET /v1/screener/catalog`             | 11 fields over 8 kinds (`STRING`, `DECIMAL`, `INTEGER`, `ANALYST_RATING`, `DATE`; `change_pct` has lookbacks 1d/1w/1m, `earnings_per_share` periods q/ttm).     |
| `POST /v1/screener`                    | Applies `filters` (all spec operators, `CASE_INSENSITIVE`, `today` and field variables; unenabled filters skipped), `sorts`, `columns` (default set otherwise). |
|                                        | Every row starts with the `instrument_id` column; `type` is `CURR_USD`/`PERCENT` where it applies. `page_size` (default 25) / opaque `page_token`.              |
|                                        | Unknown field, operator not valid for the value type, wrong value count or unoffered period/lookback → 400; a non-numeric literal on a number field → 422.      |
| `GET/POST /v1/saved-screeners`         | Seeded with one: "Over $10B" (`market_cap ≥ 10000000000`, sorted by market cap). Create needs a non-empty `name`.                                               |
| `GET/PATCH/PUT/DELETE …/{screener_id}` | Non-UUID id → 400, unknown → 404. `PATCH`: absent/`null` unchanged, `[]` clears, `name: ""` → 400, unknown keys → 422 (spec).                                   |

Saved screeners live in mock state until `/__mock/reset`. The `omni` scenario
`open_screener` answers with an `open_screener` action (sector = Technology, market cap ≥
10000000000 sent as a JSON **number**, and a `dividend_yield` filter the catalog doesn't
have, so the builder shows its "ignored" notice).

```bash
H='Authorization: Bearer test'
curl -s -H "$H" http://localhost:4011/v1/screener/catalog | jq '.data.fields.name'
curl -s -H "$H" -X POST http://localhost:4011/v1/screener -d '{"filters":[{"left":{"name":"market_cap"},"op":{"name":"GREATER_OR_EQUAL"},"right":[{"value":"10000000000"}]}],"columns":[{"name":"symbol"},{"name":"market_cap"}]}' | jq '.data | map(.[1].value)'
curl -s -H "$H" http://localhost:4011/v1/saved-screeners | jq '.data[].name'

# Phase 5 done-when (screener half): run "Over $10B" in the app, then "Send to
# watchlist…" → Core. AAPL, XLE and TSLA are already in Core, so 1 is added (GME), 3 skipped.
```

## Coach (`mock/coach.mjs`)

A scripted stand-in for the Anthropic Messages API (docs/TESTING.md §7.2). The mock build's
coach base URL is `http://localhost:4011/coach`; it never contacts Anthropic. `/coach/*` has
its own key (`x-api-key`) and ignores the ClearStreet key, `expire-key` and `rateLimit`.

| Route                                  | Behaviour                                                                                                        |
| -------------------------------------- | ---------------------------------------------------------------------------------------------------------------- |
| `POST /coach/v1/messages`              | A Messages API response; with `"stream": true`, the documented SSE events.                                       |
| `POST /coach/v1/messages/count_tokens` | `{ "input_tokens": characters ÷ 4 }`. `max_tokens`, `fallbacks` and `stream` → 400.                              |
| `GET /coach/v1/models`                 | One model (key validation).                                                                                      |
| Any of them                            | No `x-api-key`, or `anthropic-version` other than `2026-10-21` → 400; `x-api-key: bad` → 401; other paths → 404. |

Requests the real API refuses, or SAFETY.md C-2 forbids, are 400 here too: sampling
parameters, `thinking`, `inference_geo`, a forced `tool_choice`, an assistant prefill,
`fallbacks` without its beta header or on Haiku.

The canned answer depends on a `route: <name>` line in the system prompt (default `ask`);
structured routes answer with JSON text. Answers contain one `{{fig:…}}` and one `[[c:…]]`
token, using the first ids written that way in the request's `messages` (else
`weight_after:AAPL` and `c1`).

Three answers depend on the request: `pretrade_review` has one note for each fact in it,
`daily_brief` asks for `get_holdings` before it answers, and `trade_reason_tag` is a tag the
request's schema offers.

| `coach` scenario | Answer                                                                                                                                                  |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `ok` (default)   | The route's canned answer.                                                                                                                              |
| `tool_use`       | Asks for `get_quote`, then answers once the tool result is sent back.                                                                                   |
| `refusal`        | `stop_reason: "refusal"`, category `cyber`, no content.                                                                                                 |
| `max_tokens`     | A partial answer with `stop_reason: "max_tokens"`.                                                                                                      |
| `slow`           | Waits 40 s, then answers.                                                                                                                               |
| `overloaded_529` | 529 `overloaded_error`.                                                                                                                                 |
| `bad_json`       | A structured answer whose decimals are JSON numbers.                                                                                                    |
| `injection`      | Asks for `get_news` (the mock's `/v1/news?instrument_ids=…` then carries a hostile article), next for `place_order`, which doesn't exist, then answers. |
| `fallback`       | `claude-opus-4-8` answers, with the `fallback` block and `usage.iterations`. Without `fallbacks` in the request: a refusal.                             |
| `banned_phrase`  | "You should buy AAPL now."                                                                                                                              |

```bash
K=(-H 'x-api-key: test' -H 'anthropic-version: 2026-10-21' -H 'content-type: application/json')
B='{"model":"claude-haiku-5-5","max_tokens":2000,"system":"route: explain_term","messages":[{"role":"user","content":"What is an ETF?"}]}'
curl -s "${K[@]}" http://localhost:4011/coach/v1/messages -d "$B" | jq
curl -sN "${K[@]}" http://localhost:4011/coach/v1/messages -d "$(jq -c '.stream=true' <<<"$B")"
curl -s "${K[@]}" http://localhost:4011/coach/v1/messages/count_tokens -d "$(jq -c 'del(.max_tokens)' <<<"$B")" | jq
curl -s "${K[@]}" 'http://localhost:4011/coach/v1/models?limit=1' | jq
curl -s -H 'x-api-key: bad' -H 'anthropic-version: 2026-10-21' http://localhost:4011/coach/v1/models | jq   # 401

curl -s -X POST http://localhost:4011/__mock/scenario -d '{"coach":"tool_use"}'
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"coach":"ok"}'
```

## Examples

Any non-empty `Authorization: Bearer <token>` header is accepted until `/__mock/expire-key` is called.

```bash
# List the two seeded accounts
curl -s -H 'Authorization: Bearer test' http://localhost:4011/v1/accounts | jq

# Account 19816 balances and positions
curl -s -H 'Authorization: Bearer test' http://localhost:4011/v1/accounts/19816/balances | jq
curl -s -H 'Authorization: Bearer test' http://localhost:4011/v1/accounts/19816/positions | jq

# Search seeded instruments
curl -s -H 'Authorization: Bearer test' 'http://localhost:4011/v1/instruments/search?q=GME' | jq

# Market-data snapshot for AAPL
curl -s -H 'Authorization: Bearer test' \
  'http://localhost:4011/v1/market-data/snapshot?instrument_ids=a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8' | jq

# TSLA option chain: expiries, then one expiry's contracts and snapshots
curl -s -H 'Authorization: Bearer test' \
  'http://localhost:4011/v1/instruments/options/contracts?underlying_instrument_id=TSLA' | jq '[.data[].expiry] | unique'
curl -s -H 'Authorization: Bearer test' \
  'http://localhost:4011/v1/market-data/snapshot?underlying_instrument_id=TSLA&expiry=2027-01-15' | jq

# Proxied to Prism (e.g. market clock)
curl -s -H 'Authorization: Bearer test' http://localhost:4011/v1/clock | jq
```

## Control Endpoints

Control endpoints require no `Authorization` header:

```bash
# Simulate an expired/revoked key: every /v1/* request returns 401 until reset
curl -s -X POST http://localhost:4011/__mock/expire-key

# Rate limiting: every /v1/* request returns 429 with `Retry-After: 5` until turned off
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"rateLimit":true}'
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"rateLimit":false}'

# Reset all mock state back to the initial seed (orders, fills, instructions, positions,
# expired-key and every scenario back to "ok"/false)
curl -s -X POST http://localhost:4011/__mock/reset
```

### Scenarios

`POST /__mock/scenario` takes any subset of
`{ "submit": "ok" | "timeout" | "drop" | "risk_reject_first" | "status_422", "instruction": "ok" | "reject_duplicate" | "timeout", "rateLimit": false | true, "omni": "auto" | "modify" | "cancel" | "open_chart" | "open_screener" | "steered" | "interrupted", "prices": "static" | "ramp_up" | "ramp_down", "coach": "ok" | … }`
(`omni` is described under [Omni AI](#omni-ai-stateful-mockomnimjs), `prices` under
[Moving prices](#moving-prices-alerts-mockpricesmjs), `coach` under
[Coach](#coach-mockcoachmjs)).
Values persist until changed or reset. Unknown keys/values → 400 and nothing changes.

| Scenario                        | `POST /orders` / `POST /positions/instructions` behaviour                                                                                                         |
| ------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `submit: timeout`               | Stores the orders, then never answers; the socket is destroyed after 60 s. The app must reconcile and find them.                                                  |
| `submit: drop`                  | Stores the orders, then destroys the socket immediately (curl exit 52).                                                                                           |
| `submit: risk_reject_first`     | 400 `Risk check failed` with `details[0] = { subject: "order:<first order's client_order_id>", type: "BUYING_POWER", description }`; the other orders are stored. |
| `submit: status_422`            | 422 malformed-payload error; nothing stored.                                                                                                                      |
| `instruction: reject_duplicate` | Every row `REJECTED` (`DUPLICATE_INSTRUCTION`), 409; nothing stored.                                                                                              |
| `instruction: timeout`          | Stores the instructions, then never answers (60 s hold).                                                                                                          |

```bash
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"submit":"timeout"}'
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"submit":"drop"}'
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"submit":"risk_reject_first"}'
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"submit":"status_422"}'
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"instruction":"reject_duplicate"}'
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"submit":"ok","instruction":"ok"}'
```

### Fills

`POST /__mock/fill` with `{ "client_order_id": "...", "quantity": "..." }` (or `order_id`;
`quantity` defaults to all of `leaves_quantity`; optional `price`, else `limit_price`, else
the seeded last trade, else `100.00`). Updates the order (`PARTIALLY_FILLED` / `FILLED`,
`average_fill_price`), creates an execution, and updates the account's position (created,
averaged, or removed at zero). Balances are not changed.

```bash
curl -s -X POST http://localhost:4011/__mock/fill -d '{"client_order_id":"cli-1","quantity":"4"}' | jq
curl -s -X POST http://localhost:4011/__mock/fill -d '{"client_order_id":"cli-1"}' | jq
curl -s -H 'Authorization: Bearer test' http://localhost:4011/v1/accounts/19816/executions | jq
```

### Moving prices (alerts, `mock/prices.mjs`)

Seeded snapshots are static by default. To make a price alert fire (Phase 5 done-when):

- `prices: "ramp_up"` / `"ramp_down"`: every `GET /v1/market-data/snapshot?instrument_ids=…`
  first moves each requested seeded **stock** by 1 % of its previous close (at least one
  cent). AAPL (last `210.12`, previous close `208.10`) goes `212.20`, `214.28`, `216.36`, …
  one step per quote poll (every 3 s with the market open, 60 s closed).
- `POST /__mock/price` with `{ "symbol" | "instrument_id": "...", "price": "215.00" }` sets one
  stock's price at once (`> 0`, at most 2 decimals; 400 otherwise; 404 for options/unknown).

A move updates the snapshot (`last_trade.price`, quote bid/ask/midpoint, `session.change`,
`change_percent`, high/low) and every account's position in that instrument
(`instrument_price`, `market_value`, `unrealized_pnl[_pct]`, `daily_unrealized_pnl[_pct]`), so
position P&L alerts move too. Option contracts never move. `/__mock/reset` restores the seed
and sets `prices` back to `static`.

```bash
# In the app: Alerts → New alert → AAPL, Price above, 214.00. Then:
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"prices":"ramp_up"}'
# …within a few polls AAPL crosses 214.00: OS notification + highlighted row.
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"prices":"static"}'

# Or jump straight across the line:
curl -s -X POST http://localhost:4011/__mock/price -d '{"symbol":"AAPL","price":"215.00"}'
curl -s -X POST http://localhost:4011/__mock/price -d '{"symbol":"AAPL","price":"205.00"}'  # re-arms an every_time rule
```

## Tests

```bash
node --test mock/
```
