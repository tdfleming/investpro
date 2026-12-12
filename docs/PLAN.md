# InvestPro — Plan

A cross-platform desktop trading client built on **Tauri v2** (Rust core + React/TS
frontend) that talks to the **ClearStreet Trading API**
(`https://api.clearstreet.com`, JWT Bearer auth, **REST only, no WebSocket**).

Status: **Phases 0–8 and the novice redesign N0–N6 built** (release 0.2.0). The redesign
(Guided mode, Practice, the Claude coach, Learn) was approved on 2026-12-10: see
`NOVICE_REDESIGN.md`, §9 (N0–N6) and §12 (D-N1…D-N7). The planning-era text below is kept
where it still describes the app.
API facts come from ClearStreet's OpenAPI spec (`https://docs.clearstreet.com/openapi.yaml`,
version `2025-10-31`), saved locally as `docs/clearstreet-openapi.yaml`. The spec is marked
**proprietary**: keep it out of any public repo (add it to `.gitignore`).

Decisions Q1–Q5 and D-N1…D-N7 are settled; see §12.
Visual design spec (Claude Design canvas): https://claude.ai/artifact/Vg9sMB93gjBft5HWiocAV1

Build docs (read `../CLAUDE.md` first): `TASKS.md` (step-by-step tasks), `IPC.md`
(commands and events), `SAFETY.md` (order safety rules and required tests),
`UI_SPEC.md` (tokens, screens, copy), `DB_SCHEMA.md`, `TESTING.md` (mock server, tests).

---

## 1. Decisions

