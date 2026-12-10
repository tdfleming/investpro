# Changelog

All notable changes to InvestPro. Versions follow [Semantic Versioning](https://semver.org/);
the version in `package.json`, `src-tauri/tauri.conf.json` and `src-tauri/Cargo.toml` is
always the same (see `docs/RELEASING.md`).

## 0.1.2 (2026-12-10)

Completes the original plan (Phase 8).

### Added

- **Markets** screen: market hours (today and next trading day), SPY / QQQ / DIA / IWM
  quote tiles, the US economic calendar for the next 7 days, and top market headlines.
- **Options** screen: find an underlying to open its chain, your option positions, option
  instructions, and contracts expiring in the next 7 days flagged ITM / near the money
  (or "No price — check yourself" when the underlying couldn't be priced).
- **Settings**: Account card ("Replace API key…", "Disconnect"), Trading defaults (row
  density, default order type and time in force, used by new tickets and tables), Polling
  intervals (read-only), and "Open logs folder".
- One quiet update check at launch; "Update available" in the status bar. Installing is
  still manual.
- Omni: rate completed answers (Helpful / Not helpful, optional comment).
- Portfolio: long, short, gross and net exposure tiles.
- Banners for "access denied" (403) and "Can't reach ClearStreet. Retrying…".

### Fixed

- A saved default order type no longer replaces a prefilled or typed limit price.
- Disconnect turns live trading off before removing the key.

## 0.1.1 (2026-12-09)

### Fixed

- The app icon (Dock, taskbar, installers, tray) was still the default Tauri logo. It is
  now the InvestPro "IP" tile from the top bar. macOS uses a version with Apple's standard
  margin. The sources are in `src-tauri/icons/source/`.

## 0.1.0 (2026-12-09)

First release: a desktop trading client (Tauri v2, Rust core + React UI) for the
ClearStreet Trading API. macOS Apple Silicon and Windows x64 builds; not OS code-signed
yet.

### Phase 0: foundations

- Tauri v2 + React/TypeScript scaffold, tooling, design tokens and fonts.
- Build profiles (`mock` / `prod`) with a fixed ClearStreet base URL per build.
- `AppError` and logging that redacts the API key.
- ClearStreet HTTP client (no automatic resend of order changes) and API models.
- Local SQLite database, settings store, API key storage in the OS keychain (encrypted
  file fallback on Linux) and session handling.
- Locked-down window capabilities and CSP; stateful mock server with seed data.
- App shell, Connect / Unlock screens, number formatters; cross-platform CI.

### Phase 1: accounts and dashboard

- Poller hub, market clock poller and market status.
- Accounts / portfolio poller, dashboard, session banners and the shared component
  library.

### Phase 2: market data

- Quotes, instrument pages, option chain, watchlists and the isolated TradingView chart
  window.
- Follow-ups: exchange names, borrow rate, dashboard watchlist picker, quotes for visible
  chain rows only.

### Phase 3: orders

- Order ticket with validation, preview, native confirm and submit behind the live
  trading switch; one-time preview tokens.
- Reconciliation of unknown outcomes (never retried), order lists, replace and cancel,
  cancel all; safety review fixes.

### Phase 4: Omni AI

- Consent, threads, response poller, structured actions (into order drafts only) and the
  Omni dock.

### Phase 5: screeners, alerts, tray

- Screeners and saved screeners (to watchlists).
- Client-side alerts engine with desktop notifications.
- Tray mode (hiding to the tray turns live trading off).

### Phase 6: research and options

- Research and news; easy-to-borrow short selling (hard-to-borrow blocked).
- Option exercise instructions behind a native confirm; expiry-day reminders.

### Phase 7: polish

- First-run safety tour (P7-03) and a reviewed user-facing message for every error kind
  (P7-04).
- In-app updates from GitHub Releases (P7-01): Settings → Updates, manual check only;
  installing asks first, turns live trading off and waits until no order change is being
  sent. Release workflow producing signed updater packages in a draft release.
- Accessibility pass (P7-05): WCAG AA contrast test for the colour tokens, side-nav
  ⌘1–⌘8 and instrument-page B/S shortcuts, tighter dialog focus handling, Esc and focus
  return for in-place forms, global reduced-motion rule.
