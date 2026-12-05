# P2-01 Chart window spike

Date: 2026-12-05. OS: macOS (Darwin 27.2), Tauri 2.12.7 / wry 0.57.3, mock build,
`tauri dev`.

## Result

**Option A, served from Rust.** The chart window loads our own page from a custom URI
scheme with its own CSP. The TradingView Advanced Chart for `NASDAQ:AAPL` renders, and
every IPC call from the window is rejected. The main window's CSP and capabilities are
unchanged.

## What was tried

1. **Option A as written (per-asset CSP in `tauri.conf.json`)** isn't possible.
   `app.security.csp` is app-wide. The only related knobs are `devCsp` and
   `dangerousDisableAssetCspModification`, and both are also app-wide. (Desktop
   `tauri dev` loads pages straight from Vite anyway, so no Tauri CSP applies in dev.)
2. **Option A via a custom protocol** works. `chart.rs` registers the `chart` scheme
   (`Builder::register_uri_scheme_protocol`, no new dependency) and serves one page at
   `chart://localhost/?symbol=NASDAQ:AAPL` with this header:
   `default-src 'none'; script-src https://s3.tradingview.com; frame-src https://www.tradingview-widget.com https://s.tradingview.com; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'`.
   Tauri adds its CSP only to `tauri://` assets, so this header is the only policy on
   the page. The page has no script of its own. TradingView's
   `embed-widget-advanced-chart.js` reads its JSON config from the body of its own
   `<script src>` tag (the browser doesn't execute that body) and inserts an iframe on
   `https://www.tradingview-widget.com/embed-widget/advanced-chart/`. If that frame is
   blocked, the embed script falls back to `s.tradingview.com`, which is why both are
   in `frame-src`. No `connect-src` was needed.
3. **Option B** (TradingView's hosted page as `WebviewUrl::External`) wasn't needed. It
   would also lose our footer and our "No chart available" page.

## Evidence

- A temporary, debug-only hook (now removed) opened the chart window at startup and
  skipped the rest of setup, so there was no keychain access. After 12 s it used
  `WebviewWindow::eval` to run a probe in the page. The probe drew its results over the
  chart and wrote them into the URL fragment, which Rust then printed.
- Screenshot of the chart window (`screencapture -l <window id>`): title
  "Chart: AAPL"; the TradingView toolbar (1m/30m/1h/D, Indicators); "Apple Inc · 1D ·
  Cboe One · Closed · 15 min delayed", O 349.76 H 350.92 L 344.27 C 345.87; daily
  candles May–Dec with volume; the TradingView logo; our footer "Chart data:
  TradingView. May differ from ClearStreet prices."
- Probe output from the screenshot and the Rust log:
  - `typeof window.__TAURI_INTERNALS__` = `"object"`: Tauri injects its globals into
    every main frame, and it treats a registered custom scheme as a *local* origin.
  - iframe: `https://www.tradingview-widget.com/embed-widget/advanced-chart/?locale=en…`
  - Every call was rejected:
    - `get_build_info` → `get_build_info not allowed on window "chart", webview "chart", URL: local … allowed on: [windows: "main", URL: local] … capability: main, permission: allow-get-build-info`
    - `get_session_state` and `list_accounts` → the same rejection.
    - `plugin:app|version` → `app.version not allowed on window "chart"…`
    - `plugin:event|listen` → `event.listen not allowed on window "chart"…`
    - `plugin:dialog|message` → `dialog.message not allowed…`
    - `plugin:store|load` → `store.load not allowed…`
- Why this holds (read in tauri 2.12.7 `webview/mod.rs`): the app has an ACL manifest
  (`build.rs`), so every command needs a matching permission for the calling
  window/webview/origin. `capabilities/chart.json` grants none, and no other capability
  lists `chart`. The only command exempt from the ACL is
  `plugin:__TAURI_CHANNEL__|fetch`, and it only returns channel data queued for the
  same webview label, so it's harmless. Tauri's init scripts are
  `for_main_frame_only`, so the TradingView iframe gets no `__TAURI_INTERNALS__`.

So the "`__TAURI_INTERNALS__` is undefined" check isn't met, but "invoke fails" is,
for app commands, core and every plugin.

## What was kept (for P2-06)

- `src-tauri/src/chart.rs`:
  - `SCHEME`, `WINDOW_LABEL`, `CSP`.
  - `page_url(tv_symbol, interval)`: builds the scheme URL for each platform.
  - `render_page`: validates the symbol (`[A-Z]{1,16}:[A-Z0-9.-]{1,20}`) and the
    interval (fixed list). An invalid symbol gets "No chart available for {TICKER}.",
    HTML-escaped. Styles come from `src/styles/tokens.css` via `include_str!`.
  - `respond`: serves only `/`. It sets the CSP, `nosniff`, `no-referrer` and
    `no-store` headers.
  - `navigation_allowed`: allows only the chart page, the two TradingView frame origins
    and `about:blank`. On macOS wry applies this to sub-frames too.
  - `build_window`: label `chart`, title "Chart: {TICKER}", the navigation allow-list,
    `on_new_window` → Deny.
  - Unit tests for all of the above.
- `lib.rs` registers the protocol. Nothing opens the window yet.

## Notes for P2-06

- Add `open_chart_window` in `commands/app.rs` (plus `build.rs`, `main.json` and
  `generate_handler!`). It maps the exchange to a TradingView prefix, then calls
  `chart::build_window`. If the window already exists, call `navigate(page_url(..))`
  and `set_title` instead.
- An unknown exchange should still open the window, on a URL whose symbol fails
  validation (e.g. just the ticker): the page then shows "No chart available for
  {TICKER}." P2-06 can also make this an explicit query parameter.
- Don't try to `emit` the symbol to the chart window. It can't `listen`, so events never
  reach it. That's intended.
- Windows: the scheme URL is `http://chart.localhost/` (handled in `page_url`). This
  wasn't tested on Windows or Linux.
- Links inside the widget (the TradingView logo, "open in TradingView") do nothing:
  navigation is blocked and new windows are denied. Opening them in the system browser
  would need the opener plugin, which isn't in PLAN §3.
- Attribution comes from our footer plus TradingView's in-chart logo. Check
  TradingView's widget terms if a visible "by TradingView" link is required.
- Don't widen `chart.json`, and don't add a capability with `"windows": ["*"]`.
  `capability_tests::chart_window_gets_nothing` and
  `chart::tests::window_label_is_the_one_with_no_capabilities` guard this.

## How it was run

- Port 1420 was already in use by another project's Vite server (`roost`), and it was
  left alone. The spike ran on 1440 via
  `pnpm tauri dev --config '{"build":{"devUrl":"http://localhost:1440","beforeDevCommand":"pnpm dev --port 1440"}}'`.
- The first run reached `session.init()`, which raised the macOS keychain prompt and
  blocked setup. Nothing was typed into it. The second run skipped setup in spike mode.
