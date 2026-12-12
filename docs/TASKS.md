# InvestPro: task breakdown

Small, ordered tasks for building the app. Each task is meant to be done in one sitting
by one agent. **Do one task at a time, in order, unless a task says it can run in
parallel.** Before starting, read `CLAUDE.md` and every doc the task lists under *Read*.

Task format:
- **Depends on**: tasks that must be finished first.
- **Read**: docs/sections you need.
- **Files**: what you create or change (others only if unavoidable; say so).
- **Steps**: what to do.
- **Done when**: acceptance criteria. All must be true, plus the general Definition of
  Done in `CLAUDE.md`.

Status is tracked by the user. When you finish, report: task ID, what changed, test
results, anything you couldn't verify, and any doc you think is wrong.

---

## Phase 0: Scaffold + mock

### P0-01 Create the Tauri v2 + React project
- **Depends on**: —
- **Read**: CLAUDE.md (layout, tooling), PLAN.md §3, §7
- **Files**: `package.json`, `pnpm-lock.yaml`, `vite.config.ts`, `tsconfig*.json`,
  `index.html`, `src/main.tsx`, `src/App.tsx`, `src-tauri/**` (generated), `.gitignore`
- **Steps**:
  1. In the repo root (not a subfolder) run `pnpm create tauri-app` equivalent for
     Tauri v2, template React + TypeScript + Vite, identifier `com.investpro.app`,
     product name `InvestPro`. If the generator insists on a subfolder, move its contents
     to the root.
  2. Window config in `tauri.conf.json`: label `main`, title `InvestPro`, width 1440,
     height 900, minWidth 1280, minHeight 800.
  3. Add Rust crates to `src-tauri/Cargo.toml` (latest compatible versions, pin
     minor): `tauri` (v2), `tauri-plugin-dialog`, `tauri-plugin-store`,
     `tauri-plugin-notification`, `reqwest` (features `json`, `rustls-tls`,
     default-features = false), `tokio` (`full`), `serde` (`derive`), `serde_json`,
     `rust_decimal` (`serde-with-str`), `rust_decimal_macros`, `thiserror`, `anyhow`,
     `tracing`, `tracing-subscriber` (`env-filter`, `json`), `tracing-appender`,
     `keyring`, `argon2`, `chacha20poly1305`, `secrecy`, `zeroize`, `rusqlite`
     (`bundled`), `uuid` (`v7`, `serde`), `chrono` (`serde`), `base64`, `rand`,
     `async-trait`, `url`.
  4. Add JS deps: `react`, `react-dom`, `react-router-dom`, `@tanstack/react-query`,
     `zustand`, `react-hook-form`, `zod`, `@hookform/resolvers`, `@tauri-apps/api`,
     `@tauri-apps/plugin-store` (not used by UI yet; skip if unneeded). Dev:
     `typescript`, `vite`, `@vitejs/plugin-react`, `tailwindcss`, `@tailwindcss/vite`,
     `@types/node`, `vitest`, `jsdom`, `@testing-library/react`,
     `@testing-library/jest-dom`, `@testing-library/user-event`, `eslint`,
     `@typescript-eslint/*`, `eslint-plugin-react-hooks`, `prettier`,
     `openapi-typescript`, `@stoplight/prism-cli`, `concurrently`.
  5. Create empty folders with `.gitkeep`: `src/features`, `src/components`, `src/lib`,
     `src/api-types`, `src/styles`, `mock`, `src-tauri/migrations`.
  6. Confirm `.gitignore` still contains `clearstreet-openapi.yaml`, `node_modules/`,
     `dist/`, `src-tauri/target/`, `.env`.
- **Done when**: `pnpm install` and `pnpm tauri dev` open an empty 1440×900 window titled
  InvestPro on your OS; `cargo build` succeeds; the spec is not tracked by git
  (`git check-ignore docs/clearstreet-openapi.yaml` prints the path).

### P0-02 Tooling, scripts, tokens, fonts
- **Depends on**: P0-01
- **Read**: CLAUDE.md (commands), UI_SPEC.md §1–§3
- **Files**: `package.json` scripts, `.eslintrc.cjs` (or flat config), `.prettierrc`,
  `vitest.config.ts`, `src/test/setup.ts`, `vite.config.ts` (add the `@tailwindcss/vite` plugin; Tailwind 4 needs no `tailwind.config.ts` or PostCSS config),
  `src/styles/tokens.css`, `src/styles/global.css`, `src/main.tsx` (font imports),
  `src-tauri/rustfmt.toml`, `src-tauri/clippy.toml` (optional)
- **Steps**:
  1. Scripts: `test` (vitest run), `lint` (eslint . --max-warnings 0), `typecheck`
     (tsc --noEmit), `format` (prettier --write .), `gen:api` (openapi-typescript
     docs/clearstreet-openapi.yaml -o src/api-types/clearstreet.ts), plus the `mock*`
     scripts from TESTING.md §3.
  2. Write `tokens.css` exactly as UI_SPEC §1. Fonts come from the Fontsource packages
     `@fontsource-variable/inter` and `@fontsource-variable/jetbrains-mono` (OFL),
     imported in `src/main.tsx` (decided by the user instead of hand-downloaded files).
  3. Tailwind 4 is configured in CSS: in `global.css`, `@import "tailwindcss";` then an `@theme` block mapping colours/fonts/radii to the token variables; reset the default palette with `--color-*: initial;`
  4. `global.css`: Tailwind layers, `body { background: var(--bg); color: var(--text);
     font-family: var(--font-ui); }`, focus-visible outline rule from UI_SPEC §3.
  5. Run `pnpm gen:api` once; commit the generated file? **No**: add
     `src/api-types/clearstreet.ts` to `.gitignore` (it's derived from the proprietary
     spec) and run `gen:api` as a `postinstall` script.
- **Done when**: `pnpm lint`, `pnpm typecheck`, `pnpm test` (with one trivial test) pass;
  the window background is `#0B0E13` with Inter text; `src/api-types/clearstreet.ts`
  exists locally and is git-ignored.

### P0-03 Build profiles and base URL
- **Depends on**: P0-01
- **Read**: PLAN.md §4.7, IPC.md (`get_build_info`)
- **Files**: `src-tauri/Cargo.toml` (`[features] prod = []`), `src-tauri/src/config.rs`,
  `src-tauri/src/commands/app.rs`, `src/lib/ipc.ts`
- **Steps**: `config.rs` exposes `pub const BASE_URL: &str` = `https://api.clearstreet.com`
  with feature `prod`, else `http://localhost:4011`; `pub const BUILD: &str` = `"prod"` /
  `"mock"`. Add `get_build_info` command. Add a unit test asserting the non-prod URL is
  localhost. No env var or setting can override it.
- **Done when**: `get_build_info` returns `{version, build:"mock", host:"localhost:4011"}`
  in dev; `cargo build --features prod` compiles; grep shows `api-dev` appears nowhere.

### P0-04 Errors and logging
- **Depends on**: P0-01
- **Read**: IPC.md § Errors, CLAUDE.md conventions, DB_SCHEMA.md § Where other data lives (logs)
- **Files**: `src-tauri/src/error.rs`, `src-tauri/src/logging.rs`, `src-tauri/src/lib.rs`,
  `src/lib/types.ts` (AppError type)
- **Steps**: `AppError` enum with variants matching `kind` values; custom `Serialize` →
  `{kind, message, requestId?, details?}`; `From<reqwest::Error>` → `network`. Logging:
  `tracing-subscriber` to stdout (dev) + daily-rotated file in app log dir, 7 files.
  Add a redaction layer/helper so any field named `authorization`, `key`, `token`,
  `passphrase` is replaced by `"[redacted]"`.
- **Done when**: unit tests: each variant serialises to the right `kind`; a log line with
  `authorization = "Bearer abc"` is written as `[redacted]`.

