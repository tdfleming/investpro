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
  (`https://github.com/tdfleming/investpro/releases/latest/download/latest.json`, user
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