| Area | Decision |
|---|---|
| Platforms | Windows, macOS, Linux |
| Frontend | React + TypeScript (Vite) |
| Backend | Pure Rust HTTP client (`reqwest`), no ClearStreet SDK |
| Trading scope | Orders + execution strategies (SOR/VWAP/TWAP/DMA) + option exercise instructions + **easy-to-borrow short selling only**. Hard-to-borrow shorts are blocked in-app (Q1) |
| Real-time | **Poll-and-push** (§11). The API has no WebSocket |
| Charts | **Free TradingView widget**, display only, using TradingView's own data (Q2). No trading from the chart |
| Omni AI | Core feature: chat UI, polled responses, structured actions. In Guided mode an optional second source next to the coach |
| Coach AI (novice redesign) | Claude via the Anthropic Messages API, called only from Rust; own consent, own key in the OS keychain, monthly spend cap (D-N1). Educational and plan-relative, never "buy X" (D-N2) |
| Modes (novice redesign) | Guided (default, with Practice paper money as the first-run default) and Pro (today's app, unchanged, unlocked on purpose) (D-N4, D-N6) |
| Features | Full scope kept: dashboard, quotes/charts, screeners, orders, option instructions, Omni, watchlists, alerts (client-side), research |
| Account | The user has a funded individual ClearStreet account (D-N3). Still no sandbox: development uses the mock; real orders are placed only by the user (Q5) |
| Team | Solo, hobby. Audience: the user and family/friends (D-N2) |

---

## 2. Architecture

```
┌──────────────────────────────────────────────────────────────┐
│  FRONTEND  (React + TS, main Tauri webview)                   │
│  Dashboards, order forms, Omni chat, alerts                    │
│  Zustand · React Router · TanStack Query                       │
│  Calls the core ONLY via allow-listed Tauri commands           │
└───────────────▲───────────────────────────────┬──────────────┘
                │  invoke() / listen()            │  Tauri events
┌───────────────┴───────────────────────────────▼──────────────┐
│  Tauri CORE  (Rust)                                           │
│  - #[tauri::command] handlers (typed, validated)               │
│  - clearstreet::client  (reqwest; envelope; safe retries)      │
│  - keyring: JWT in the OS keychain                             │
│  - pollers → Tauri events (§11)                                │
│  - order safety: preview → NATIVE confirm dialog → submit       │
└───────────────▲───────────────────────────────┬──────────────┘
                │  HTTPS (REST only)              │
┌───────────────┴───────────────────────────────▼──────────────┐
│  ClearStreet API  (or a mock server in dev, §9 Phase 0)        │
└──────────────────────────────────────────────────────────────┘
```

**Key points**
- The JWT never leaves the Rust core. The webview can't read it.
- That alone isn't enough: a compromised webview could still call `submit_order`.
  So live-order confirmation is a **native OS dialog raised from Rust**, not a React
  modal, and the core rejects any submit that hasn't passed preview and that dialog (§4).
- Any third-party chart script runs in a **separate window with no Tauri command
  permissions** (§4).

---

## 3. Tech stack

**Rust core**
- `tauri` v2 with **capabilities/permissions** locked down per window
- `reqwest` (TLS) for REST; `tokio` for async and pollers
- `serde` / `serde_json`; **`rust_decimal`** for every price and quantity
- `thiserror` / `anyhow`; `tracing`
- `keyring` (OS keychain); `argon2` + `chacha20poly1305` + `secrecy` (Linux fallback);
  `tauri-plugin-dialog` (native order confirm)
- `tauri-plugin-store` (non-secret settings); `tauri-plugin-notification` (alerts)
- `tauri-plugin-single-instance` (one running instance; a second launch focuses the
  first, so two copies never poll or notify twice). User-approved 2026-12-08. **Prod
  build only** (optional dependency enabled by the `prod` feature): the guard is keyed on
  the app identifier, which mock and prod share, so mock/dev builds must never be
  swallowed by a running prod app or block each other.
- `tauri-plugin-opener`: user-approved 2026-12-09 for news links. Used from Rust only
  (`open_news_link` opens http(s) links `get_news` returned); no opener permission is
  granted to any webview.
- `rusqlite` (bundled SQLite) for local records (§5 Local persistence)
- Also: `uuid` (v7 client IDs), `chrono`, `base64` (JWT `exp`), `zeroize`, `rand`,
  `async-trait`, `url`, `tracing-subscriber`, `tracing-appender`. Exact list:
  `TASKS.md` P0-01
- `tauri-plugin-updater` (P7-01): **prod build only** (optional dependency enabled by the
  `prod` feature), used from Rust only (`check_for_update` / `install_update`, no webview
  permission). Updates come from this repo's GitHub Releases (`latest.json`), signed with
  the Tauri updater key; see `RELEASING.md`.
- **Coach engine (novice redesign, N4; client as built in N4-01): no new crate.** The Anthropic Messages API
  is called with the existing `reqwest` (no official Rust SDK); requests/responses with
  `serde`/`serde_json`; the key in the OS keychain with `keyring`; costs with
  `rust_decimal`. Streaming (SSE) is parsed by hand from `Response::chunk()`, so no
  reqwest feature change. Coach output is rendered by our own restricted subset renderer
  (no Markdown library; open question OQ-2 in `NOVICE_REDESIGN.md` §9.1).

**External services**
- ClearStreet Trading API (`https://api.clearstreet.com`), JWT key, §5.
- TradingView widget (chart window only), §4.5.
- GitHub Releases (updater, prod build), `RELEASING.md`.
- **Anthropic (Claude), novice redesign (D-N1; client as built in N4-01):** `POST
  https://api.anthropic.com/v1/messages` (also `/v1/messages/count_tokens` and
  `GET /v1/models` to validate the key), headers `x-api-key`, `anthropic-version:
  2026-10-21`, `content-type: application/json`, `anthropic-beta:
  server-side-fallback-2026-07-01` (body `fallbacks: "default"`; neither on Haiku). Base URL
  fixed per build (`config::COACH_BASE_URL`),
  never user-editable; the mock build points at the fake coach endpoint in `mock/`. The
  user's own key; it never leaves Rust (`SAFETY.md` C-1). Data sent is listed on the
  consent screen (`UI_SPEC.md` §10.10). Price table in Rust (`coach/spend.rs`, `Decimal`,
  USD per 1M tokens):

  | Model | Input | Output | Cache write (5 min, 1.25× input) | Cache read |
  |---|---|---|---|---|
  | `claude-opus-5-5` (default for every route except the four cheap ones) | 4.00 | 20.00 | 5.00 | 0.20 |
  | `claude-sonnet-5-5` | 2.00 | 10.00 | 2.50 | 0.10 |
  | `claude-haiku-5-5` (`explain_term`, `nl_screener`, `nl_alert`, `trade_reason_tag`; prompts ≤ 100K tokens) | 0.10 | 0.50 | 0.125 | 0.01 |
  | `claude-haiku-5-5`, prompts over 100K tokens | 0.50 | 2.50 | 0.625 | 0.05 |

  Verified 2026-12-10 against Anthropic's pricing page. The Haiku 100K threshold counts all
  input tokens of the request, including cache reads and cache writes, and applies to the
  whole request. Cache reads are 0.05× input on Opus 5.5 / Sonnet 5.5 and 0.1× on Haiku 5.5
  (don't derive them from one multiplier). Prompts under 512 tokens aren't cached. Default
  (global) routing only: `inference_geo: "us"` would add 1.1×, so never send it.
  An unknown `response.model` is costed at the most expensive row and logged.

  A refused request can be answered by another model (`fallbacks: "default"`), so the table
  in code also has these rows (as built N4-02; checked 2026-12-10 on the same page). The
  first is the most expensive row:

  | Fallback model | Input | Output | Cache write | Cache read |
  |---|---|---|---|---|
  | `claude-opus-5`, `claude-opus-4-8` | 5.00 | 25.00 | 6.25 | 0.50 |
  | `claude-sonnet-5` | 2.00 | 10.00 | 2.50 | 0.20 |

**Frontend**
- React 19 + TypeScript, Vite; `@tauri-apps/api`
- `zustand`, `@tanstack/react-query`, `react-router-dom`
- `tailwindcss` (v4); `react-hook-form` + `zod`; fonts via `@fontsource-variable/inter` and `@fontsource-variable/jetbrains-mono`
- Charts: free **TradingView Advanced Chart widget**, loaded in the isolated chart window (§4.5)
- Money values stay **strings** in TypeScript (never `number`); format for display only
- `vitest` + Testing Library

**Dev tooling**
- **Mock server** from the spec (e.g. Prism: `prism mock docs/clearstreet-openapi.yaml`),
  pointed at by a `CS_BASE_URL` setting that defaults to production. Prism is
  **stateless**: a submitted order never appears in the open-orders list, and it can't
  simulate timeouts. So order flows also need:
  - a small **stateful mock** (in `mock/`, or a fake `ClearStreetApi` trait impl in Rust
    tests) that remembers submitted orders and can inject timeouts / dropped connections;
  - in Phase 1, **Prism proxy mode** (`prism proxy docs/clearstreet-openapi.yaml
    https://api.clearstreet.com`) to check real responses against the spec.
- TypeScript types generated from the spec (`openapi-typescript`) for the shapes
  passed through Tauri commands

---

## 4. Security model

1. **Key storage:** JWT in the OS keychain via `keyring`. Never in files, frontend
   state, or logs (redact the `Authorization` header in `tracing`).
   **Linux fallback (Q4):** if no Secret Service provider (GNOME Keyring / KWallet) is
   available, store the key in an **encrypted local file** protected by a passphrase:
   - Key derivation: Argon2id with a random salt; encryption: XChaCha20-Poly1305
     (`argon2` + `chacha20poly1305` crates). The file is created with `0600` permissions
     in the app data directory.
   - The passphrase is asked for at each launch and never stored. The decrypted key
     lives only in Rust memory (wrapped in `secrecy::SecretString`, zeroised on drop).
   - Five wrong passphrases in a row → a 30-second wait before the next try. "Forgot
     passphrase" deletes the file and asks for the key again.
   - The UI warns that this is weaker than a system keychain.
2. **Command allow-list:** Tauri v2 capabilities grant the main window only the
   commands it needs. Strict CSP: no remote scripts in the main window.
3. **Live-order gate (enforced in Rust, not React):**
   1. The UI asks the core to **preview** the order batch (`POST /orders/preview`).
   2. The core stores the previewed batch under a one-time token. The token **expires
      after 60 seconds** or as soon as any order in the batch is edited; an expired
      token means previewing again.
   3. The core shows a **native dialog** (`tauri-plugin-dialog`) summarising symbol,
      side, quantity, type, price and projected buying power.
   4. Only if the user confirms in that dialog does the core submit **that stored
      batch**. The webview can't change it afterwards or skip the dialog.
   5. A global **"Live trading" switch** has to be on before any submit. It is
      **off at every launch** (never restored from settings), turned on only from a
      native dialog, and turned off with one click (no dialog).
   - Preview assumes a full fill at the limit price (limit orders) or the current
     reference price (market orders). It is **not** a guarantee of fill or final cost.
     The dialog says so.
4. **Kill switch:** a top-bar **Cancel all open orders** button
   (`DELETE /v1/accounts/{id}/orders`) behind its own native confirm.
5. **Chart isolation:** the TradingView widget script is remote code, so it runs in a
   **separate window with no Tauri capabilities** and its own CSP that only allows
   TradingView's domains. The main window sends it only the symbol to show, via the
   window URL. It can't call commands or see account data.
   **Chosen in P2-01 (option A, served from Rust):** the page is served by
   `src-tauri/src/chart.rs` from a custom URI scheme (`chart://localhost/?symbol=…`)
   with its own CSP header allowing only `s3.tradingview.com` (script) and
   `www.tradingview-widget.com` / `s.tradingview.com` (frames); Tauri's app-wide CSP
   (main window) is unchanged. The `chart` window has no permissions, so every
   `invoke` is rejected by the ACL (`__TAURI_INTERNALS__` exists but is useless);
   navigation is limited to those origins and new windows are denied. It can't
   `listen` to events, so symbol changes navigate the window to a new URL. See
   `IPC.md` § Window capabilities and `docs/notes/p2-01-chart-spike.md`.
6. **Key lifecycle:** keys expire and can't be refreshed through the API. On `401`,
   stop the pollers, show "Key expired or revoked, paste a new one", and never retry.
   If expiry can be read from the JWT `exp` claim, warn 7 days ahead.
7. **Transport:** HTTPS only; the base URL is fixed per build profile (prod / mock),
   never typed in by the user.

---

## 5. ClearStreet API integration

`Authorization: Bearer <jwt>`. Every response uses the envelope `{ data, error, metadata }`.
`metadata` holds `request_id` and pagination (`page_token`/`page_size`, `next_page_token`,
`total_items`, `total_pages`). Log `request_id` on every error.

| Group | Endpoints (verified in spec) | Used by |
|---|---|---|
| Accounts | `GET /v1/accounts`, `GET/PATCH /v1/accounts/{id}`, `GET .../balances` | Dashboard, account picker |
| Positions | `GET .../positions`, `.../positions/{instrument_id}`, `.../portfolio-history`, `.../executions`, `.../non-trade-activities` | Dashboard, P&L, fills |
| Option instructions | `GET/POST .../positions/instructions`, `GET .../instructions/{id}` | Exercise / do-not-exercise (§6) |
| Instruments | `GET /v1/instruments`, `.../search`, `.../{id}`, `.../events`, `.../options/contracts` | Search, option chains |
| Market data | `GET /v1/market-data/snapshot` (≤100 ids, or a full option chain), `.../daily-summary` (**deprecated** in the spec in favour of the snapshot's `session`; not used, NOVICE_REDESIGN §8) | Quotes |
| Orders | `GET/POST/DELETE .../orders` (list / submit batch / **cancel all**), `POST .../orders/preview`, `GET/PATCH/DELETE .../orders/{id}` (get / **replace** / cancel) | Orders |
| Locates (**read-only**) | `GET .../locates`, `GET .../locates/{id}` (not used in v1); `GET /v1/locates/rates`, `.../rates/{instrument_id}` | Borrow rate shown on short orders |
| Screeners | `POST /v1/screener`, `GET /v1/screener/catalog`, saved-screeners CRUD | Screeners |
| Research | `.../instruments/{id}/fundamentals`, `earnings-transcripts`, `analyst-reporting`, `income-statements`, `balance-sheets`, `cash-flow-statements`, `events`; `GET /v1/news` | Research |
| Watchlists | watchlists + items CRUD | Watchlists |
| Calendar | `.../calendars/market-hours` (clock poller), `.../calendars/economic-events` (`get_economic_events`, Markets screen, P8-01); `GET /v1/clock` not used | Market status, poll pacing, economic calendar |
| Omni AI | threads, messages, `threads/{id}/response`, `GET /v1/omni-ai/responses/{id}` (poll), feedback, entitlements + entitlement-status + opt-out | Omni |
| Private markets | companies, IOIs, offerings, SPVs | Out of scope for v1 |

**Not in the API (verified):** WebSocket/streaming, price history (bars/candles),
server-side alerts, and locate request/accept.

**Orders**
- Types: `MARKET`, `LIMIT`, `STOP`, `STOP_LIMIT`, `TRAILING_STOP`, `TRAILING_STOP_LIMIT`
  (`trailing_offset` + `BPS`/`PRICE`; `TRAILING_STOP_LIMIT` also needs the signed
  `limit_offset`). `limit_price` is required for `LIMIT`/`STOP_LIMIT`, `stop_price` for
  `STOP`/`STOP_LIMIT`.
- Time in force: `DAY`, `GOOD_TILL_CANCEL`, `IMMEDIATE_OR_CANCEL`, `FILL_OR_KILL`,
  `GOOD_TILL_DATE` (requires `expires_at`, UTC), `AT_OPEN`, `AT_CLOSE`. Validate in `zod`
  and Rust.
- `quantity` is a decimal string: fractional shares may be allowed for common stock;
  options must be whole contracts.
- `position_intent` (`OPEN`/`CLOSE`, optional): the core sets it explicitly. `CLOSE`
  for a SELL fully covered by the long position (or a BUY covering a short), `OPEN` for
  a SELL that opens a short (§6.5). A SELL that partly closes and partly opens is
  **split into two orders** (close the long, then open the short) so each gets the right
  intent.
- `strategy`: `SOR` (default; the only one for OTC common stock), `VWAP`/`TWAP`
  (MARKET/LIMIT only), `DMA` (LIMIT only). VWAP/TWAP/DMA need `DAY` time-in-force and
  don't allow `extended_hours`. Validate this in `zod` **and** in Rust.
- Submit and preview both take an **array**. Preview returns **one entry per order**
  (success or error). Submit returns `200` with an `Order[]` (each with its own status,
  which can be `REJECTED`), or a whole-request `400` whose `details[].subject` names the
  failing order; whether the other orders went through is then undocumented, so they are
  treated as unknown and reconciled. Full rules: `SAFETY.md` §4.
- The maximum batch size isn't in the spec (the "1,000 orders" figure is marketing and
  unverified). Use a conservative cap, e.g. 50, until it's measured.
- Equities use `symbol` (ticker); options use the OSI symbol (`"TSLA  250117C00190000"`,
  note the padding). Never trim it. In the UI, the full padded OSI symbol is shown
  wherever a contract is identified (tables, order ticket, fills, confirm dialogs); a
  readable label such as "TSLA Jan 17 190C" may appear alongside it, never instead.

**Retry and idempotency rules (`client.rs`)**
- `GET`: retry with exponential backoff and jitter on network errors and 5xx.
- **`POST /orders`, `PATCH`/`DELETE` on orders: never retried automatically.**
  - Every order gets a unique client ID (e.g. `ip-<uuidv7>`, 39 chars) generated in Rust.
    In the **request** this is the `id` field (max 64 chars, unique per account); in
    **responses** it comes back as `client_order_id`. `order_ids` and the order-path
    `{order_id}` accept either the broker `id` or the `client_order_id`.
  - On timeout or a dropped connection, the result is **unknown**. Look it up with
    `GET .../orders?order_ids=<client_order_id>`, then mark the order *submitted* or *not
    submitted*. Only the user can resubmit.
- `401`: stop and ask for a new key (§4.6). `403`: show the permission error. No retry.
- Rate limits aren't documented (no 429 or Retry-After in the spec). Treat 429 as a
  rate limit anyway: honour `Retry-After` if present, otherwise back off, and show it
  in the UI.

**Local persistence**
- Secrets: keychain only (§4.1). Non-secret settings (live switch, poll intervals,
  selected account): `tauri-plugin-store`.
- Everything else goes in one **SQLite** file in the app data directory (`rusqlite`,
  owned by the Rust core, not reachable from the webview):
  - alert rules and their last-fired state;
  - submitted orders whose outcome is **unknown** until reconciled (§5 retry rules);
  - option-instruction submissions incl. **rejections**, which the API only returns in
    the POST response (§6.6);
  - an append-only local **audit log** of every preview, confirm, submit, cancel and
    instruction (with `request_id`), for debugging live orders.
- Schema migrations run at startup (embedded SQL files).

**Rust module layout**
```
src-tauri/src/
  lib.rs                     # Tauri setup, plugins, capabilities, command registration
  clearstreet/
    client.rs                # reqwest, auth, envelope parsing, retry rules above
    error.rs                 # typed errors incl. envelope error + request_id
    pagination.rs            # page_token iterator
    models/                  # serde structs; Decimal for money
  pollers.rs                 # §11
  safety/                    # preview → token → native dialog → submit; live switch; kill switch
                             #   (trading.rs = the only code that sends order-changing requests)
  orders/                    # draft, validate, short detection, reconcile (SAFETY.md)
  commands/                  # thin #[tauri::command] wrappers, one file per group
  keyring.rs  settings.rs    # as built: keystore/ (keychain.rs, file.rs, jwt.rs)
  db.rs                      # SQLite: alerts, unknown orders, instructions, audit log
  # novice redesign (built N1–N6; SAFETY.md §9):
  mode.rs                    # Guided/Pro + Practice/Real state (N-8)
  guided/                    # rules.rs (N-1…N-7), facts.rs, plan.rs, broad funds
  paper/                     # practice ledger; read-only API only (N-9)
  coach/                     # Anthropic client, gate.rs (the only way to it: consent, key, cap),
                             #   key/consent/settings/spend.rs, tools.rs (read-only allow-list), cache
  history.rs  learn.rs       # daily_closes recorder; glossary, lessons
```

---

## 6. Features

1. **Portfolio dashboard:** positions, P&L, balances, buying power, margin, exposure,
   portfolio history; account picker if there's more than one account.
2. **Quotes and charts:** live quotes from the snapshot poller; option chains.
   Charts use the **free TradingView widget** (Q2):
   - Display only, with TradingView's own data and attribution. TradingView's quotes may
     be delayed and can differ from ClearStreet's; the **ClearStreet snapshot price is
     the one shown in the order form**, and the chart is labelled "Chart data:
     TradingView".
   - Symbols are mapped to TradingView's format (`NASDAQ:AAPL`) using the instrument's
     exchange; if the mapping fails, show the quote without a chart.
   - Option contracts get no chart (the widget doesn't cover them); show the underlying.
   - No trading from the chart. Orders always go through our own form.
3. **Screeners:** catalog-driven filter builder (`/screener/catalog`), run
   (`POST /screener`), save/load, send results to a watchlist.
4. **Orders:** form for all types and strategies; batch preview with results per order;
   open orders; fills (`executions`); replace (`PATCH`); cancel; **cancel-all** kill
   switch.
5. **Short selling (easy-to-borrow only, Q1):**
   - The API has no "sell short" side. An order is `BUY` or `SELL`, and a `SELL` for
     more shares than you hold opens or adds to a short. So the core works out
     `short_qty = max(0, sell_qty − long_qty_held − qty already in open sell orders)`
     from live positions and open orders.
   - If `short_qty > 0`, the core **blocks the order before preview** unless all of
     these are true: `shortable_attribute = EASY_TO_BORROW`, `is_short_prohibited =
     false`, and the account is a margin account (balances `margin_type` is not `NONE`
     or `OTHER`; e.g. `REG_T`, `PORTFOLIO_MARGIN`). The block explains why.
   - Options: a `SELL` of a contract beyond what is held long would write it; that is
     always blocked (decision D4). Selling held contracts closes as usual.
   - The short part is sent with `position_intent = OPEN`; a mixed close+open SELL is
     split into two orders (§5 Orders).
   - Preview also returns broker-side errors (e.g. `BUYING_POWER`, not-shortable
     reasons) per order; show them as-is.
   - Rule 201: if the snapshot's `short_sale_restricted` is `true` **or `null`**, warn
     that the short may be rejected at or below the bid (the spec says `null` must not
     be read as "clear to short").
   - The order form shows "This opens a short of N shares" and the borrow rate
     (`/locates/rates`). Preview and the broker's own checks still apply.
   - The block lives in Rust (`safety/`), not only in the form, so a prefilled Omni
     order can't get around it.
   - Hard-to-borrow and not-shortable names show the status and reasons only. Locates are
     out of scope; the locate endpoints aren't used in v1.
6. **Option instructions (in v1, Q3):** exercise / do-not-exercise / contrary-exercise
   on held contracts (`POST .../positions/instructions`), tracked through
   `GET .../instructions`.
   - Rejections (duplicates, wrong day, not enough position) **only appear in the POST
     response**, never in the list, so the app must show them immediately and keep a
     local record.
   - The same §4.3 native-confirm gate applies, because exercising moves real money.
   - Expiry-day reminder: a notification on the morning of expiry for held contracts
     that are in the money or near it.
7. **Omni AI:**
   - Start/continue threads, poll responses, show thinking/progress parts, feedback.
   - Declare capabilities `PREFILL_ORDER`, `OPEN_CHART`, `OPEN_SCREENER`,
     `OPEN_ENTITLEMENT_CONSENT`.
   - `PREFILL_ORDER` comes in three forms in the spec: new order, modify order and
     cancel order. All three **only fill in** a form; nothing is sent without the
     §4.3 gate (cancels included).
   - `OPEN_CHART` opens the TradingView chart window with the given symbol (its
     `timeframe` maps to the widget's interval).
   - `OPEN_ENTITLEMENT_CONSENT` opens a consent screen backed by the entitlements
     endpoints (agreements, status, opt-out).
   - Check `entitlement-status` before enabling the chat for an account.
8. **Watchlists:** CRUD, live quotes, add from search and screener.
9. **Alerts (client-side):** rules on price / % move / position P&L, checked against
   poller data; desktop notifications. They only run while the app is running (an
   optional tray mode keeps it running in the background).
10. **Research:** fundamentals, financial statements, analyst reporting, earnings
    transcripts, corporate events, news.

---

## 7. Project structure

```
investpro/
  src-tauri/
    Cargo.toml  tauri.conf.json
    capabilities/            # per-window permission sets (main, chart)
    src/                     # §5 layout
  src/
    features/  dashboard/ market/ screener/ orders/ shorting/ options/
               omni/ watchlists/ alerts/ research/
    components/ lib/ store/ hooks/ api-types/   # generated from the spec
  mock/                      # Prism config + example overrides + stateful order mock
  docs/
    PLAN.md
    clearstreet-openapi.yaml # gitignored (proprietary)
  README.md  .gitignore
```

---

## 8. Risks and unknowns

| Risk | Impact | Mitigation |
|---|---|---|
| No account yet | Can't check real values | Mock server from the spec; contract tests vs mock; re-run against real API in Phase 1 |
| No streaming | UI only as fresh as the poll interval | §11 poll-and-push; show "last updated" |
| Chart/quote mismatch | TradingView widget data may be delayed or differ from ClearStreet | Label the chart source; order form uses ClearStreet prices only |
| Short detection wrong | A SELL that opens a short might not be caught | Compute in Rust from fresh positions and open orders; refresh both just before preview; unit-test edge cases |
| Undocumented rate limits | Pollers could be throttled | Conservative defaults, shared limiter, measure once live |
| Undocumented batch cap | A large batch might be rejected | Cap at 50; measure |
| No sandbox (Q5) | Can't test orders safely | Not relying on `api-dev`. Mock server for logic; live testing only with 1-share limit orders far from the market, cancelled straight away |
| No sandbox for orders | Real money at risk | Live switch off by default, preview → native confirm, small test orders, kill switch |
| Linux keychain missing | Weaker key storage | Passphrase-encrypted file (§4.1) with a warning |
| TradingView widget terms | Widget must keep TradingView branding and may change | Keep attribution; widget isolated so it's easy to swap later |
| Solo scope | Burnout or stalls | Phases below each deliver something usable; cut list in §10 |

---

## 9. Roadmap

Time is in **focused working days**: the phases below add up to **19–28 days**
(about 4–6 weeks full-time). For evenings and weekends, multiply by about 3: roughly
**8–12 weeks**.

If the ClearStreet account is delayed, **don't wait on Phase 1**: Phases 2–6 can be
built against the mock (Prism + the stateful order mock) and then re-verified live once
the key arrives. Only Phase 1's and Phase 3's live "done when" checks need the account.

**Phase 0: Scaffold + mock (2–3 days)**
Tauri v2 + React/TS; capabilities and CSP; keyring; settings; `CS_BASE_URL` switch;
Prism mock running; SQLite + migrations; `client.rs` with envelope, pagination, error
types and retry rules;
"connect account" screen; CI build on all 3 OSes.
*Done when:* the app builds on Win/macOS/Linux and shows a **mock** account and balance.

**Phase 1: Real connection + read-only dashboard (2–3 days)**
*Needs a ClearStreet account and key.*
Verify models against real responses (Prism proxy mode); positions/balances/history;
account picker;
poller framework (§11); 401/expiry handling.
*Done when:* the dashboard shows the **real** account and refreshes live.

**Phase 2: Instruments, quotes, watchlists (2–3 days)**
Start with a half-day **spike**: confirm the TradingView widget loads in a Tauri window
with no capabilities and a TradingView-only CSP. Then search, instrument detail,
snapshot poller, option chains, watchlist CRUD, isolated TradingView widget window +
symbol mapping.
*Done when:* search → live quote → add to watchlist works.

**Phase 3: Orders (4–6 days)**
Stateful order mock (submit → list, injectable timeouts); order form + validation for
all types, time-in-force values and strategies; client order ID (`id`); batch preview
with per-order results; preview token → native confirm → submit; live switch; open
orders, executions, replace, cancel, cancel-all; handling of unknown submit outcomes.
Short detection and splitting are built and tested here, but **every short is blocked**
until Phase 6 turns on easy-to-borrow shorts, so no SELL can open a short unchecked.
(Done in P6-03: `SHORTS_ENABLED = true`; writing options stays blocked.)
*Done when:* a 1-share limit order far from market can be previewed, confirmed,
replaced and cancelled live, and a simulated timeout ends in the right state.

**Phase 4: Omni AI (3–4 days)**
Entitlement check and consent screen; threads; response polling; structured actions
(prefill → order form).
*Done when:* "Buy 1 AAPL at 150 limit" in Omni pre-fills the form, and nothing submits
without the native confirm.

**Phase 5: Screeners + alerts (3–4 days)**
Catalog-driven builder, saved screeners, results → watchlist; alert rules engine +
notifications; optional tray mode.
*Done when:* a saved screener's results land in a watchlist and a price alert fires.

**Phase 6: Research, shorting, options (3–5 days)**
Research views; short detection + easy-to-borrow gate + Rule 201 warning (P6-03 done:
easy-to-borrow shorts on, Rule 201 from a fresh snapshot, borrow rate shown; opening
option sells, i.e. writing, are blocked by user decision 2026-12-09); option exercise
instructions + expiry reminders.
*Also:* Linux encrypted-file key storage can land earlier, in Phase 0, if you develop on
Linux.
*Done when:* everything in scope from §1 works.

**Phase 7: Polish (ongoing)**
Updater, code signing (macOS notarisation, Windows signing), onboarding, error UX,
tests.

**Phase 8: Plan completion** (done; `TASKS.md` P8-01…P8-08)
Markets and Options screens, Settings completion, startup update check, Omni feedback,
exposure tiles, 403/offline banners, doc fixes. Release 0.1.2.

### Novice redesign roadmap (approved 2026-12-10; built N1–N6, release 0.2.0)

Design: `NOVICE_REDESIGN.md`. Contracts: `SAFETY.md` §9, `IPC.md` § Novice redesign,
`DB_SCHEMA.md` 0003–0008, `UI_SPEC.md` §10, `TESTING.md` §7. Tasks: `TASKS.md` § Novice
redesign. Each phase ships on its own; N1–N3 need no AI at all. Focused days, as above.

| Phase | Scope | Done when |
|---|---|---|
| **N0 Spec (done in docs)** | Decisions D-N1…D-N7 recorded; §8 data gaps checked against the spec; SAFETY/IPC/DB/UI/TESTING/TASKS updated | Docs merged; TASKS.md has N-tasks |
| **N1 Foundations (3–4 d)** | Option-chain expiry picker fix (N1-01); mode state + N-8; profile + plan storage; static glossary; Today screen with the rules-based health card; `daily_closes` recorder; Guided navigation | A new user sets a plan and sees plan health with no AI; Pro mode reachable only through N-8 |
| **N2 Practice (3–4 d)** | `paper/` engine, ledger, fills at bid/ask, PRACTICE badge, N-9 boundary tests, mock-only | Full buy/sell cycle in practice on live (mock) quotes; zero order-endpoint calls (tested) |
| **N3 Guided trade + rules (4–5 d)** | Dollar-based trade flow, protected limit, N-1…N-7 in Rust with every named test, pre-trade facts, journal | A Guided buy in practice and in real mode goes through the unchanged native gate; every N-test passes |
| **N4 Coach engine (4–6 d)** | Anthropic client in Rust, consent, key storage, read-only tool registry + test, cache, spend meter/cap, fake client + mock endpoint, explain-term, company card | The coach answers grounded questions with citations on the mock; the registry test proves there is no write path |
| **N5 Coach everywhere (4–6 d)** | Pre-trade review + 40-scenario golden set, daily brief, NL screener, NL alerts, rebalance assistant | Golden set passes on the fake; rebalance proposal → batch preview → one native confirm |
| **N6 Learn + review (3–4 d)** | Lessons (AI-drafted, user-reviewed, static), lesson links, monthly review, thesis revisit, graduation checklist, pre-share advice-language review | First run → practice → first real trade works end to end; the pre-share checklist (UI_SPEC §10.14) is done before any build is shared |

---

## 10. Cut list (if time runs short)

You chose to keep the full scope. If time runs short anyway, drop in this order: tray-mode
alerts → expiry reminders → research statements beyond fundamentals → saved screeners
→ execution strategies other than SOR. (Private markets and locates are already out.)

---

## 11. Real-time model (poll-and-push)

- One shared **rate limiter** in Rust; every poller goes through it.
- Pollers (`tokio` tasks) emit Tauri events, and React subscribes with `listen()`:

  | Poller | Endpoint | Event | Interval (open / closed) |
  |---|---|---|---|
  | Quotes | `market-data/snapshot`, **100 ids per call**, split into chunks | `market-data` | 2–5 s / 60 s |
  | Portfolio | `positions` + `balances` | `position-update` | 10 s / 5 min |
  | Orders | `orders` (open) + `executions` | `order-update` | 2 s while orders are open, else 30 s |
  | Omni | `omni-ai/responses/{id}` | `omni-response` | 1 s → back off, stop on a final status |
  | Market clock | `calendars/market-hours` only (`/v1/clock` isn't used) | `market-status` | 1 min; sets the open/closed pace |

- Only poll what's on screen or needed by an active alert. Stop polling when the
  window is hidden, unless tray-mode alerts are on.
- Back off on errors; show "last updated" and connection health in the status bar.
- Omni: follow `continued_in_response_id` when a response is `steered` or `merged`.

---

## 12. Decisions log

| # | Question | Decision |
|---|---|---|
| Q1 | Hard-to-borrow shorts (API can't request locates) | Easy-to-borrow shorts only; hard-to-borrow blocked in-app (§6.5) |
| Q2 | Charts without a price-history endpoint | Free TradingView widget, display only, isolated window (§6.2, §4.5) |
| Q3 | Option exercise instructions in v1 | Yes (§6.6) |
| Q4 | Linux with no keychain service | Passphrase-encrypted local file (§4.1) |
| Q5 | Ask ClearStreet about a sandbox | No. Mock server + tiny live orders (§8) |
| Scope | 8–12 weeks of evenings (19–28 focused days) | Keep the full scope (§10) |
| D1 | Live switch on restart | Always off at launch (§4.3) |
| D2 | Preview token lifetime | 60 s, or until any edit (§4.3) |
| D3 | Option contract display | Full padded OSI symbol everywhere; readable label only alongside (§5) |
| D4 | Selling options to open (writing), 2026-12-09 | Blocked before preview (`option_writing`); closing sells of held contracts and option buys are fine (SAFETY.md §3) |
| D-N1 | Second AI provider for the coach (2026-12-10) | Yes: Claude (Anthropic Messages API) called only from Rust; own consent screen listing exactly what is sent; the user's Anthropic key in the OS keychain, never leaves Rust (`SAFETY.md` C-1, `x-api-key` redacted); monthly spend cap + visible meter; Omni stays as an optional second source |
| D-N2 | Audience (2026-12-10) | The user and family/friends: coach educational and plan-relative, never "buy X"/"you should"; disclaimers on every coach surface; the advice-language review checklist before sharing any build (`UI_SPEC.md` §10.13–§10.14) |
| D-N3 | ClearStreet account for an individual (2026-12-10) | Answered: the user has a funded individual account |
| D-N4 | Pro mode (2026-12-10) | Today's app unchanged, unlocked on purpose (N-8) |
| D-N5 | Guided limits (2026-12-10) | Position limit 10% (extra acknowledgment), hard ceiling 35% (blocked), 30 s cool-off for an order over 20% of the portfolio; editable in the plan within bounds (`SAFETY.md` §9.1) |
| D-N6 | First-run mode (2026-12-10) | Practice (paper money) |
| D-N7 | Lessons (2026-12-10) | AI-drafted, user-reviewed, shipped as static content |

Open questions for the novice redesign (with recommended defaults): `NOVICE_REDESIGN.md`
§9.1 (OQ-1…OQ-12).