### P0-05 ClearStreet HTTP client
- **Depends on**: P0-03, P0-04
- **Read**: PLAN.md §5 (envelope, retry rules), TESTING.md §2, SAFETY.md S-1/S-12
- **Files**: `src-tauri/src/clearstreet/{mod.rs,api.rs,client.rs,envelope.rs,pagination.rs,rate_limit.rs}`
- **Steps**:
  1. `Envelope<T> { data: Option<T>, error: Option<ApiError>, metadata: ResponseMetadata }`
     where `ApiError { code: i32, message: String, details: Option<Vec<serde_json::Value>> }`
     and `ResponseMetadata { request_id: String, next_page_token, page_number,
     previous_page_token, total_items, total_pages }`.
  2. `ClearStreetApi` trait (TESTING.md §2) and `HttpClient` impl: base URL from
     config, `Authorization: Bearer` from a `SecretString` supplier, 10 s timeout for GET,
     `User-Agent: InvestPro/<version>`.
  3. GET retry: up to 3 retries on network error or 5xx, backoff 500 ms × 2ⁿ ± 20 %
     jitter. No retry on 4xx.
  4. 401 → `AppError::Unauthorized` and call a registered `on_unauthorized` callback
     (session module will stop pollers). 403 → `Forbidden`. 429 → `RateLimited`, honour
     `Retry-After` seconds if present else 5 s; the shared limiter pauses all requests
     until then and emits `rate-limited`.
  5. `send_json` (POST/PATCH/DELETE) never retries; timeout passed by caller. It takes
     `guard: Option<&TradingGuard>` and refuses the five order-changing endpoints
     without one (SAFETY.md S-1); `TradingGuard` lives in `safety/mod.rs`. 4xx other than
     401/403/429 return `Ok(envelope)` with `http_status` set so callers can read
     `error.details`.
  6. Shared rate limiter: token bucket, default 8 requests/s, burst 16, every request
     awaits it.
  7. `pagination.rs`: `async fn fetch_all<T>(api, path, query, page_size) -> Vec<T>`
     following `next_page_token` (stop after 50 pages, log a warning).
- **Done when**: unit tests with a local `tokio` test HTTP server (or `FakeApi` for the
  higher layers): envelope parse success/error; GET retried 3× on 500 then `server`
  error; POST not retried on 500; 401 triggers callback; 429 with `Retry-After: 2` delays
  the next request ≥ 2 s (use paused tokio time); pagination follows tokens.

### P0-06 API models
- **Depends on**: P0-05
- **Read**: `docs/clearstreet-openapi.yaml` components (schemas named below), CLAUDE.md conventions
- **Files**: `src-tauri/src/clearstreet/models/{account.rs,balances.rs,position.rs,order.rs,execution.rs,instrument.rs,market_data.rs,calendar.rs,instruction.rs,watchlist.rs,omni.rs,mod.rs}`
- **Steps**: Serde structs for `Account`, `AccountBalances`, `Position`, `Order`,
  `NewOrderRequest`, `ReplaceOrderRequest`, `OrderPreviewEntry`/`OrderPreview`/
  `OrderPreviewDelta`/`OrderPreviewError`, `Execution`, `InstrumentCore`, `Instrument`,
  `MarketDataSnapshot`/`SnapshotQuote`/`SnapshotLastTrade`, `MarketHoursDetail`,
  `MarketStatus`, `PortfolioHistorySegment`, `PositionInstruction`,
  `PositionInstructionSubmissionRequest`, `LocateRate`, `WatchlistEntry`,
  `WatchlistDetail`, Omni `Response`/`ResponseStatus`/content parts/`StructuredAction`.
  Every money/quantity string → `Decimal` with `rust_decimal::serde::str` (and
  `str_option` for nullable). Enums get `#[serde(other)] Other`. Nullable fields →
  `Option`. `NewOrderRequest.id` is the client order ID (max 64).
