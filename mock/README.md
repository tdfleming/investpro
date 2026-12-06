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

# Reset all mock state back to the initial seed (clears expired-key and rateLimit state)
curl -s -X POST http://localhost:4011/__mock/reset
```

Order endpoints (`POST/GET/PATCH/DELETE /orders`, `/orders/preview`, `/positions/instructions`), the `submit`/`instruction` keys of `/__mock/scenario` (rejected with 400 until then), and `/__mock/fill` are added in task **P3-01**.
