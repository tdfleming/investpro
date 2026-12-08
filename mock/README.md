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
- **Orders, executions, position instructions**: none at start; see below.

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
`{ "submit": "ok" | "timeout" | "drop" | "risk_reject_first" | "status_422", "instruction": "ok" | "reject_duplicate" | "timeout", "rateLimit": false | true }`.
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

## Tests

```bash
node --test mock/stateful.test.mjs
```