- **Done when**: a test deserialises each schema's example from small fixture files in
  `src-tauri/tests/fixtures/` (hand-copied from the spec's examples) and round-trips
  `NewOrderRequest` to JSON with prices as strings.

### P0-07 SQLite database
- **Depends on**: P0-04
- **Read**: DB_SCHEMA.md (all)
- **Files**: `src-tauri/src/db.rs`, `src-tauri/migrations/0001_init.sql`
- **Done when**: every function in DB_SCHEMA.md § Rust API exists with a unit test on an
  in-memory DB; migrations set `user_version = 1`; re-running migrate is a no-op.

### P0-08 Key storage and session
- **Depends on**: P0-05, P0-07
- **Read**: PLAN.md §4.1, §4.6; IPC.md `commands/session.rs`; UI_SPEC §5.1–5.2
- **Files**: `src-tauri/src/keystore/{mod.rs,keychain.rs,file.rs}`, `src-tauri/src/session.rs`,
  `src-tauri/src/commands/session.rs`
- **Steps**:
  1. `KeyStore` trait: `load() -> Result<Option<SecretString>>`, `save(&SecretString)`,
     `delete()`. `Keychain` impl via `keyring` (service `com.investpro.app`, user
     `clearstreet-api-key`). On Linux, if the keychain errors with "no backend/platform
     failure", use `EncryptedFile`.
  2. `EncryptedFile`: file `<app_data_dir>/key.enc` = JSON `{v:1, salt, nonce,
     ciphertext}` (base64). Argon2id params m=64 MiB, t=3, p=1; XChaCha20-Poly1305.
     Permissions 0600. Wrong passphrase counter in memory; 5 wrong → 30 s lockout.
  3. JWT expiry: decode the middle segment (base64url, no verification), read `exp` if
     present. Never log the token.
  4. Session state machine per IPC.md `SessionState`; emit `session-changed` on every
     change. On `connect_account`: call `GET /v1/accounts` with the new key; only save if
     it returns 200.
- **Done when**: unit tests: encrypt/decrypt round trip; wrong passphrase fails;
  lockout after 5; JWT `exp` parsed; key never appears in `Debug` output of any type
  (`SecretString`). Manual: connect against the mock persists across restart (macOS/
  Windows keychain).

### P0-09 Settings store
- **Depends on**: P0-01
- **Read**: IPC.md `Settings`, DB_SCHEMA.md
- **Files**: `src-tauri/src/settings.rs`, `src-tauri/src/commands/app.rs`
- **Done when**: `get_settings`/`update_settings` persist via `tauri-plugin-store`
  (`settings.json`) with the defaults: compact, LIMIT, DAY, alerts on, expiry on, tray
  off, omniDockWidth 460. `liveTrading` is not a field (test asserts unknown key ignored).

### P0-10 Capabilities, CSP, windows
- **Depends on**: P0-01
- **Read**: IPC.md § Window capabilities, PLAN.md §4.2
- **Files**: `src-tauri/capabilities/main.json`, `src-tauri/capabilities/chart.json`,
  `src-tauri/tauri.conf.json`
- **Done when**: main window CSP set as in IPC.md; dialog/notification plugins are
  initialised in Rust but **not** granted to any window; `chart.json` grants nothing;
  `pnpm tauri dev` still runs. Add a short comment in each JSON explaining why.

### P0-11 Mock servers (base)
- **Depends on**: P0-02
- **Read**: TESTING.md §3–§4
- **Files**: `mock/stateful.mjs`, `mock/seed.mjs`, `mock/README.md`
- **Steps**: implement the proxy to Prism, seed data, `GET /v1/accounts`, balances,
  positions, instruments for the seeded symbols, `/__mock/reset`, `/__mock/expire-key`.
  Order endpoints come in P3-01.
- **Done when**: `pnpm mock` starts both; `curl -H 'Authorization: Bearer x'
  localhost:4011/v1/accounts` returns the two seeded accounts; an unknown path is
  answered by Prism.

### P0-12 App shell and Connect screen
- **Depends on**: P0-02, P0-08, P0-09, P0-10, P0-11
- **Read**: UI_SPEC §4, §5.1, §5.2, §6.2; IPC.md session + events
- **Files**: `src/App.tsx`, `src/routes.tsx`, `src/features/shell/{TopBar.tsx,SideNav.tsx,StatusBar.tsx,Shell.tsx}`,
  `src/features/connect/{ConnectPage.tsx,UnlockPage.tsx}`, `src/lib/{ipc.ts,events.ts,queryClient.ts,format.ts}`,
  `src/assets/logo.svg`
- **Steps**: routes per UI_SPEC §4; on start call `get_session_state` and route; shell
  with top bar (logo, account picker, search placeholder, market status placeholder,
  live toggle placeholder disabled, Cancel all disabled), side nav, status bar; Connect
  and Unlock pages with exact copy; a temporary Portfolio page that shows account id and
  `equity` from `get_balances`.
- **Done when**: against the mock: fresh install → Connect → paste anything → Portfolio
  shows account 19816 and its equity; restart skips Connect.
  `format.ts` implemented with all tests from TESTING.md §5.

### P0-13 CI workflow (only if the user has created a GitHub remote)
- **Depends on**: P0-02
- **Files**: `.github/workflows/ci.yml`
- **Steps**: matrix ubuntu-22.04 / macos-latest / windows-latest; install Linux deps for
  Tauri (webkit2gtk-4.1 etc.); `pnpm install --frozen-lockfile` (note: `gen:api` needs
  the spec, which isn't in git → make `postinstall` skip gracefully when the spec is
  missing and have TS types needed by CI checked in a minimal hand-written form, or skip
  typecheck of generated types in CI; ask the user which); `cargo test`, `cargo clippy
  -D warnings`, `cargo fmt --check`, `pnpm lint`, `pnpm test`, `pnpm tauri build --debug`.
- **Done when**: workflow green on all three OSes.

**Phase 0 done when**: the app builds on Windows, macOS and Linux and shows the mock
account and balance.

---

## Phase 1: Real connection + read-only dashboard

### P1-01 Poller framework
- **Depends on**: P0-05, P0-12
- **Read**: PLAN.md §11, IPC.md § Events (`poller-health`)
- **Files**: `src-tauri/src/pollers/{mod.rs,scheduler.rs}`
- **Steps**: a `Poller` struct per kind owning a `tokio` task with: interval (open/closed
  pair), `paused` flag, `run_once()` closure, exponential backoff on error (×2 up to
  5 min), emits `poller-health` after each run. `PollerHub` holds all pollers, exposes
  `pause_all()` (on 401, window hidden) and `resume_all()`, and `set_market_open(bool)`.
  Window hidden/shown: listen to Tauri window events; when hidden and tray mode off →
  pause all except clock.
- **Done when**: unit tests with paused tokio time: interval respected; backoff doubles;
  pause stops calls; resume restarts; health events emitted.

### P1-02 Market clock poller
- **Depends on**: P1-01
- **Files**: `src-tauri/src/pollers/clock.rs`, `src-tauri/src/commands/market.rs` (`get_market_status`),
  `src/features/shell/MarketStatus.tsx`
- **Done when**: every 60 s polls `/v1/calendars/market-hours`, emits `market-status`,
  calls `PollerHub::set_market_open`; top bar shows the four states from UI_SPEC §4.

### P1-03 Accounts + portfolio poller
- **Depends on**: P1-01, P0-06
- **Files**: `src-tauri/src/commands/accounts.rs`, `src-tauri/src/pollers/portfolio.rs`,
  `src/features/shell/AccountPicker.tsx`
- **Done when**: commands from IPC.md accounts group work; poller emits
  `position-update` every 5–10 s (open) / 5 min (closed); account picker switches
  account (calls `select_account`, pollers restart, queries refetch); hidden when one
  account.

### P1-04 Dashboard screen
- **Depends on**: P1-03, P2-00 (P2-00 can be done during Phase 1)
- **Read**: UI_SPEC §5.3; canvas "Dashboard"
- **Files**: `src/features/dashboard/{PortfolioPage.tsx,Tiles.tsx,HistoryChart.tsx,PositionsTable.tsx,RightRail.tsx}`
- **Done when**: all four states implemented; tiles, history (range switch), positions
  table, right rail (watchlist part may show "No watchlist yet" until P2-04) render from
  mock data; values update live from `position-update`; vitest covers loading/empty/
  error.

### P1-05 Session errors and banners
- **Depends on**: P1-01, P0-12
- **Files**: `src/features/shell/Banners.tsx`, `src-tauri/src/session.rs`
- **Done when**: with `/__mock/expire-key`, the app shows the 401 banner, pollers stop,
  live trading (once it exists) is off, "Paste new key" goes to Connect; key expiring in
  ≤ 7 days shows the amber banner (test with a fake JWT); 429 banner via mock scenario.

### P1-06 Real API check (user-assisted)
- **Depends on**: P1-01…P1-05 and a real ClearStreet key
- **Steps**: write `docs/notes/phase1-api-check.md` with the steps from TESTING.md §3
  (Prism proxy) for the user to run; after they run it, record any model mismatches and
  fix the models.
- **Done when**: the user confirms the dashboard shows their real account and refreshes.

---

## Phase 2: Instruments, quotes, watchlists

### P2-00 Component library
- **Depends on**: P0-02
- **Read**: UI_SPEC §7, §3, §9; canvas "Foundations"
- **Files**: `src/components/*.tsx` + `*.test.tsx`, `src/components/icons/*.tsx`
- **Done when**: every component in UI_SPEC §7 exists with the listed props and a test
  per state; a dev-only route `/dev/components` shows them all (excluded from prod
  build).
- *Can run in parallel with Phase 1 tasks.*

### P2-01 Chart window spike (half day)
- **Depends on**: P0-10
- **Read**: IPC.md § Window capabilities (chart options A/B), PLAN.md §4.5, §6.2
- **Steps**: try option A, then B if A fails; the window must show a TradingView
  Advanced Chart for `NASDAQ:AAPL` and must not be able to call any command (verify:
  `window.__TAURI_INTERNALS__` is undefined or invoke fails).
- **Done when**: chosen option documented in IPC.md and PLAN.md §4.5; a throwaway
  branch or note shows it working on the user's OS.

### P2-02 Search + instrument page
- **Depends on**: P1-01, P2-00
- **Files**: `src-tauri/src/commands/market.rs` (search, get_instrument, get_borrow_rate),
  `src/features/market/{SearchBox.tsx,InstrumentPage.tsx}`
- **Done when**: ⌘K focuses search; typing debounces 200 ms, shows up to 20 results with
  symbol, name, type; Enter opens `/instrument/:id` with header + badges per UI_SPEC
  §5.5.

### P2-03 Quote poller and subscriptions
- **Depends on**: P1-01
- **Files**: `src-tauri/src/pollers/quotes.rs`, `src-tauri/src/commands/market.rs`
  (`get_snapshots`, `set_quote_subscriptions`), `src/lib/useQuotes.ts`
- **Steps**: union of all owners' ids → chunks of 100 → snapshot calls → `market-data`
  event; 2 s open / 60 s closed (make 2–5 s configurable constant, default 3 s). Hook
  `useQuotes(owner, ids)` registers on mount, unregisters on unmount.
- **Done when**: instrument page quote updates; leaving the page removes its ids
  (verified by a Rust test on the subscription set and a vitest on the hook).

### P2-04 Watchlists
- **Depends on**: P2-02, P2-03
- **Files**: `src-tauri/src/commands/watchlists.rs`, `src/features/watchlists/*`, right
  rail in dashboard
- **Done when**: create/delete watchlists, add/remove symbols, live quotes in the table,
  dashboard right rail shows the first watchlist.

### P2-05 Option chain
- **Depends on**: P2-03
- **Files**: `src-tauri/src/commands/market.rs` (expiries, chain), `src/features/options/ChainPage.tsx`
- **Done when**: expiry tabs, calls/puts by strike with BID/ASK/LAST/IV/DELTA/OI, ITM
  shading, OSI symbols exact; clicking a price opens the ticket (stub until P3-09).

### P2-06 Chart window
- **Depends on**: P2-01
- **Files**: `src-tauri/src/chart.rs`, `src-tauri/src/commands/app.rs` (`open_chart_window`),
  chart page per the chosen option
- **Steps**: map exchange → TradingView prefix: `XNAS`/NASDAQ → `NASDAQ`, `XNYS`/NYSE →
  `NYSE`, `ARCX`/NYSE Arca → `AMEX`, `BATS`/Cboe BZX → `BATS`; unknown → show "No chart
  available for {SYMBOL}." Options → open the underlying. Reuse the window if open
  (update symbol).
- **Done when**: "Open chart" on AAPL shows the chart; on an option opens the
  underlying; footer text present.

---

## Phase 3: Orders

### P3-01 Stateful mock: orders
- **Depends on**: P0-11
- **Read**: TESTING.md §4 (all)
- **Done when**: every handled endpoint and control endpoint in TESTING.md §4 works;
  `mock/README.md` has curl examples; a small `node --test mock/stateful.test.mjs`
  covers submit/list/cancel/timeout.

### P3-02 Order validation
- **Depends on**: P0-06
- **Read**: SAFETY.md §2
- **Files**: `src-tauri/src/orders/{mod.rs,draft.rs,validate.rs}`, `src/features/orders/schema.ts` (+ tests)
- **Done when**: every V-rule implemented in Rust with pass/fail tests; zod schema
  mirrors them with matching messages and tests.

### P3-03 Short detection and split
- **Depends on**: P3-02
- **Read**: SAFETY.md §1 (S-7…S-10), §3
- **Files**: `src-tauri/src/orders/short.rs`
- **Steps**: implement exactly; **in Phase 3 every short is blocked** (lifted in P6-03) with reason
  `"short selling arrives in Phase 6"` behind a const `SHORTS_ENABLED = false`. The
  analysis, split and intent logic are complete and tested now; Phase 6 flips the
  flag.
- **Done when**: every row of the §3 table is a passing test (with `SHORTS_ENABLED =
  true` in tests), plus a test that with the flag false any short is blocked.

### P3-04 Live trading switch
- **Depends on**: P0-12
- **Read**: SAFETY.md §7, UI_SPEC §6.1, §6.3
- **Files**: `src-tauri/src/safety/{mod.rs,dialog.rs,live.rs}`, `src-tauri/src/commands/live.rs`,
  `src/features/shell/LiveToggle.tsx`
- **Done when**: tests `s3_*`; toggle UI per spec; dialog strings exact; turning on with
  the safe button leaves it off.

### P3-05 Preview and token store
- **Depends on**: P3-03, P3-01
- **Read**: SAFETY.md §4 (up to step "PreviewResult"), IPC.md `preview_batch`
- **Files**: `src-tauri/src/safety/preview.rs`, `src-tauri/src/commands/orders.rs`
  (`validate_order`, `preview_batch`)
- **Done when**: tests `s6_*`, `s8_*`, `s11_*`, `s14_*`; preview against the mock
  returns entries; `preview-invalidated` fires at 60 s.

### P3-06 Submit with native confirm
- **Depends on**: P3-04, P3-05, P0-07
- **Read**: SAFETY.md §4 (all), §1 S-1/S-4/S-5/S-16, UI_SPEC §6.3
- **Files**: `src-tauri/src/safety/{submit.rs,trading.rs}`, `src-tauri/src/commands/orders.rs` (`submit_batch`)
- **Done when**: `TradingGuard` is used per SAFETY.md S-1 (the guard type and the client check already exist since P0-05; `safety/trading.rs` is the first real caller of `TradingGuard::new`); tests `s1_*`, `s2_*`, `s4_*`, `s5_*`, `s12_*` and all four response-mapping
  tests; audit rows written; module privacy makes `trading.rs` unreachable outside
  `safety` (a compile-fail comment/test isn't required, but grep shows no other caller).

### P3-07 Reconciliation
- **Depends on**: P3-06
- **Read**: SAFETY.md §5
- **Files**: `src-tauri/src/orders/reconcile.rs`, commands `check_unknown_order`,
  `dismiss_unknown_order`, `resubmit_unknown_order`
- **Done when**: reconcile tests pass; against mock `timeout` and `drop` scenarios the
  UI row goes UNKNOWN → NEW; app restart resumes checking.

### P3-08 Orders poller and lists
- **Depends on**: P3-06, P2-00
- **Files**: `src-tauri/src/pollers/orders.rs`, `src/features/orders/{OrderLists.tsx,OpenOrdersTable.tsx,FillsTable.tsx}`
- **Done when**: `order-update` every 2 s while open orders exist, else 30 s; tabs Open/
  Fills today/All per UI_SPEC §5.4 with badges; status changes announced in the live
  region; Cancel all button in the top bar shows the open count.

### P3-09 Order ticket and batch preview UI
- **Depends on**: P3-05, P3-06, P2-00
- **Read**: UI_SPEC §5.4 (all), canvas "Orders"
- **Files**: `src/features/orders/{OrdersPage.tsx,Ticket.tsx,BatchPreview.tsx,ShortCallout.tsx,useTicketStore.ts}`
- **Done when**: every field/condition/disable rule from UI_SPEC §5.4; `validate_order`
  on change; Add to batch / Preview / Submit flow works against the mock; preview expiry
  disables Submit; ⌘Enter previews; vitest covers conditional fields and disabled
  strategies.

### P3-10 Replace, cancel, cancel all
- **Depends on**: P3-06, P3-08
- **Files**: `src-tauri/src/safety/{replace.rs,cancel.rs}`, commands, UI buttons
- **Done when**: tests for each (dialog required, no retry, allowed with live off for
  cancels); UI per spec; mock shows CANCELED/updated orders.

### P3-11 Live checks (user)
- **Depends on**: P3-01…P3-10
- **Steps**: prepare `docs/notes/phase3-live-checklist.md` from SAFETY.md §8; the user
  runs it on production with a prod build.
- **Done when**: the user confirms each step.

---

## Phase 4: Omni AI

### P4-01 Entitlements and consent
- **Files**: `src-tauri/src/commands/omni.rs` (entitlement commands), `src/features/omni/Consent.tsx`
- **Done when**: status check gates the dock; consent screen lists agreements and
  enables; settings opt-out works (against Prism examples).

### P4-02 Threads, send, response poller
- **Read**: PLAN.md §6.7, §11; IPC.md omni commands, `omni-response`
- **Files**: `src-tauri/src/omni/{mod.rs,poller.rs}`, `src-tauri/src/pollers/omni.rs`
- **Steps**: poll `GET /v1/omni-ai/responses/{id}` at 1 s, then 1.5×, cap 5 s; stop when
  status ∈ {succeeded, failed, canceled}; on `steered`/`merged` follow
  `continued_in_response_id`; on `failed` with `error.code == "execution_interrupted"`
  show "Omni was interrupted. Send your message again." Store parts per response in
  memory for `omni_action_to_drafts`.
- **Done when**: unit tests for each status path with FakeApi; events carry parts.

### P4-03 Structured actions
- **Read**: SAFETY.md §6
- **Files**: `src-tauri/src/omni/actions.rs`
- **Done when**: tests: NEW prefill → drafts with `source:'omni'`; MODIFY → replace
  target; CANCEL → order ids; nothing calls `safety::trading`.

### P4-04 Omni dock UI
- **Read**: UI_SPEC §5.8, canvas "Omni panel"
- **Files**: `src/features/omni/{OmniDock.tsx,MessageList.tsx,ActionCard.tsx,Composer.tsx}`
- **Done when**: Phase 4 "done when" from PLAN.md §9: "Buy 1 AAPL at 150 limit" (scripted
  in Prism examples or a mock override) pre-fills the ticket, and nothing submits without
  the native confirm.

---

## Phase 5: Screeners + alerts

### P5-01 Screener builder and run
- **Files**: `src-tauri/src/commands/screeners.rs`, `src/features/screener/{ScreenerPage.tsx,FilterRow.tsx}`
- **Done when**: filters generated from the catalog; run shows results; columns from
  response.

### P5-02 Saved screeners + send to watchlist
- **Done when**: save/load/update/delete; "Send to watchlist…" adds all result symbols
  (skip duplicates) to a chosen watchlist.

### P5-03 Alerts engine
- **Read**: DB_SCHEMA.md `alert_rules`, PLAN.md §6.9
- **Files**: `src-tauri/src/alerts.rs`, `src-tauri/src/commands/alerts.rs`, `src/features/alerts/*`
- **Steps**: on each `market-data`/`position-update`, evaluate enabled rules; `once`
  rules disable after firing; `every_time` rules fire again only after the condition was
  false at least once (hysteresis). Fire = OS notification via
  `tauri-plugin-notification` from Rust + `alert-fired` event + `mark_alert_fired`.
  Alert symbols are added to quote subscriptions (owner `"alerts"`).
- **Done when**: unit tests for each kind and the hysteresis; a price alert fires
  against the mock.

### P5-04 Tray mode
- **Done when**: with tray mode on, closing the window hides it to the tray (icon +
  "Show InvestPro" / "Quit" menu), quotes/portfolio pollers keep running for alerts.

---

## Phase 6: Research, shorting, options

### P6-01 Research views
- **Done when**: all tabs in UI_SPEC §5.6 Research render from the API (Prism examples).

### P6-02 News
- **Done when**: news list on instrument page and research; opens links in the system
  browser (`tauri-plugin-opener` or shell open: ask before adding a plugin).

### P6-03 Enable easy-to-borrow shorts
- **Depends on**: P3-03, P3-09
- **Steps**: set `SHORTS_ENABLED = true`; wire borrow rate (`get_borrow_rate`) and Rule
  201 (fresh snapshot) into `ValidationResult.short`; implement `ShortCallout` copy
  exactly per UI_SPEC §5.4.
- **Done when**: mock smoke step 5 (TESTING.md §6) passes; all §3 tests still pass.

### P6-04 Option exercise instructions
- **Read**: SAFETY.md §5 (instruction timeout), UI_SPEC §5.7, IPC.md instructions
- **Files**: `src-tauri/src/safety/instruction.rs`, `src-tauri/src/commands/instructions.rs`, `src/features/options/InstructionDialog.tsx`
- **Done when**: accepted, rejected (shown immediately and stored), and timeout paths
  tested against FakeApi and mock scenarios.

### P6-05 Expiry-day reminders
- **Done when**: at 09:00 ET (or app start after that) on an expiry date, one
  notification per held contract within 2 % of the money or ITM: "{OSI} expires today
  ({ITM|near the money}). Review instructions."; once per day per account (`kv`
  `last_expiry_reminder_date:{account_id}`, `expiry_reminded:{account_id}`; see
  DB_SCHEMA.md).

---

## Phase 7: Polish (ongoing)

- **P7-01** Updater (`tauri-plugin-updater`): ask the user for the update host before
  starting.
  **Done.** Host: this repo's GitHub Releases
  (`https://github.com/Maetek-Technologies/investpro/releases/latest/download/latest.json`, user
  decision). Prod build only (`prod` feature), Rust only: `check_for_update` /
  `install_update` (IPC.md § `commands/updates.rs`), Settings → Updates card (UI_SPEC
  §5.10), native "Install update" dialog (§6.3). Install guard: refuses while an order
  change or instruction is being sent, turns live trading off, never auto-installs
  (SAFETY.md §7). `.github/workflows/release.yml` builds macOS Apple Silicon + Windows x64
  on `v*` tags into a draft release with signed updater packages and `latest.json`;
  release steps in `docs/RELEASING.md`. Updater keypair generated by the user and both
  GitHub secrets set (2026-12-09, regenerated 2026-12-10); public key (minisign ID 17FADE51EB8D26F9) is in
  `src-tauri/tauri.conf.json`. A quiet check at startup was added in P8-04 (notice only,
  never installs).
- **P7-02** Code signing: macOS notarisation, Windows signing. Needs the user's
  certificates; write a checklist, don't attempt without them.
  **Deferred** (user decision for v0.1.0): builds are unsigned; RELEASING.md explains the
  Gatekeeper / SmartScreen warnings. Only the Tauri updater signature is in place.
- **P7-03** Onboarding: first-run tour of the safety model (live toggle, preview,
  confirm, kill switch).
- **P7-04** Error UX review: every `AppError.kind` has a user-facing message reviewed
  against UI_SPEC §6.2.
- **P7-05** Accessibility pass: keyboard-only run through every screen; contrast check.

---

## Phase 8: Plan completion

Closes the gaps found by the 2026-12-10 audit (original PLAN.md §6 / UI_SPEC vs the code).
User decisions (2026-12-10) are recorded per task. Every task that adds a screen or
command also adds its UI_SPEC section and IPC.md entry in the same change.

### P8-01 Markets screen (`/markets`)
- **User decision:** show all four: market status + hours, economic calendar,
  index/ETF quotes, top headlines.
- **Done when**: `/markets` replaces the placeholder with four panels:
  1. Market status + today's session/next session times (reuse `market-status` data).
  2. Economic calendar: new Rust command `get_economic_events` calling
     `GET /v1/calendars/economic-events` (read-only; next 7 days by default); IPC.md entry.
  3. Index/ETF quote tiles for a fixed list `SPY, QQQ, DIA, IWM` via the existing quote
     subscription (unsubscribe on leave).
  4. Top headlines: general market news via the existing news command (no symbol filter
     if the API allows; otherwise document what's used). Links open via the existing
     http(s)-only opener path.
  Loading/empty/error states per UI_SPEC; new UI_SPEC §5.11; UI_SPEC §4 route list fixed.
- **Done.** New command `get_economic_events` (`economic_calendar.rs`; US, today + 7 New
  York days); ETF tiles via `get_instrument` + quote owner "markets" (removed on leave);
  headlines are the existing `NewsList` with no instrument filter, links via
  `open_news_link`. Mock serves all four panels (`mock/markets.mjs`); UI_SPEC §5.11.

### P8-02 Options screen (`/options`)
- **User decision:** show all four: underlying search → chain, held option positions,
  instructions list, upcoming expiries.
- **Done when**: `/options` replaces the placeholder: underlying search that navigates to
  `/options/:underlyingId`; held option positions (OSI symbol monospace `white-space: pre`,
  expiry, strike, qty, P&L, the existing instruction button); the existing instructions
  list; expiries in the next 7 days flagged ITM/near (reuse the expiry-reminder logic in
  Rust — do not duplicate the moneyness rule in TS). New UI_SPEC §5.12; §4 routes fixed.
  No new order paths; instruction sends stay behind the existing gate.
- **Done.** New read-only command `get_option_positions` (service
  `expiry::option_positions`, reusing the reminder OSI parser and moneyness rule). Rows
  are OPTION-typed or OSI-symbol positions; an upcoming row Rust couldn't price is
  `unpriced` and shows "No price — check yourself" plus the price callout (UI_SPEC §5.12).

### P8-03 Settings completion
- **Done when** UI_SPEC §5.10 is fully built:
  - **Account** card: connected account, "Replace API key…" (existing flow; forces live
    trading off), "Disconnect" (native confirm, `forget_key`, live off, back to Connect).
  - **Trading** card: density, default order type, default TIF editable; the order ticket
    and DataTable actually read them.
  - **Polling** card: read-only intervals.
  - **About**: "Open logs folder" — implement `open_logs_folder` per IPC.md
    (Rust-chosen path only, via the already-approved opener plugin).
  - Remove "More settings arrive in a later phase."; update §5.10 "As built".
- **Done.** New commands `open_logs_folder` (implemented) and `get_poll_intervals`
  (Polling reads Rust's constants, `pollers/intervals.rs`); density via `DensityContext`
  in the shell; ticket defaults via `ticketDefaults` (Ticket.tsx). "Replace API key…" also
  turns live trading off before opening Connect, which gained "Keep the current key"
  while connected (UI_SPEC §5.1, §5.10).

### P8-04 Startup update check
- **User decision:** yes, notice only, never auto-install.
- **Done when**: prod build checks once at launch (silently ignores errors/offline);
  if newer, a small "Update available" notice in the status bar linking to Settings →
  Updates. Install stays manual behind the existing guard. Mock build: no check.
- **Done.** `updater::startup_check` (spawned from `setup`, prod only; skipped while the
  pubkey is the placeholder); new command `get_available_update` and event
  `update-available` (IPC.md); status-bar link "Update available" → `/settings#updates`,
  where the Updates card already shows the offer (UI_SPEC §4, §5.10).

### P8-05 Omni feedback
- **Done when**: each completed Omni assistant message has thumbs up/down (+ optional
  comment) calling `omni_feedback`; one submission per message, shows "Thanks for the
  feedback"; copy added to UI_SPEC §5.8.
- **Done.** `features/omni/Feedback.tsx` under each succeeded answer; `omni-response`
  gained `outputMessageId` (the feedback target); up → score 1, down → −1, blank comment
  omitted (IPC.md).

### P8-06 Portfolio exposure
- **Done when**: dashboard shows gross, net, long and short exposure (Decimal in Rust,
  strings to TS) with definitions in UI_SPEC §5.3; unit tests for the math incl. shorts
  and options (multiplier).
- **Done.** New command `compute_exposure` (`exposure.rs`, from positions' market value,
  which already includes the option multiplier; `short` positive, `net` = long − short);
  four dashboard tiles (`ExposureTiles.tsx`).

### P8-07 403 and offline banners
- **Done when**: UI_SPEC §6.2 403 and "Can't reach ClearStreet. Retrying…" banners are
  built and driven from session/poller state; §6.2 "As built" updated.
- **Done.** Both banners in `features/shell/Banners.tsx`, driven by `poller-health`'s new
  `errorKind` field; they clear on their own once a poll succeeds (UI_SPEC §6.2).

### P8-08 Doc fixes
- UI_SPEC §6.3 vs §5.7 instruction button label (code says "Review instruction…": make
  docs match code); PLAN §11 `/v1/clock` → market-hours only; PLAN §5 economic-events use;
  UI_SPEC §5.4 raw hex `#3A1D16`.
- **Done.** UI_SPEC §6.3 now says "Review instruction…"; §5.4 Sell background is
  `--loss-soft`; PLAN §11 `/v1/clock` → market hours only; PLAN §5 lists economic events
  for the Markets screen.

---

## Novice redesign (N-phases)

Approved 2026-12-10 (`NOVICE_REDESIGN.md`, decisions D-N1…D-N7; roadmap `PLAN.md` §9).
Contracts: `SAFETY.md` §9 (N-rules, C-rules and their named tests), `IPC.md` § Novice
redesign, `DB_SCHEMA.md` 0003–0008, `UI_SPEC.md` §10, `TESTING.md` §7. Every task: read
those sections first; build commands and events exactly as named; when a task finishes,
mark the matching IPC.md / DB_SCHEMA.md / UI_SPEC.md / SAFETY.md text "as built" (drop
"planned") in the same change. Open questions (OQ-1…OQ-12, `NOVICE_REDESIGN.md` §9.1)
use their recommended default unless the user has decided otherwise; say which you used.
N1–N3 use no AI. No task may call `api.anthropic.com` or place a live order (CLAUDE.md
rule 8; TESTING.md §7).

### Phase N1: Foundations

#### N1-01 Fix the option chain expiry picker
- **Depends on**: —
- **Read**: UI_SPEC §3, §5.6 "Expiry picker: fix target", §7 `Segmented`
- **Files**: `src/features/options/ChainPage.tsx` (the `overflow-x-auto` wrapper around
  `<Segmented ariaLabel="Expiry" …>`), `src/components/Segmented.tsx` only if a prop is
  needed (e.g. `nowrap` labels), `src/features/options/ChainPage.test.tsx`
- **Steps**: on `/options/:underlyingId` the expiry picker at the top is too short
  vertically and the date text is clipped (the 28 px `size="sm"` group sits in an
  `overflow-x-auto` box whose horizontal scrollbar is drawn over it). Make it a 40 px form
  control (`size="md"`), labels `white-space: nowrap`, wrapper `flex: none` with
  `padding-bottom: 8px` and `scrollbar-gutter: stable`.
- **Done when**: at 1280 × 800 and 1440 × 900, with 1 and with 20+ expiries (mock: add
  expiries with `/__mock/expiring-option … "expiry"`), every date label ("Jan 15, 2027") is
  fully visible, the group is 40 px tall, the scrollbar (Windows; macOS with "Show scroll
  bars: Always") doesn't overlap the buttons; keyboard selection and `aria-pressed`
  unchanged; a vitest asserts the picker uses `size="md"` and the wrapper classes; UI_SPEC
  §5.6 fix-target paragraph changed to "As built (N1-01)".

#### N1-02 Database: migration 0003
- **Depends on**: —
- **Read**: DB_SCHEMA § `0003_guided_foundations.sql`
- **Files**: `src-tauri/migrations/0003_guided_foundations.sql`, `src-tauri/src/db.rs`
- **Done when**: tables `investor_profile`, `plan_versions`, `daily_closes` exist;
  `audit_log` rebuilt with the new actions and every old row/id kept (test with rows
  inserted under version 2); `db.rs` functions for profile get/save, plan versions
  (save draft, accept = one transaction that supersedes the old one, list), daily closes
  (upsert where `previous_close` replaces `last_trade`, never the reverse — changed in the N1 integration, user default 2026-12-10; range read, prune 400 days), each with an
  in-memory test; `user_version` = 3.

#### N1-03 Mode state and N-8
- **Depends on**: N1-02
- **Read**: SAFETY §9.1, N-8; IPC `commands/mode.rs`; UI_SPEC §10.11
- **Files**: `src-tauri/src/mode.rs`, `src-tauri/src/commands/mode.rs`,
  `src-tauri/resources/pro_check.json`, `src-tauri/src/state.rs`, `lib.rs`,
  `capabilities/main.json`, `safety/` (token drop with reason `mode_changed`),
  `src/lib/ipc.ts`, `src/lib/types.ts`
- **Done when**: `mode_get`, `mode_set_pro`, `mode_set_guided`, `mode_set_money`,
  `mode_pro_check_questions`, `mode_pro_check_submit` work as in IPC.md; native dialogs use
  the exact UI_SPEC §10.11 copy; every change forces live trading off, drops preview
  tokens, audits `mode_change`, emits `mode-changed`; first run is guided + practice;
  every N-8 test in SAFETY §9.3 passes.

#### N1-04 Profile, plan and plan health (rules only)
- **Depends on**: N1-02
- **Read**: SAFETY §9.1 (bounds); IPC `commands/profile.rs`, `commands/plan.rs`,
  `PlanHealth`, event `plan-health`; UI_SPEC §10.2 (template table), §10.3 (reasons)
- **Files**: `src-tauri/src/guided/plan.rs`, `src-tauri/src/guided/health.rs`,
  `src-tauri/src/commands/profile.rs`, `src-tauri/src/commands/plan.rs`,
  `src-tauri/resources/risk_questions.json`, `pollers/portfolio.rs` (emit `plan-health`
  on change), `src/lib/ipc.ts`
- **Done when**: all `profile_*` / `plan_*` commands exist; bounds enforced in Rust with
  `details` keys; `plan_template` follows the UI_SPEC table; `plan_health` covers every
  `PlanHealthReason.kind` that has data (unit test per kind, Decimal maths, core funds
  from the broad-fund list); `plan-health` is emitted only on change.

#### N1-05 Static content: glossary and broad-fund list
- **Depends on**: —
- **Read**: UI_SPEC §10.16; IPC `learn_glossary`, `guided_broad_funds`; NOVICE_REDESIGN
  §8 (no fund data in the API), OQ-4
- **Files**: `src-tauri/resources/glossary.json`, `src-tauri/resources/broad_funds.json`
  (draft list for the user to review), `src-tauri/src/learn.rs`,
  `src-tauri/src/commands/learn.rs`, `src-tauri/src/commands/guided.rs` (broad funds only),
  `src/components/Term.tsx`
- **Done when**: the 25 first-set terms load; `Term` shows the definition on hover and
  focus, Esc closes, screen readers get it; the broad-fund list resolves instrument ids
  (unknown symbols listed in the log, not an error); the user has reviewed both files
  (say so in the report, or list them as awaiting review).

#### N1-06 Daily closes recorder
- **Depends on**: N1-02
- **Read**: NOVICE_REDESIGN §8 (snapshot, not the deprecated `daily-summary`); DB_SCHEMA
  0003 recorder notes; IPC `get_daily_closes`
- **Files**: `src-tauri/src/history.rs`, `src-tauri/src/commands/history.rs`
- **Done when**: after 16:15 ET (or at the next start) one chunked snapshot read records
  `last_trade.price` per instrument for `ohlv_date` and back-fills the previous day from
  `previous_close`; holidays skipped via market hours; tests with FakeClock across DST and
  a holiday; read-only (no `send_json`).

#### N1-07 Guided shell, navigation and Settings → Mode
- **Depends on**: N1-03
- **Read**: UI_SPEC §10.1 (mode chip, REAL MONEY chip), §10.3 (nav, routes), §10.11
- **Files**: `src/features/shell/*`, `src/App.tsx` (routes), `src/features/settings/ModeCard.tsx`,
  `src/features/settings/ProCheck.tsx`, `src/lib/keyboard.ts`
- **Done when**: Guided nav and routes as specified (Pro routes redirect to `/today` and
  vice versa); `mode-changed` swaps navigation; ⌘1…⌘7 follow the Guided order; Settings →
  Mode and the Pro check work against Rust; Pro mode looks and behaves exactly like 0.1.2
  (existing tests still pass unchanged).

#### N1-08 First run and the plan screen
- **Depends on**: N1-04, N1-07
- **Read**: UI_SPEC §10.2
- **Files**: `src/features/welcome/*`, `src/features/plan/*`
- **Done when**: `/welcome` runs the 4 steps with exact copy; "Skip for now" leads to
  Today with the "Finish your plan" card; `/plan` edits, saves drafts, accepts and lists
  versions; field errors from Rust land on their fields. Step 4 (practice or real) landed
  with N2-03 (`MoneyStep`), including the practice amount input (`paper_create_account`).

#### N1-09 Today screen (no AI)
- **Depends on**: N1-04, N1-05, N1-07
- **Read**: UI_SPEC §10.3
- **Files**: `src/features/today/*`
- **Done when**: health card, needs-attention list, plain-language holdings table and
  the plan card render from `plan_health` / positions with all four data states; reasons
  phrased exactly; the coach brief card shows the "Set up the coach" state only.
  **Phase N1 done when**: a new user sets a plan and sees plan health without any AI.

### Phase N2: Practice

#### N2-01 Read-only API and the paper ledger
- **Depends on**: N1-02
- **Read**: SAFETY N-9, C-3; TESTING §7.1 (`ReadOnlyApi`), §7.3; DB_SCHEMA 0004
- **Files**: `src-tauri/src/clearstreet/read_only.rs`, `src-tauri/migrations/0004_paper.sql`,
  `src-tauri/src/paper/{mod,ledger,fills}.rs`, `db.rs`
- **Done when**: `ReadOnlyApi` exists with only `get_json` + `screener_search`; paper
  ledger buys/sells/fills/reset in single transactions with Decimal; `paper/` imports only
  `ReadOnlyApi`; `n9_paper_never_references_trading_guard` and
  `n9_paper_cycle_makes_only_get_requests` pass.

#### N2-02 Paper commands and fill engine
- **Depends on**: N2-01, N1-03
- **Read**: IPC `commands/paper.rs`, `paper-update`; UI_SPEC §10.11 "Practice order",
  "Reset practice account"
- **Files**: `src-tauri/src/commands/paper.rs`, `src-tauri/src/paper/engine.rs`,
  `pollers/` (quote owner `"paper"` for resting orders), `lib.rs`, `capabilities/main.json`
- **Done when**: every `paper_*` command works as specified (separate token map from
  `submit_batch`, 60 s single use; V-rules applied; N-rules hook ready for N3); resting
  limits fill on a crossing quote poll; DAY orders expire 16:00 ET; `paper-update`
  emitted; `n9_paper_submit_raises_practice_dialog_without_live_trading` passes; TESTING
  §7.3 tests pass.

#### N2-03 Practice UI
- **Depends on**: N2-02, N1-08
- **Read**: UI_SPEC §10.1 (tokens, PRACTICE badge, frame), §10.7, §10.2 step 4
- **Files**: `src/styles/tokens.css` (+ `--practice*`), `src/styles/global.css` (`@theme`),
  `src/styles/contrast.test.ts`, `src/components/PracticeBadge.tsx`,
  `src/features/practice/*`, `src/features/welcome/*` (step 4)
- **Done when**: the badge and frame show everywhere money is `practice` (vitest); the live
  toggle is hidden in practice; `/practice` shows tiles, orders, fills, reset; contrast
  rows added and passing; mock smoke in TESTING §7.3 done (mock log: no order endpoints).
  **Phase N2 done when**: a full buy/sell cycle works in practice on live (mock) quotes
  with zero calls to order endpoints (tested).

### Phase N3: Guided trade and rules

#### N3-01 Guided rules (pure)
- **Depends on**: N1-04
- **Read**: SAFETY §9.1–§9.3
- **Files**: `src-tauri/src/guided/rules.rs`, `src-tauri/src/guided/mod.rs`
- **Done when**: `guided::rules::check(ctx, drafts)` implements N-1…N-7 with the exact
  reason codes and messages; every N-1…N-7 test named in SAFETY §9.3 exists and passes
  (pure inputs, FakeClock); PDT constants in one place (OQ-8).
- **Note (N2 safety review, L3/L5)**: for practice, the paper engine's `RuleContext`
  (`paper/engine.rs`) has no market-hours read yet. N-1's "MARKET only while the session
  is `regular`" needs a **fresh** market-hours read in `RuleContext` (market closed,
  early close, holidays); the same read should let practice DAY expiry follow early
  closes and holidays instead of a fixed 16:00 ET on weekdays. N-3 for practice (a BUY
  batch must fit the paper cash, no margin) must run at preview; today only the ledger
  refuses at the fill. Both are `TODO(N3-01/N3-02)` next to the `GuidedRules` hook.

#### N3-02 Wire the rules into the gate and practice
- **Depends on**: N3-01, N2-02
- **Read**: SAFETY N-5, N-6, N-1 (replace), N-4 (instructions); IPC "Changes to existing
  contracts"; UI_SPEC §10.11 "Go above your plan's limit?"
- **Files**: `src-tauri/src/safety/{preview,submit,replace,instruction}.rs`,
  `src-tauri/src/paper/engine.rs`, `src-tauri/src/types.rs` (`GuidedPreviewInfo`)
- **Done when**: in Guided mode `preview_batch` and `paper_preview` run the rules from
  fresh data; `PreviewResult.guided` carries `coolOffUntil` / `acknowledge` / warnings;
  `submit_batch` / `paper_submit` raise the acknowledgment dialog first and refuse before
  the cool-off; `preview_replace` and `submit_option_instruction` refuse in Guided; Pro mode
  is byte-for-byte unchanged (all existing S-tests pass untouched, plus
  `n1_pro_mode_unchanged_allows_stop_order`, `n4_pro_mode_instruction_unchanged`).
  For practice: add the fresh market-hours read to `RuleContext` (N-1 market closed /
  early close / holidays; DAY expiry) and the N-3 paper-cash check for BUYs at preview
  (see the N3-01 note; `TODO(N3-01/N3-02)` in `paper/engine.rs`).

#### N3-03 Guided order plan and pre-trade facts
- **Depends on**: N3-01
- **Read**: SAFETY §9.2 "Guided trade conversion", "Pre-trade facts"; IPC
  `guided_plan_order`, `GuidedOrderPlan`, `PretradeFact`
- **Files**: `src-tauri/src/guided/{convert,facts}.rs`, `src-tauri/src/commands/guided.rs`
- **Done when**: dollars → quantity and the protected limit follow the spec (Decimal,
  round down, tick); facts computed for every kind with tests named in SAFETY §9.3
  (conversion + facts); plans kept in memory 10 min; sends nothing.

#### N3-04 Journal
- **Depends on**: N3-02, N3-03
- **Read**: DB_SCHEMA 0005; IPC `commands/journal.rs`
- **Files**: `src-tauri/migrations/0005_journal.sql`, `db.rs`, `src-tauri/src/guided/journal.rs`,
  `src-tauri/src/commands/journal.rs`, `safety/submit.rs` and `paper/engine.rs` (write the
  entry after the dialog is confirmed, before the request)
- **Done when**: a Guided submit (real or practice) writes one trade entry linked to its
  client/paper ids; outcomes follow the submit result and reconciliation; `journal_update`
  can't change reason/facts/prices; tests for each.

#### N3-05 Guided trade and Journal screens
- **Depends on**: N3-02, N3-03, N3-04, N2-03
- **Read**: UI_SPEC §10.6, §10.8 (without the coach parts)
- **Files**: `src/features/trade/*`, `src/features/journal/*`
- **Done when**: the 6-step stepper works for buy and sell in practice and real (mock),
  with exact copy, blocks, gauge, cool-off countdown, acknowledgment, results; the coach
  check step shows Rust facts with "Coach unavailable. These checks still apply." until N5;
  Journal lists, filters, expands and saves reflections; keyboard-only run passes.

#### N3-06 Phase N3 checks
- **Depends on**: N3-05
- **Done when**: mock smoke: a Guided practice buy and a Guided real buy (mock) both reach
  their native dialogs and send exactly what was previewed; SELL beyond holdings, an
  option, an OTC symbol and a buy over the ceiling are blocked with the exact messages; the
  user does one tiny Guided real order by hand (limit far from the market, then cancel),
  as in SAFETY §8's live checks. **Phase N3 done when** every N-test passes.
- **As built**: the mock smoke is `src-tauri/src/testing/guided_mock_smoke.rs` (TESTING
  §7.3); the tiny real order is still the user's, by hand.

### Phase N4: Coach engine

#### N4-01 Anthropic client, fake and mock endpoint
- **Depends on**: —
- **Read**: SAFETY C-1, C-2, C-9; PLAN §3 (external services, price table); TESTING §7.1,
  §7.2
- **Files**: `src-tauri/src/coach/{mod,api,client,sse}.rs`, `src-tauri/src/config.rs`
  (fixed coach base URL per profile), `src-tauri/src/logging.rs` (`x-api-key`, `sk-ant-`),
  `src-tauri/src/testing/fake_anthropic.rs`, `mock/coach.mjs`, `mock/coach.test.mjs`,
  `mock/stateful.mjs` (route `/coach/*`), `mock/README.md`
- **Done when**: `AnthropicApi` with reqwest (no new crate, no reqwest feature change):
  headers, `fallbacks: "default"`, SSE from `Response::chunk()`, timeouts (60 s, stream
  idle 30 s, total 5 min), retry rule (≤ 2, before any byte); `stop_reason` handling; the
  C-1, C-2, C-9 tests pass; `node --test mock/` passes the coach scenarios.
- **As built**: SAFETY §9.4 "As built (N4-01)" and §9.5, TESTING §7.1, §7.2. The named tests
  that need later code are listed in SAFETY §9.5.

#### N4-02 Key, consent, settings and spend
- **Depends on**: N4-01
- **Read**: SAFETY C-1, C-10; IPC `coach_status` … `coach_usage`; DB_SCHEMA 0006; OQ-3, OQ-7
- **Files**: `src-tauri/migrations/0006_coach.sql`, `db.rs`, `src-tauri/src/keystore/*`
  (second keychain entry, Linux second file), `src-tauri/src/coach/{consent,spend,settings}.rs`,
  `src-tauri/src/commands/coach.rs`, `lib.rs`, `capabilities/main.json`
- **Done when**: key set/forget (native confirm), consent versioning, opt-out, settings
  (per-route model/effort, cap), usage rows and the meter work; cost is Decimal from
  `usage` incl. cache tokens and `usage.iterations`; the C-10 tests and C-1 storage tests
  pass.
- **As built**: SAFETY §9.4 "As built (N4-02)" and §9.5, IPC "As built (N4-02)", DB_SCHEMA
  `0006`. Also `coach/{gate,key}.rs`: N4-03 to N4-05 send only through `CoachGate::messages`
  / `messages_stream`. TypeScript types and `ipc.ts` wrappers are in; no screens.

#### N4-03 Tools, context, prompts and answer processing
- **Depends on**: N4-01, N2-01
- **Read**: SAFETY C-3…C-8; IPC coach tools allow-list, route table, `CoachAnswer`
- **Files**: `src-tauri/src/coach/{tools,context,prompts,answer,cache}.rs`,
  `src-tauri/resources/coach/prompts/*.md` (frozen system prompts, `PROMPT_VERSION`)
- **Done when**: the allow-listed tools run on `ReadOnlyApi`; the manual tool loop (≤ 6
  rounds); requests put tools + frozen system prompt first with `cache_control:
  {type:"ephemeral"}` and volatile data last; untrusted text wrapped/truncated; figure
  refs, citations, unverified spans and banned-phrase replacement post-processing; cache
  keyed as DB_SCHEMA says; C-3…C-8 tests pass.
- **As built**: SAFETY §9.4 "As built (N4-03)" and §9.5, IPC coach tools table, DB_SCHEMA
  `0006`, TESTING §7.1. Also `coach/run.rs` (`run`, the entry point for every route, and the
  `CoachSend` trait), `coach/{run,tools}_tests.rs`, `testing/fake_reads.rs`. The C-4 tests
  come with the proposals (N5) and the C-6 tests with the pre-trade review (N5). No
  commands or screens.

#### N4-04 Coach UI: consent, settings, dock, renderer
- **Depends on**: N4-02, N4-03
- **Read**: UI_SPEC §10.1 (coach tokens), §10.9, §10.10, §10.12, §10.13
- **Files**: `src/styles/tokens.css` (+ `--coach*`), `contrast.test.ts`,
  `src/components/RichText.tsx`, `src/features/coach/*`, `src/features/settings/CoachCard.tsx`
- **Done when**: consent screen and key entry with exact copy; Settings → Coach; the dock
  with `coach_ask` streaming, Stop, citations, thumbs, spend meter, disclaimer; Omni tab when
  entitled; `RichText` tests (TESTING §7.6) pass; no Markdown library added.
- **As built, Rust half**: IPC "As built (N4-04, N4-05)", SAFETY §9.4 and §9.5, DB_SCHEMA
  `0006`, TESTING §7.1. `coach/{chat,service}.rs`, `coach/routes/ask.rs`; no migration.

#### N4-05 Explain term and the company card
- **Depends on**: N4-04, N1-05
- **Read**: IPC `coach_explain_term`, `coach_company_summary`; UI_SPEC §10.5, §10.16
- **Files**: `src-tauri/src/coach/routes/{explain_term,company_summary}.rs`,
  `src/features/market/guided/*`, `src/components/Term.tsx`
- **Done when**: "Ask the coach about this" and the "In plain English" / "How it fits your
  plan" cards work on the mock with citations and figures, cached as specified, and fall
  back to non-AI content with the coach off. **Phase N4 done when** the coach answers
  grounded questions with citations and the registry test proves there's no write path.
- **As built, Rust half**: the same sections, and `guided_instrument_fit` (added 2026-12-10)
  in `commands/guided.rs`, IPC "As built (N4-05)". `PROMPT_VERSION` is now "2": the
  `company_summary` prompt asks for the five sections of UI_SPEC §10.5.

### Phase N5: Coach everywhere

#### N5-01 Pre-trade review and the golden set
- **Depends on**: N4-03, N3-03
- **Read**: IPC `coach_pretrade_review`; TESTING §7.4
- **Files**: `src-tauri/src/coach/routes/pretrade.rs`, `src-tauri/tests/fixtures/coach_eval/*.json`
  (40), `src-tauri/tests/coach_eval.rs` (or a `#[cfg(test)]` module), `src/features/trade/CoachCheck.tsx`
- **Done when**: step 5 shows Rust facts plus the coach note; all 40 scenarios pass in
  `cargo test` against the fake; a coach failure never blocks the trade flow.
- **As built, Rust half**: IPC "As built (N5-01, N5-02, N5-06 tagging)", SAFETY §9.4 and §9.5,
  TESTING §7.4 (with what the app can't produce). `PROMPT_VERSION` is "3".

#### N5-02 Daily brief
- **Depends on**: N4-04
- **Files**: `src-tauri/src/coach/routes/daily_brief.rs`, `src/features/today/BriefCard.tsx`
- **Done when**: on demand (OQ-9), streamed, cached per New York day, citations to news and
  events; Today card per UI_SPEC §10.3.
- **As built, Rust half**: IPC, as N5-01.

#### N5-03 Discover with natural-language search
- **Depends on**: N4-03
- **Read**: UI_SPEC §10.4; IPC `coach_nl_screener`
- **Files**: `src-tauri/src/coach/routes/nl_screener.rs`, `src/features/discover/*`
- **Done when**: starter ideas run pre-built screeners with "why these filters"; the NL
  search shows the chosen filters in plain words and runs only on "Run search"; results
  ranked by plan fit; invalid filters dropped and listed (run_screener validation).

#### N5-04 Natural-language alerts
- **Depends on**: N4-03
- **Files**: `src-tauri/src/coach/routes/nl_alert.rs`, `src/features/alerts/*` (prefill)
- **Done when**: "tell me if Apple drops below $180" becomes a `SUGGESTED ALERT` card whose
  rule passes `save_alert` validation and is saved only by the user.

#### N5-05 Rebalance assistant
- **Depends on**: N4-03, N3-02
- **Read**: SAFETY N-10, C-4; IPC `coach_rebalance`, `coach_proposal_to_drafts`
- **Files**: `src-tauri/src/coach/routes/rebalance.rs`, `src-tauri/src/coach/proposals.rs`,
  `src/features/holdings/*`
- **Done when**: a rebalance proposal → drafts (blocked ones "Not added") → one batch
  preview → one native confirm listing every order; ≤ 50 orders; the C-4 and N-10 tests
  pass.

#### N5-06 Coach plan draft and chat suggestions
- **Depends on**: N4-04, N1-08
- **Files**: `src-tauri/src/coach/routes/plan_draft.rs`, `src/features/welcome/*`,
  `src/features/coach/Suggestions.tsx`
- **Done when**: first run step 3 uses the coach draft when enabled (template otherwise);
  per-screen suggested questions as UI_SPEC §10.9; trade-reason tagging stored on the
  journal entry. **Phase N5 done when** the golden set passes on the fake and a rebalance
  goes proposal → batch preview → one native confirm.
- **As built, tagging only**: `coach/routes/reason_tag.rs`, `commands/coach.rs` `tag_reasons`,
  migration `0007`; IPC, SAFETY §9.4, DB_SCHEMA.

### Phase N6: Learn and review

#### N6-01 Lessons
- **Depends on**: N1-05
- **Read**: UI_SPEC §10.15; D-N7; DB_SCHEMA 0008
- **Files**: `src-tauri/resources/lessons/*.md`, `src-tauri/migrations/0008_lessons.sql`,
  `db.rs`, `src-tauri/src/learn.rs`, `src/features/learn/*`
- **Done when**: the first 8 lessons are drafted (by the coach or the agent), pass the
  advice-language lint, and are **reviewed and approved by the user** before merge; Learn
  screens, quizzes, progress and lesson links work.
- **As built, Rust**: 8 lesson drafts (not yet approved by the user), `0008_lessons.sql`,
  `learn.rs` (own front-matter parser, grading), `commands/learn.rs` (`learn_lessons`,
  `learn_lesson`, `learn_mark_done`), glossary `lessonId` links, coach `get_lesson`; IPC,
  DB_SCHEMA, UI_SPEC §10.15 notes. The UI side is separate.

#### N6-02 Monthly review and thesis revisit
- **Depends on**: N4-04, N3-04
- **Files**: `src-tauri/src/coach/routes/{monthly_review,thesis_revisit}.rs`,
  `src/features/journal/*`
- **Done when**: finished months can be reviewed (streamed, cached); reviews describe
  habits, never grades (golden prompts in the manual eval); "Revisit why you bought it"
  appears after big moves or earnings.

#### N6-03 Graduation checklist and end-to-end run
- **Depends on**: N6-01, N3-05
- **Files**: `src-tauri/src/commands/learn.rs` (`learn_graduation`), `src/features/practice/*`
- **Done when**: the checklist reflects real progress; a new user can go first run →
  practice → first real trade (mock) guided end to end.
- **As built, Rust**: `learn_graduation` (`learn::graduation`, `db::graduation_facts`), with a
  test per item; IPC as-built note. The end-to-end run is not part of the Rust side.

#### N6-04 Manual eval and the pre-share review
- **Depends on**: N5-01, N6-01
- **Read**: TESTING §7.5; UI_SPEC §10.13, §10.14
- **Files**: `src-tauri/tests/coach_live_eval.rs` (feature `coach-live-eval`, ignored),
  `src-tauri/Cargo.toml` (the feature only, no new crate), `.gitignore`
  (`docs/notes/coach-eval/`), `src/lib/adviceLint.test.ts`, `docs/notes/pre-share-review.md`
- **Done when**: the live eval refuses to run without both env vars and is never in CI;
  the advice-language lint runs in `pnpm test`; the user has run the live eval and
  completed the UI_SPEC §10.14 checklist before any build is shared; OQ-1 decided from the
  eval results.
