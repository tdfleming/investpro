# InvestPro: UI spec

The visual reference is the Claude Design canvas:
https://claude.ai/artifact/Vg9sMB93gjBft5HWiocAV1 (boards: Foundations, Dashboard, Orders,
Native dialogs, Omni panel, Connect and key states). This file turns it into exact values
so you can build without opening the canvas. Where the canvas and this file differ, this
file wins.

All tickers and numbers on the canvas are sample data.

---

## 1. Design tokens

Create `src/styles/tokens.css` with exactly these variables, and import it once in
`src/main.tsx`. The app is **dark only** in v1.

```css
:root {
  /* surfaces */
  --bg:        #0B0E13;  /* window background */
  --bg-side:   #0E1218;  /* side nav, right rail, Omni panel */
  --s1:        #12161D;  /* panels, cards, top bar, status bar */
  --s2:        #181D26;  /* secondary buttons, hover */
  --s3:        #202733;  /* selected row, active nav item, active segment */
  --row-alt:   #141921;  /* zebra rows */
  --line:      #2A3240;  /* borders */
  --line-soft: #1E2430;  /* row dividers */

  /* text */
  --text:      #E7EBF1;
  --text-2:    #C3CAD5;  /* secondary values */
  --muted:     #95A0B0;  /* labels, meta, column headers */

  /* accent */
  --accent:      #2F6BEA; /* primary button bg, logo tile */
  --accent-text: #7FB0FF; /* links, focus ring, accent text */
  --accent-soft: #14223A; /* NEW / info badge bg */
  --chart-line:  #5B9BFF;

  /* Omni dock (§5.8; added in P4-01) */
  --omni-bubble: #1B2A45;  /* user message bubble */
  --omni-card:   #111A2B;  /* structured action card bg (border --accent) */

  /* signals */
  --gain:       #3DD68C;
  --gain-soft:  #10261C;
  --loss:       #FF7B5C;
  --loss-text:  #FF9B82;  /* loss text on dark tinted bg */
  --loss-soft:  #2E1712;
  --loss-line:  #6B2C20;
  --live:       #F2B544;  /* live trading, shorts, unknown-outcome, stale */
  --live-text:  #F5D9A0;  /* body text inside live callouts */
  --live-soft:  #2E2410;
  --live-line:  #5A4618;
  --danger:     #C93035;  /* Cancel all button ONLY */

  --focus: var(--accent-text);

  /* type */
  --font-ui:   "Inter Variable", "Inter", system-ui, -apple-system, "Segoe UI", sans-serif;
  --font-num:  "JetBrains Mono Variable", "JetBrains Mono", ui-monospace, "SF Mono", Menlo, monospace;

  /* radius */
  --r-sm: 6px;   /* inputs, buttons */
  --r-md: 10px;  /* cards, callouts */
  --r-lg: 14px;  /* dialogs, large cards */
  --r-pill: 999px;
}
```

Novice redesign tokens, defined in §10.1: `--practice*` (as built, N2-03: in `tokens.css`
and the `@theme`, `bg-practice-soft` / `text-practice` / `border-practice-line` …) and
`--coach*` (as built, N4-04: the same way, `bg-coach-soft` / `text-coach` /
`border-coach-line` …).

Fonts: bundled from the `@fontsource-variable/inter` and `@fontsource-variable/jetbrains-mono`
packages (variable fonts, all weights), imported once in `src/main.tsx`. Vite copies the woff2
files into the app. Their family names are `"Inter Variable"` and `"JetBrains Mono Variable"`.
**Do not load Google Fonts at runtime**: the main window's CSP blocks remote resources.

Tailwind (v4, configured in CSS): in `src/styles/global.css` use an `@theme` block to map colours to the variables
(`--color-bg: var(--bg); --color-s1: var(--s1); … --color-gain: var(--gain);`), map
`--font-ui`/`--font-num` and `--radius-sm/md/lg/pill`, and clear the defaults with `--color-*: initial;`. Don't use Tailwind's
default palette anywhere (`bg-blue-500` etc. is a review failure).

### Colour rules
- Blue (`--accent`) is for the one primary action per view, links and focus.
- Amber (`--live*`) is only for: live trading on, an order that opens a short, unknown
  order outcome, stale data, key expiring soon.
- Red `--danger` is only the **Cancel all** button. Errors use `--loss*`.
- Violet (`--practice*`, §10.1) only means **practice money**; teal (`--coach*`, §10.1)
  only marks **coach** content. Neither is used for gain/loss, live trading or errors.
- Gain/loss is never colour alone: always a sign (`+`/`−`, use U+2212 minus) and, in
  tables and tiles, an arrow (▲/▼ or the triangle icons).
- Text contrast is at least 4.5:1 against its background. Use `--muted` (not darker) for
  small grey text.
- `src/styles/contrast.test.ts` checks every text/background pairing the components use
  (WCAG AA: 4.5:1 text, 3:1 focus ring, status dots and icons) straight from `tokens.css`.
  Add a row there when you introduce a new pairing. All pass with the values above (lowest:
  white on `--accent` 4.76:1, `--muted` on `--s3` 5.67:1). Known exception, not fixed (it
  would change the look): input borders (`--line` on `--bg`/`--s1`, ~1.5:1) are below the
  3:1 non-text minimum; inputs are also set apart by fill and always have a visible label.

---

## 2. Typography

| Role | Font | Size / weight | Use |
|---|---|---|---|
| Display | UI | 28 / 700, tracking −0.01em | Large page values (rarely) |
| Page title | UI | 22 / 700 | "Portfolio", "Orders" |
| Section title | UI | 15 / 600 | Card headers |
| Body | UI | 14 / 400 | Text, inputs |
| Small | UI | 13 / 400–500 | Table text, buttons in tables |
| Label | UI | 12 / 600 | Form labels (`--muted`) |
| Column header | UI | 11 / 600, caps, tracking 0.06em | Table headers (`--muted`) |
| Figure L | Num | 22–24 / 600 | Tile values |
| Figure | Num | 13 / 400–500 | Every price, quantity, money, %, time, ID |

Every number uses `--font-num` with `font-variant-numeric: tabular-nums`. Numeric table
columns are right-aligned.

### Number formatting (`src/lib/format.ts`)

Implement these pure functions with tests. Inputs are API strings; never convert to
`number`.

| Function | Input → Output |
|---|---|
| `fmtMoney("148203.17")` | `$148,203.17` |
| `fmtMoney("-3564.8")` | `−$3,564.80` |
| `fmtSignedMoney("1204.55")` | `+$1,204.55` (adds `+`; negative uses `−`) |
| `fmtPrice("212.4800")` | `212.48` (min 2 decimals; keep up to 4 if non-zero, e.g. `0.0525`) |
| `fmtQty("120")` / `fmtQty("0.5")` | `120` / `0.5` (no trailing zeros; thousands commas) |
| `fmtPct("0.0065")` | `+0.65%` (API ratios ×100; sign always) — check each field: if the API already gives a percent, use `fmtPctRaw` |
| `fmtTime(iso)` | `10:42:17` local time |
| `fmtAgo(iso, now)` | `2s ago`, `41s`, `3m`, `1h` |
| `fmtAccount(id)` | `••••9816` (last 4) |
| `fmtClientId("ip-0193…")` | `ip-0193…a7f2` (first 7 + `…` + last 4) |

Use a decimal-string helper (e.g. `big.js` is **not** in the stack; write a small
string-based formatter, or ask before adding a library).

---

## 3. Spacing, sizes, density

- 4 px grid. Common gaps: 4, 8, 12, 16, 20, 24, 32.
- Minimum window: **1280 × 800**. Default: 1440 × 900.
- Top bar height 52 px (10 px padding + 32 px controls). Status bar 28 px.
- Side nav 200–220 px. Right rail 300–340 px. Order ticket panel 360–420 px.
- Table rows: 36 px (compact, default) or 44 px when the row has action buttons.
- Buttons: 40 px (forms), 44 px (primary action in a panel/dialog), 32 px (top bar,
  in-table). Inputs 40 px (44 in Connect/Unlock).
- Focus: `outline: 2px solid var(--focus); outline-offset: 2px` on every focusable.

---

## 4. Main window layout

```
┌ Top bar ─────────────────────────────────────────────────────────────────────┐
│ [logo] [Account ▾] [ Search ⌘K ……… ] ● Market open  [LIVE OFF] [Cancel all (n)] [✦] │
├──────────┬───────────────────────────────────────────────┬───────────────────┤
│ Side nav │  Content area (route)                         │ Right rail        │
│          │                                               │ (Dashboard only)  │
├──────────┴───────────────────────────────────────────────┴───────────────────┤
│ Status bar: ● Connected · host | Quotes 2s ago | Portfolio 6s | Orders 1s | Key expires in N days │
└──────────────────────────────────────────────────────────────────────────────┘
```

- **Logo**: 26 px rounded tile (`--accent`, radius 8/32 of size) with a white "IP"
  monogram, then the wordmark "Invest" (`--text`) + "Pro" (`--accent-text`), Inter 800
  17 px, tracking −0.02em. The SVG is in the canvas's Main board; copy it to
  `src/assets/logo.svg`. App icons (all OSes) are generated from the same tile at
  1024 px: `src-tauri/icons/source/icon.svg` (full bleed: Windows, Linux, tray) and
  `icon-macos.svg` (824 px tile with a 100 px margin, for `icon.icns`). To regenerate,
  run `pnpm tauri icon` on each source into a temporary folder. Copy the PNGs and
  `icon.ico` from the first and `icon.icns` from the second into `src-tauri/icons/`.
- **Account picker**: `<select>`; hidden when there's only one account. Label "Account"
  (visually hidden). Option text `Margin · ••••9816` (type from balances `margin_type`:
  `NONE` → "Cash", otherwise "Margin").
- **Search**: opens a results popover; ⌘K / Ctrl+K focuses it. Enter on a result opens
  the instrument page.
- **Market status**: dot + text. Open: `--gain` dot, "Market open · closes 16:00 ET".
  Closed: `--muted` hollow dot, "Market closed · opens Mon 09:30 ET". Pre/after hours:
  `--live` dot, "Pre-market" / "After hours".
- **Live trading toggle**: see §6.1.
- **Cancel all (n)**: `--danger` button, white text, n = open orders count. Disabled
  (40% opacity, `aria-disabled`) when n = 0. Click → `cancel_all_orders` (native dialog
  is raised by Rust).
- **Omni ✦**: icon button, `aria-label="Open Omni AI"`, toggles the Omni dock (§5.8).
- **Side nav** items in order: Portfolio, Orders, Markets, Watchlists, Screeners, Options,
  Research, Alerts, then a divider and Settings. Active item: `--s3` bg, `--text`, 600.
- **Status bar**: connection dot (`--gain` connected, `--live` degraded/backing off,
  `--loss` disconnected/401), host name, per-poller "last updated", key expiry. When a
  poller is older than 3× its interval, its text turns `--live` and reads "Quotes stale
  · 41s".
  **As built (P8-04)**: when an update is available (prod build; the quiet launch check or
  a manual check found a newer version), a small link "Update available" (12 px,
  `--accent-text`, 500) sits at the right, before the key expiry; `aria-label`
  "Update available: InvestPro {version}. Open Settings, Updates." It goes to
  `/settings#updates` (§5.10). It never installs anything. Mock build: never shown.

Guided mode (novice redesign, planned) has its own navigation and routes: §10.3. The
list below is Pro mode (today's app).

Routes: `/portfolio` (default), `/orders`, `/markets` (§5.11), `/instrument/:id`,
`/watchlists`, `/watchlists/:id`, `/screeners`, `/screeners/:id`, `/options` (§5.12),
`/options/:underlyingId`, `/research`, `/research/:id`, `/alerts`, `/settings`, `/connect`,
`/connect/passphrase`, `/unlock`. `/research` (no id) shows the Research search. Unknown
paths redirect to `/portfolio`.

---

## 5. Screens

For each screen: what it shows, data source (`IPC.md` command or event), and states.
**Every data view must implement four states**: loading (skeleton rows/tiles in `--s2`,
no spinners over 300 ms without text), empty (one sentence + one action), error (message
+ request ID + "Retry"), stale (amber "last updated" in the status bar; data stays
visible).

### 5.1 Connect (`/connect`): canvas "Connect and key states"
- Shown when no key is stored. Card 480 px wide, centred.
- Title "Connect your ClearStreet account". Body: "Paste the API key from your
  ClearStreet dashboard. It's stored in your system keychain and never shown again or
  sent anywhere except ClearStreet."
- Password input labelled "API key". Under it, after paste, "Expires YYYY-MM-DD (read
  from the key)" if the JWT has `exp`.
- Primary button "Connect" → `connect_account`. On success go to `/portfolio`.
- Footer: build badge `MOCK BUILD` + host, or `PRODUCTION` + host; text "Set per build,
  not editable".
- Errors: 401 → "That key was rejected. Check it hasn't expired or been revoked."
  Network → "Couldn't reach ClearStreet. Check your connection and try again."
- **As built (P8-03)**: when opened while a key is connected (Settings → "Replace API
  key…", the key-expiry banner), a link-styled button "Keep the current key" under
  "Connect" goes back (to Settings when it came from there, else `/portfolio`) without
  pasting anything. Live trading stays off.

### 5.1b Choose a passphrase (Linux fallback only, after Connect)
- Shown when `connect_account` returns `needs_passphrase`. Title "Protect your key".
  Body: "No system keychain was found, so your key will be saved in an encrypted file.
  Choose a passphrase; you'll enter it each time InvestPro starts."
- Inputs "Passphrase" and "Confirm passphrase" (must match; at least 10 characters:
  "Use at least 10 characters."). Button "Save key" → `set_key_file_passphrase`.

### 5.2 Unlock (`/unlock`, Linux fallback only)
- Title "Unlock your key". Body: "No system keychain was found, so your key is in an
  encrypted file. This is weaker than a keychain; installing GNOME Keyring or KWallet is
  safer."
- Input "Passphrase". Wrong: red border, "Wrong passphrase. N tries left before a
  30-second wait." Locked: "Too many tries. Try again in 27 s." (live countdown, input
  disabled).
- Link "Forgot passphrase" → native dialog "Delete the encrypted key file? You'll need
  to paste your API key again." → deletes and goes to `/connect`.
- Button "Unlock" → `unlock_key_file`.

### 5.3 Portfolio (`/portfolio`): canvas "Dashboard"
- Header "Portfolio" + range segmented control 1D / 1W / 1M / YTD (affects history
  chart only).
- Four tiles (grid, min 200 px each):
  NET LIQUIDATION = `equity`; DAY P&L = `daily_pnl` (signed, coloured, arrow, sub-line
  "+0.82% today" = daily_pnl / sod equity); BUYING POWER = `buying_power` (sub-line
  "Reg T · 2× margin" from `margin_type` + `multiplier`); MARGIN USED (from
  `margin_details`; if absent show "—").
- Portfolio history: line chart of `eod_equity` per segment (inline SVG or a tiny chart
  helper; **no chart library**), `--chart-line` 2 px, fill `--accent` at 12%.
- Positions table columns: SYMBOL (+ kind: Stock/ETF/Call/Put in `--muted`), QTY
  (negative = short, coloured `--live`), AVG COST, LAST, MKT VALUE, DAY P&L, UNREALISED.
  Zebra rows. Row click → `/instrument/:id`. Option rows show the full OSI symbol.
- Right rail: chosen watchlist (6–10 rows: symbol, last, % change; with more than one
  watchlist a "Choose watchlist" select switches it, saved as `railWatchlistId` in
  settings; first watchlist by default or when the saved one is gone) and "Recent fills"
  (last 5 executions: side coloured, qty, symbol, price; meta line time · strategy ·
  client ID).
- Data: `get_balances`, `get_positions`, `get_portfolio_history`, events
  `position-update`, `market-data`, `order-update`.
- Empty positions: "No positions yet. Search for a symbol to place your first order."

**Exposure (P8-06).** A section "Exposure" (section title 15/600) under the four tiles,
before the history chart, with four more tiles in the same grid:
- GROSS EXPOSURE = long + short, sub-line "Long + short".
- NET EXPOSURE = long − short (negative when net short, shown `−$…`; neutral colour, it
  isn't a gain or loss), sub-line "Long − short".
- LONG EXPOSURE = sum of the market value of long positions, sub-line "Market value of long
  positions".
- SHORT EXPOSURE = sum of the absolute market value of short positions, shown as a positive
  amount, sub-line "Market value of short positions".

Definitions (Rust, `src-tauri/src/exposure.rs`, `rust_decimal`): each position counts with
`|market_value|`; it is short when its `quantity` is negative, long otherwise. ClearStreet's
`market_value` is already quantity × price × the contract multiplier for options (spec
example: 10 calls at 2.70 → "2700.00"), so options are counted at their full dollar value
and the multiplier is not applied twice. Positions with `instrument_type` CASH or quantity 0
are left out. An empty portfolio shows $0.00 in all four. Values are not delta-adjusted.
Data: `compute_exposure` on the loaded positions (recomputed on every `position-update`);
loading = four skeleton tiles; a compute error = `ErrorState` with "Retry"; when the
positions themselves fail, the section is hidden (the Positions card shows the error).

### 5.4 Orders (`/orders`): canvas "Orders"
Left: **Order ticket** panel. Right: **Batch preview** card, then **Order lists** card.

Order ticket fields, in order:
1. Symbol (search-as-you-type). Under it a quote strip from ClearStreet snapshot:
   `Bid 89.11 × 300   Ask 89.13 × 500   ClearStreet · 2s`.
2. Side: two-button segmented control Buy / Sell. Selected Buy: `--gain-soft` bg,
   `--gain` text. Selected Sell: `--loss-soft` bg, `--loss-text` (the `Segmented` `loss`
   tone; this replaced a raw `#3A1D16` from the canvas, P8-08).
3. Quantity (decimal string; integer only for options).
4. Order type: Limit (default), Market, Stop, Stop limit, Trailing stop, Trailing stop
   limit.
5. Conditional fields: Limit price (LIMIT, STOP_LIMIT), Stop price (STOP, STOP_LIMIT),
   Trailing offset + type PRICE/BPS (trailing types), Limit offset (TRAILING_STOP_LIMIT).
6. Time in force: Day (default), Good till cancel, Good till date (+ date/time picker →
   `expires_at` UTC), Immediate or cancel, Fill or kill, At open, At close.
7. Strategy: SOR (smart routing) (default), VWAP, TWAP, DMA. DMA shows a required
   "Destination" text field; VWAP/TWAP show optional start/end times. (The API takes the
   strategy as an object, e.g. `{"type":"DMA","destination":"XNAS"}`, not a string.) Options that are invalid
   for the chosen type/TIF are **disabled with a tooltip**, not hidden (rules in
   `SAFETY.md` §2).
8. Checkbox "Extended hours" (disabled for VWAP/TWAP/DMA).
9. Short callout (amber, only when the order opens a short), exact text:
   "**This opens a short of {N} shares.**" + when split: "You hold {H}, so this is split
   into two orders: `SELL {H} · CLOSE` and `SELL {N} · OPEN`." + "{Easy to borrow} ·
   borrow rate {r}% · {Rule 201 line}". Rule 201 line: `true` → "Rule 201 active: the
   short may be rejected at or below the bid."; `null` → "Rule 201 status unknown: the
   order may be rejected at or below the bid."; `false` → "Rule 201 not active."
   Blocked short (red callout, Preview disabled): "Can't short {SYM}: {reason}." Reasons:
   "it's hard to borrow (locates aren't supported)", "it isn't shortable", "short selling
   is prohibited for it", "this is a cash account".
   **As built (P6-03):** more reasons: "its shortability is unknown" (`unknown_shortability`)
   and "short selling is turned off in this build" (`shorts_disabled`, only if
   `SHORTS_ENABLED` is ever false again). Writing an option (an option SELL beyond what is
   held long, `option_writing`, user decision 2026-12-09) reads "Can't sell {OSI} to open:
   writing options isn't supported in InvestPro." In every blocked sentence the symbol is
   mono with `white-space: pre` (OSI padding kept). The borrow rate is Rust's percent string
   formatted like the instrument page's borrow line (`fmtPrice`: "0.3" → "0.30%",
   "3.7012" → "3.7012%"); with no rate the "· borrow rate {r}%" part is left out
   ("Easy to borrow · Rule 201 …"). Adding to an existing short uses the same "This opens a
   short of {N} shares." title (no split line, since nothing is closed).
10. Estimate block: "Estimated cost" (buy) / "Estimated proceeds" (sell), "Buying power
    after"; note "Assumes a full fill at the limit price. Not a guarantee of fill or
    final cost." (market orders: "…at the current price.")
11. Buttons: "Add to batch" (secondary), "Preview batch" (primary, 44 px). Note under:
    "Preview never sends. Submitting opens a system confirmation dialog."
- Header shows "Batch: {n} of 50".

Batch preview card: header "Batch preview · {r} ready, {x} rejected", buttons "Remove
rejected" (secondary) and "Submit {r} orders…" ("Submit 1 order…" when r = 1) (primary; disabled when live trading is
off, tooltip "Turn on live trading to submit"). Each row: badge READY (`--gain-soft`/
`--gain`) or REJECTED (`--loss-soft`/`--loss-text`), the order in mono
(`SELL 40 XLE LMT 89.40 DAY · CLOSE`), and the note (READY: "Proceeds $… · BP after $…";
REJECTED: `{error.type}: {description}`). Preview expires after 60 s: show "Preview
expired. Preview again." and disable Submit.

Order lists card: tabs "Open · n", "Fills today · n", "All orders". Open columns:
STATUS badge, ORDER, FILLED (`80 / 200`), TIF · STRATEGY, CLIENT ID, ACTIONS
("Replace", "Cancel"; see "Replace" / "Cancel" below). Footnote under the table when it
has UNKNOWN rows: "UNKNOWN means the submit timed out. The app looks the order up by its
client ID and never resubmits on its own; if it isn't found, you choose whether to send
it again."

UNKNOWN rows (SAFETY.md §5; rows in state `checking` or `not_found`, never
`pending_send`): badge "UNKNOWN · CHECKING" or "UNKNOWN · NOT FOUND" (amber). Actions
(secondary, small):
- "Check now" (every UNKNOWN row; "Checking…" while busy): one lookup by client ID (GET
  only). Note under the buttons: "Found at ClearStreet. It now appears with the open
  orders." or "Not found at ClearStreet yet."
- "Dismiss" (`not_found` only): removes the row; announces "Dismissed."
- "Send again…" (`not_found` only): builds a **fresh** preview of the stored draft with
  a **new** client ID and loads it into Batch preview. It sends nothing; note: "A new
  preview with a new client ID is in Batch preview. Nothing was sent: submit it to send."
  The user then submits it like any batch ("Submit 1 order…" → native dialog).
- Icon-free labels; `aria-label` adds the short client ID (e.g. "Check now ip-…").
  Errors show under the buttons in `--loss-text` with the request ID if any.

Status badge colours: NEW, PENDING_NEW, QUEUED, PENDING_TRIGGER, PARTIALLY_FILLED →
accent-soft/accent-text; FILLED → gain; REJECTED, EXPIRED, STOPPED, SUSPENDED → loss;
CANCELED, REPLACED, DONE_FOR_DAY, PENDING_CANCEL, PENDING_REPLACE, CALCULATED, OTHER →
`--s3`/`--text-2`; UNKNOWN → live. Badge text is the enum with `_` kept.

Replace (`ReplaceTicket.tsx`): the row's "Replace" swaps the order ticket for a
**Replace order** card (same column, 400 px), with a ghost "Close" button (aria-label
"Close replace and return to the order ticket"). Contents, in order:
1. The order line in mono and its short client ID.
2. If the order is no longer in the open list: loss callout "This order is no longer
   open. Nothing can be replaced." and every button disabled.
3. Fields, pre-filled from the order, only those its type uses: "Quantity" (hint "Whole
   contracts." for options), "Limit price" (LIMIT, STOP_LIMIT), "Stop price" (STOP,
   STOP_LIMIT), "Trailing offset" + PRICE/BPS segmented control (trailing types), "Limit
   offset" (TRAILING_STOP_LIMIT; may be negative). Field errors from Rust show under the
   fields; with nothing changed: "Change at least one field." Any edit discards the
   preview.
4. Error callout (loss; amber for `outcome_unknown`) with the request ID if any. A
   `blocked` preview refusal shows its message here, e.g. raising a SELL beyond what is
   held: "This replace would sell more than you hold. Cancel it and place a new order
   instead." (SAFETY.md §5).
5. After "Preview replace": a `--s2` box with "Before" and the current order line, then
   "After" and the changed line (mono, `white-space: pre`). The token lasts 60 s; then
   "Preview expired. Preview again." (live colour) and "Replace order…" is disabled.
6. Buttons: before a preview "Preview replace" (primary, 44 px); after it "Replace
   order…" (primary, 44 px; disabled when live trading is off, tooltip "Turn on live
   trading to submit", or when expired) and "Preview again" (secondary). Note under:
   "Preview never sends. Replacing opens a system confirmation dialog."
"Replace order…" hands Rust the token; Rust raises the native "Replace this order?"
dialog (§6.3) and sends one replace. Safe button: nothing happens, the preview stays
valid until it expires. Success: the card closes and announces "Replace sent: {after}.
Status {status}." A `blocked` refusal (nothing sent) marks the preview expired and shows
the message.

Replace is disabled (tooltip) for `PENDING_CANCEL` ("A cancel is pending for this
order"), `PENDING_REPLACE` ("A replace is already pending for this order") and order type
OTHER ("This order type can't be replaced here"); Rust refuses them too ("This order
can't be replaced (PENDING_REPLACE)."). **PENDING_REPLACE orders can still be
cancelled.**

Cancel (single): native dialog via `cancel_order` (allowed with live trading off).
Button reads "Cancelling…" while busy; disabled for `PENDING_CANCEL` (tooltip "A cancel
is pending for this order"). Success announces "Cancel requested for {order line}."
Refusals show under the buttons; the safe button shows nothing.

Cancel all (top bar, §4): "Cancel all (n)" with n = open orders; disabled with tooltip
"No open orders" when n = 0. If nothing is open when Rust checks, there is no dialog and
no request (`requested: 0`, announces "No open orders to cancel."). Success announces
"Cancel requested for {n} order(s). Watch the order list for the final status." Errors
show in a loss callout under the button with a "Dismiss" button.

### 5.5 Instrument page (`/instrument/:id`)
- Header: symbol (mono 22/600), name, exchange, badges (EASY TO BORROW / HARD TO BORROW /
  NOT SHORTABLE, MARGINABLE, FRACTIONABLE).
- Quote block: last (Figure L), change and %, bid/ask/size, volume, previous close,
  "ClearStreet · Ns ago".
- Buttons: "Buy", "Sell" (open the ticket pre-filled), "Add to watchlist", "Open chart"
  (opens the chart window, §5.9), "Option chain", "Research".
- Tabs below: Overview (fundamentals summary), News, Events.

  **As built (P6-01, P6-02)** — `src/features/research/InstrumentTabs.tsx`: a card under
  the buttons with tabs (`role="tablist"` "Instrument details"; ←/→/Home/End) Overview /
  News / Events, keyed by the instrument's UUID (also when the URL id is a ticker or OSI
  symbol). Overview = the first eight fundamentals figures (as the Research Fundamentals
  tab, no description) + link "All research: statements, analysts, transcripts" →
  `/research/:id`. News and Events are the same components as the Research tabs.

### 5.6 Watchlists, Screeners, Options chain, Research, Alerts
Not drawn on the canvas; build them from the same components:
- **Watchlists**: left list of watchlists (create / delete; the API has no rename), right table: SYMBOL,
  LAST, CHG, CHG %, BID, ASK, VOLUME; row actions "Trade", "Remove". "Add symbol" search.
- **Screeners**: filter builder generated from `/screener/catalog` (one row per filter:
  field select → operator select → value input; "Add filter"), "Run", results table with
  columns from the response, "Save screener", "Send to watchlist…".

  **As built (P5-01, P5-02)** — `src/features/screener/`:
  - Layout like Watchlists: left card "Saved screeners" ("New screener" link, then one link
    per saved screener → `/screeners/:id`; empty: "No saved screeners yet. Build one and
    press Save screener."), right: the builder card, then "Results".
  - Filter row (`FilterRow.tsx`, a `<fieldset>` "Filter n"): Field select (catalog display
    names, description as hint) → Period select only when the field's kind offers a choice
    (e.g. "1 day / 1 week", "Quarterly / Trailing 12 months"; "Default (…)" when the kind has
    no current value) → Operator select (the catalog's `operators_by_value_type`, labelled
    Less than / At most / Greater than / At least / Equals / Between / Not between / One of /
    Matches pattern / Begins with / Ends with / Contains / Is empty / Is not empty, plus "Not
    applied" for an unenabled filter) → value input(s) by value type: `DECIMAL`/`INTEGER`
    text with numeric keyboard (mono), `DATE` date input, `ANALYST_RATING` select (Strong
    buy … Strong sell), `STRING` text; `BETWEEN` shows two inputs "… and …", `ONE_OF` a list
    with "Add value". "Ignore case" checkbox for string operators when the catalog offers
    `CASE_INSENSITIVE`. Variables from a saved screener / Omni (e.g. "today − 30 day") show
    read-only with "Edit". Remove: icon button "Remove filter n". Values are sent exactly as
    typed (strings; never trimmed or converted).
  - Errors under the row: "Choose a field.", "Enter a value.", "Enter a number.", "Enter a
    whole number.", "Enter a date (YYYY-MM-DD)." (checked on Run; Rust's `filters.<i>`
    messages land on the same row).
  - "Add filter", "Run" (primary; "Running…"). "Sorted by {Field}, ascending|descending"
    when a sort is set. Clicking a results header sorts by it (DESC first, then toggles)
    and re-runs.
  - Results: columns in response order (the `instrument_id` column hidden), header = the
    column's `name`. Cells: `CURR_USD` → `$` money, compact from a million ("$3.15T",
    "$45.00B"); `PERCENT` → `fmtPctRaw` ("+2.35%"); `INTEGER` → grouped ("4,321", compact
    from a million); `DECIMAL` → `fmtPrice`/compact; `ANALYST_RATING` → "Strong buy"; others
    as given; missing "—". Symbols mono, `white-space: pre`. Row click (Enter/Space) →
    `/instrument/:id`. Footer "Showing n of total" + "Load more" (next page; instruments
    already shown are dropped since results can shuffle).
  - States: before the first run "Add filters and press Run to see matching instruments.";
    empty "No instruments match these filters." + "Add filter"; error = ErrorState with
    Retry.
  - `/screeners/:id` loads the saved screener and runs it once. Card title = its name;
    actions "Save changes" (only when changed; "Unsaved changes" in `--live`), "Rename…",
    "Save as new…" (inline name form), "Delete screener" (Rust raises the native confirm).
    A new screener has "Save screener" (inline form "Screener name" → Save; then opens
    `/screeners/:id`). Missing id: "That saved screener wasn't found. It may have been
    deleted." + "New screener".
  - Omni OPEN_SCREENER: info callout "Loaded from Omni. Review the filters, then press Run."
    — filters loaded, never run. Parts the builder can't show (unknown field, operator not
    offered, unoffered period, wrong value count, number literal, unknown option key, bad
    sort/column) are dropped and listed in an amber callout "Some parts couldn't be loaded
    and were left out:". Saved screeners use the same loader.
  - "Send to watchlist…" (results header, toggles an inline panel): Watchlist select →
    "Add n symbols" ("Adding i of n…") → summary callout "Added a symbols to {name}. Skipped
    s already in it. Couldn't add f." with a list of failures. Adds by instrument UUID, one
    at a time via `get_watchlist` + `add_watchlist_item`; symbols already in the watchlist
    (or duplicated in the results, or answered 409) are skipped; a network/401/429 error
    stops and reports "n not tried.". With more pages: "Only the n loaded results are added
    (of total). Use Load more to include the rest." No watchlists: "No watchlists yet.
    Create one on the Watchlists page first."
- **Options chain**: expiry tabs, strikes down the middle, calls left / puts right,
  columns BID, ASK, LAST, IV, DELTA, OI. ITM cells get `--s2` bg. Click a price → ticket.
  Held contracts show an "Instruction…" button (§5.7).

  **Expiry picker: as built (N1-01).** The expiries are a `Segmented` at `size="md"`
  (36 px buttons, 14 px text, in a 40 px group: §3 "Inputs 40 px") inside a scroll wrapper
  in `ChainPage.tsx` with `flex-none overflow-x-auto pb-2 [scrollbar-gutter:stable]`
  (`flex: none`, `padding-bottom: 8px`, `scrollbar-gutter: stable`), so the row never
  shrinks and a classic scrollbar (Windows/Linux, macOS with a mouse or "Show scroll bars:
  Always") sits below the buttons instead of over them. Each label ("Jan 15, 2027") is a
  `white-space: nowrap` span, so it is never clipped or wrapped; with many expiries the row
  scrolls sideways. `Segmented` itself is unchanged; keyboard and `aria-pressed` behaviour
  unchanged. (Before N1-01 it was `size="sm"`, 28 px, in a bare `overflow-x-auto` box whose
  scrollbar covered the dates.)
- **Research**: tabs Fundamentals, Income statement, Balance sheet, Cash flow, Analysts,
  Transcripts, Events, News. Statements as right-aligned mono tables by period.

  **As built (P6-01, P6-02)** — `src/features/research/`:
  - Routes: `/research` (side nav "Research"): title "Research", a card "Search for a
    symbol to see its fundamentals, financial statements, analyst views, earnings calls,
    events and news." + a search box (label "Search symbols for research", no ⌘K) whose
    result opens `/research/:id`. `/research/:id` (the instrument page's "Research"
    button): the id may be a UUID, ticker or OSI symbol, resolved with `get_instrument`;
    research always uses the UUID. Header: h1 "{SYMBOL} research" (symbol mono,
    `white-space: pre`), name, link "Instrument page". The selected tab is in the URL
    (`?tab=income|balance|cashflow|analysts|transcripts|events|news`; none = Fundamentals).
  - Tabs in one card (`role="tablist"` "Research", same look/keys as the order lists);
    only the open tab is mounted, so each loads when first opened (cached 10 min; news
    2 min). Every tab: skeleton rows while loading, `EmptyState`, `ErrorState` with
    request ID + Retry; a failed "load more" shows an ErrorState whose Retry refetches
    that page.
  - **Fundamentals**: `<dl>` grid (4 columns): Market cap (compact, "$2.80T"), P/E
    ("30.50"), EPS (TTM), Dividend yield (API ratio → "0.50%", unsigned), Beta, 52-week
    range ("$165.00 – $230.00"), Previous close, Avg. volume (30 days) ("76.00M"),
    Sector, Industry, Listed, Reporting currency; then the description (max 72ch). Money
    uses "$" for USD, otherwise "230.00 EUR". Empty: "ClearStreet has no fundamentals for
    this instrument." Logos are not shown (CSP `img-src 'self'`).
  - **Income statement / Balance sheet / Cash flow**: line "Amounts in {currency} ·
    newest period first · from company filings", then a DataTable (caption "{Statement}
    by period, amounts in {currency}"): first column LINE ITEM, then one numeric
    (right-aligned, mono) column per period, header "Q1 2025" / "FY 2025" / "TTM 2025"
    (tooltip "Filed {date}"). Rows in statement order (labels in `statements.ts`), totals
    and subtotals semibold; rows with no value in any loaded period are hidden; line
    items the app doesn't know are added at the end with a humanised label. Values:
    USD money compact from a million ("$94.93B", "−$2.60B"), below as `fmtMoney`; EPS as
    money; share counts compact without "$"; missing "—". 8 periods per page; "Show older
    periods" adds the next 8 columns. Empty: "ClearStreet has no {statement} data for
    this instrument."
  - **Analysts**: "Consensus" + rating badge (Strong buy / Buy gain, Hold neutral, Sell /
    Strong sell loss) + "as of {date} · {n} analysts"; "Price target" Low / Average /
    High; "Recommendations" list (`aria-label` "Analyst recommendations") with a bar
    (`--accent` on `--s2`) and count per category. Empty: "No analyst coverage for this
    instrument."
  - **Transcripts**: `<details>` per call, newest open, summary "Q3 2025 earnings call
    {date}"; text as plain pre-wrapped text in a 480 px scroll box (focusable). "Load
    older transcript" (one per page). Empty: "No earnings call transcripts for this
    instrument."
  - **Events**: sections shown only when they have rows — Earnings (DATE, TIME "Before
    open"/"After close", EPS EST., EPS ACTUAL, EPS SURPRISE "+2.50%", REVENUE EST.,
    REVENUE ACTUAL, REV. SURPRISE, TRANSCRIPT "Available"), Dividends (EX-DATE, AMOUNT,
    ADJUSTED, YIELD "0.44%", FREQUENCY, RECORD, PAYMENT, DECLARED), Splits (DATE, RATIO
    "4-for-1", TYPE), IPOs (DATE, COMPANY, EXCHANGE, PRICE RANGE, SHARES, STATUS). Empty:
    "No corporate events in the past year or the next 60 days."
  - **News** (also the instrument page's News tab): list (`aria-label` "News"); each
    item: headline as a real `<button>` (accessible name "{title} ({publisher}, opens in
    your browser)", "↗" decorative) that calls `open_news_link`, so Rust opens it in the
    system browser (the webview never navigates); items without a safe link show the
    headline as plain text. Meta line: publisher · local "YYYY-MM-DD HH:MM" (`<time>`) ·
    "Press release" badge · up to 6 symbols (mono, `white-space: pre`); text excerpt
    clamped to 2 lines. "Load more" (20 per page). A refused / failed open shows a loss
    callout with Rust's message. Empty: "No news for this instrument yet."
- **Alerts**: table of rules (SYMBOL, CONDITION, STATUS, LAST FIRED), "New alert" form:
  type (price above / price below / % move / position P&L), value, repeat once/every
  time. Fired alerts use the OS notification and a row highlight.

  **As built (P5-03)** — `src/features/alerts/`: a muted line under the title: "Alerts are
  checked while InvestPro is running and its window is open. With tray mode off they pause
  while the window is minimized or hidden; turn on tray mode in Settings to keep them
  running in the background." Table (caption "Alert rules", comfortable density):
  SYMBOL (mono, `white-space: pre`; "Portfolio" for a portfolio P&L rule), CONDITION
  ("Price above 215.00 · Once", "Moves 5% from previous close · Every time",
  "P&L below −$500.00 · Once"), STATUS badge (On `gain`, Off `neutral`, Fired `info` = a
  `once` rule that fired and turned itself off; next to it, when `quoteUnavailable`,
  "Can't get quotes" in `--loss-text`, with title and screen-reader text "ClearStreet
  isn't returning quotes for this symbol, so this alert can't fire. InvestPro keeps
  retrying."; the screen re-reads the rules every 30 s), LAST FIRED ("Dec 8 14:02:31 ·
  215.10" or "—"), then row buttons "Edit", "Turn off"/"Turn on", "Delete" (aria-labels name the rule,
  e.g. "Delete alert: AAPL Price above 215.00"). Delete raises a native confirm from Rust:
  title "Delete alert “AAPL Price above 215.00”?", body "You won't be notified for it any
  more. Deleting it can't be undone.", buttons "Keep alert" (safe; shows nothing) / "Delete
  alert". Empty: "No alerts
  yet. Get notified when a price or P&L crosses a line." + "New alert". The form (Card
  "New alert" / "Edit alert"): Type select (5 kinds: the two P&L directions are separate),
  Symbol search (price / % kinds) or Position select ("Whole portfolio" + held positions,
  P&L kinds), value (label "Price" / "Move (%)" / "P&L ($)", negative allowed only for
  P&L), Repeat segmented Once / Every time, "Save alert" / "Cancel". Value hints: price
  kinds "Compared with the last ClearStreet trade price, or the quote midpoint when
  there's no trade."; P&L kinds "Unrealized P&L of the account selected at the top of the
  window; switching accounts switches what this alert checks. Use a negative number for a
  loss." (P&L rules follow the selected account, IPC.md). The form doesn't change a rule's
  on/off state on an edit. On `alert-fired` the
  message is announced in the polite live region and the row gets `--live-soft` for 10 s.

### 5.7 Option instruction (dialog in the main window, then native confirm)
- Form: contract (read-only OSI), type radio: Exercise / Do not exercise / Contrary
  exercise, quantity (≤ held). Button "Review instruction…" → `submit_option_instruction`
  (Rust raises the native confirm).
- Rejection (from POST response) is shown immediately in a red callout and kept in the
  "Instructions" list with status REJECTED and the reason.

**As built (P6-04).**
- Entry points: an "Instruction…" button (ghost, sm; aria-label `Instruction for {OSI}`)
  next to the OSI symbol of held **long** contracts in the options chain, and next to the
  symbol of long option rows in Portfolio → Positions (it doesn't open the row). Short
  positions get no button.
- Dialog (in-window, modal, focus trapped, Esc / "Close" close it): title "Option
  instruction"; "Contract" = the exact OSI symbol, read-only, `font-num`, `white-space:
  pre`, with "Held: {n} contract(s) available" (n = smaller of quantity and available
  quantity); radio group "Instruction" (Exercise / Do not exercise / Contrary exercise,
  default Exercise); "Quantity (contracts)" (whole numbers, default = held, hint "At most
  {n}."); note "Nothing is sent until you confirm in the system dialog. Live trading must
  be on."; buttons "Close" / "Review instruction…" (primary; "Waiting for confirmation…"
  while Rust runs). Quantity errors: "Enter a quantity greater than 0.", "Options trade in
  whole contracts.", "You hold {n} contract(s) available to instruct. Enter {n} or fewer."
- Results: accepted → info callout "Instruction sent." with ClearStreet's status;
  rejected → red callout "ClearStreet rejected this instruction." + description + reason
  code + "It is kept in the Instructions list on the Orders page." (the form stays usable
  to correct and try again); unknown → amber callout "Outcome unknown." with the
  explanation (nothing retried). After accepted or unknown the dialog can't send again.
  Native-dialog Cancel → "Cancelled. Nothing was sent." Rust refusals (`blocked`,
  `api`…) show as a red callout; Rust field errors go on their field.
- **Instructions list**: card "Option instructions" on the Orders page, right column,
  under the order lists, with a "Refresh" button. Columns CONTRACT (exact OSI), TYPE,
  QTY, STATUS (badge: ACCEPTED gain, SENT info, REJECTED loss, UNKNOWN live, CANCELLED
  neutral), DETAIL (rejection description + `(REASON)`, or for UNKNOWN "Not confirmed by
  ClearStreet and not in its list. Check with ClearStreet before sending another."),
  UPDATED. Local REJECTED/UNKNOWN rows first, then ClearStreet's, newest first. Empty:
  "No option instructions yet. Use Instruction… on a held contract in Portfolio or the
  options chain." Read-only: no cancel or re-send.

### 5.8 Omni dock: canvas "Omni panel"
- Right-side dock, 460 px, resizable 380–640 px, toggled from the top bar. Pushes the
  content area (doesn't overlay).
- Header: "Omni", thread select (+ "New thread"), close button.
- Message list: user bubbles right (`--omni-bubble` = `#1B2A45`, radius 12/12/4/12); assistant text left,
  plain. Thinking parts: checklist lines (`--muted`, green check when done). While
  polling: three-dot indicator + latest thinking line.
- Structured action cards (bordered `--accent`, bg `--omni-card` = `#111A2B`):
  PREFILL_ORDER new → title "SUGGESTED ORDER", order line in mono, short warning if any,
  buttons "Open in order ticket" (primary) / "Dismiss". Modify → "SUGGESTED CHANGE",
  "Open in replace". Cancel → "SUGGESTED CANCEL", "Review cancel…" (goes through the
  native dialog). OPEN_CHART → chip "Open {SYM} chart". OPEN_SCREENER → chip "Open
  screener". OPEN_ENTITLEMENT_CONSENT → opens the consent screen.
- Card footnote: "Omni only fills in the form. Nothing is sent without your preview and
  system confirmation."
- Composer: textarea (2 rows, grows to 6), send button 44 px (`aria-label="Send
  message"`), Enter sends, Shift+Enter newline. Footer: "AI responses can be wrong. Not
  investment advice."
- Not entitled: panel body shows "Omni needs access to your account data." + button
  "Review and enable…" → consent screen (agreements list with links, "Enable", "Not
  now"; settings has "Turn off Omni access" → opt-out).

**As built (P4-01, P4-04)** — `src/features/omni/`:
- Tokens: `--omni-bubble` and `--omni-card` were added to `tokens.css` (and the Tailwind
  theme as `bg-omni-bubble` / `bg-omni-card`) for the two raw hex values above.
- Header holds "Omni" + close ("Close Omni"); the thread `<select>` ("Thread", visually
  hidden label) and the "New thread" button sit in a row under it, shown only once Omni
  is enabled. Top-bar ✦ button keeps `aria-label="Open Omni AI"` and adds
  `aria-expanded`/`aria-controls`. ⌘J / Ctrl+J toggles; Esc inside the dock closes it and
  focus returns to the ✦ button.
- Resize handle: `role="separator"` "Resize Omni panel" on the dock's left edge; drag, or
  ←/→ (±20 px), Home (380), End (640). Saved as settings `omniDockWidth` on release.
- While Omni answers: three dots + latest thinking line + a ghost "Stop" button
  (`omni_cancel`); Send is disabled. Final states: `failed` → "Omni was interrupted. Send
  your message again."; `canceled` → "Stopped."
- Consent screen: title "Let Omni read your account data", short explanation, one row per
  agreement (title + "Version n") that expands to the agreement's plain-text
  `document_content` (the API gives no URLs). "Enable" sends each agreement shown (key, id, document hash); if one changed, Rust refuses ("The agreement changed. Please review it again.") and the screen reloads the agreements.
- Settings (`/settings`) has only the Omni card so far: "Omni access to account data:
  On|Off" + "Turn off Omni access" (or "Review and enable…" when off).
- SUGGESTED ORDER: order lines come from the action; on mount the card asks Rust for the
  drafts (`omni_action_to_drafts`) and runs the read-only `validate_order` per draft for
  the short warning ("This opens a short of n shares." / "Can't short {SYM}: {reason}.", or
  for option writing "Can't sell {OSI} to open: writing options isn't supported in
  InvestPro."; the same sentence is the "Not added" reason).
  "Open in order ticket" re-validates, adds the valid drafts to the batch (badge
  "From Omni"; blocked/invalid drafts are listed as "Not added: {SYM} — {reason}") and
  navigates to `/orders`. Suggestions from thread history (not polled this session) show
  "This suggestion is from an earlier session. Ask Omni again to use it." with the button
  disabled.
- SUGGESTED CHANGE / SUGGESTED CANCEL list one row per order (order line from the open
  orders, or the order id) with its own "Open in replace" / "Review cancel…" button.
  Replace mode shows a "From Omni" badge and starts from Omni's values. A row whose order
  is no longer open reads "This order is no longer open." and its button is disabled.
- Rows are checked before their button is enabled (SAFETY.md §6): a row waiting for
  Rust reads "Checking the suggestion…", one waiting for open orders "Loading open
  orders…", a mismatch "This suggestion no longer matches. Ask Omni again.", another
  account "This suggestion is for account {n}. Switch to that account first.". Drafts and
  targets are fetched only once the response is final. If the open orders, Rust's check
  or the drafts fail with anything but a refusal (`validation`), the error is shown with
  a "Try again" button that re-runs the same query (same account, same final response).
- An unknown or malformed action renders the muted line "Unsupported suggestion.".
  Malformed parts are skipped; a part that still fails to render is replaced by "Omni's
  answer couldn't be shown." (error boundary) without affecting the rest of the dock.
- "Stop" shows `omni_cancel`'s error message under the indicator if it fails.
- OPEN_SCREENER chip "Open screener" (tooltip "Opens the screener with these filters.
  Nothing runs until you press Run.") navigates to `/screeners` with the action as router
  state; the screener loads the filters without running them (see §5.6 as built). An
  `open_screener` without a `filters` list is "Unsupported suggestion.". (Phase 4 showed it
  disabled with "Screeners arrive in Phase 5".)
- OPEN_ENTITLEMENT_CONSENT renders a card "ACCOUNT ACCESS" with the action's `reason` and
  a "Review and enable…" button (it doesn't open the consent screen by itself).
- `poller-health` for `omni` in a non-ok state shows its message in `--live` under the
  header ("Omni is having trouble. Retrying…" when it has none).

**Answer feedback (P8-05)** — `src/features/omni/Feedback.tsx`. Under each **completed**
assistant message (history: role `ASSISTANT` with outcome `completed`; live: a final
`succeeded` response once the `omni-response` event carries `outputMessageId`) a row:
"Was this helpful?" (12 px `--muted`) + two icon buttons (32 px, thumb icons,
`aria-label` "Helpful" / "Not helpful", `aria-pressed` on the chosen one). Errored,
cancelled, steered or still-running answers get no row. Choosing a thumb sends nothing;
it opens, under the row, a textarea "Comment (optional)" (2 rows, max 2,000 characters)
and buttons "Send feedback" (secondary, sm; "Sending…" while busy) and "Cancel" (ghost,
sm; clears the choice). "Send feedback" calls `omni_feedback` (`up` / `down`, the comment
only if not blank) once. Success: the form closes, both thumbs are disabled with the
chosen one still pressed, and "Thanks for the feedback" (12 px `--muted`, `role="status"`)
follows them. A message keeps that state for the rest of the run (also if it is shown
again, e.g. reopening the thread). Failure: Rust's message (+ "Request ID: {id}" in mono
when there is one) in `--loss-text` (`role="alert"`) under the buttons; nothing is marked
as sent, so the user can try again.

### 5.9 Chart window (separate Tauri window)
- Title "Chart: {SYMBOL}". Contains only the TradingView Advanced Chart widget and a
  footer "Chart data: TradingView. May differ from ClearStreet prices."
- If symbol mapping fails: "No chart available for {SYMBOL}." Options never open a chart
  (open the underlying instead).

### 5.10 Settings (`/settings`)
Sections: Account (connected account, "Replace API key…", "Disconnect"), Trading (row
density compact/comfortable, default order type, default TIF), Polling (show intervals,
read-only in v1), Notifications (alerts on/off, expiry-day reminders on/off, tray mode
on/off), Omni (access status, opt-out), About (version, build profile, "Open logs
folder").

**As built (P7-03)**: a "Safety" card first, with a "Show safety tour" button that
re-opens the safety tour (§6.4).

**As built (P8-03)**: card order Safety, Account, Trading, Polling, Notifications, Omni,
Updates, About. There is no "More settings arrive in a later phase." line any more.
- **Account**: a definition list "Connected account" (`Margin · ••••9816`, the same label
  as the top-bar picker, §4), "Host" (host in mono + muted "Mock build" / "Production"),
  "Key expires" (`YYYY-MM-DD (in N days)`, only when the JWT has `exp`). Not connected
  (e.g. 401): "Not connected." Two secondary buttons, "Replace API key…" and "Disconnect",
  both described by the muted hint "Replacing or disconnecting the key turns live trading
  off. Disconnect deletes the saved key from this computer after you confirm." "Replace
  API key…" turns live trading off (`set_live_trading(false)`, no dialog) and opens
  `/connect` (§5.1; pasting there is the usual replace: `connect_account` forces live
  trading off again). If turning it off fails, the error shows (`role="alert"`) and it
  stays on Settings. "Disconnect" calls `forget_key`: Rust's native "Disconnect
  ClearStreet?" dialog (Linux file: "Delete the encrypted key file?"); confirming deletes
  the key, live trading goes off, the query cache is cleared and the app goes to
  `/connect`; the safe button changes nothing and shows nothing. The key is never shown.
- **Trading**: "Row density" segmented control (Compact / Comfortable, 40 px) with the hint
  "Comfortable makes every table's rows taller."; selects "Default order type" and
  "Default time in force" (the ticket's own option lists and labels, §5.4) described by
  "New order tickets start with these. Every order is still checked before it can be
  previewed." Each change saves at once (`update_settings`; errors in `role="alert"`).
  Density is provided by the shell to every `DataTable` (§7). The ticket starts new orders
  with the defaults (after "Add to batch" it keeps the current type/TIF, as before); a
  prefill with a price from another screen uses Limit when the default type has no limit
  price.
- **Polling**: read-only rows from `get_poll_intervals` (Rust's constants): "Quotes 3 s
  while the market is open, 60 s when it's closed", "Portfolio 10 s … 5 min …", "Orders 2 s
  while you have open orders; otherwise 30 s", "Omni 1 s while an answer is coming in,
  slowing to 5 s; otherwise 60 s", "Market clock 60 s", then the muted note "Set by
  InvestPro. Not editable."
- **About**: "Version {version}" and "Build Mock build · {host}" / "Production · {host}",
  then a secondary "Open logs folder" button (`open_logs_folder`; Rust picks the folder)
  described by "Log files from the last 7 days. They help with troubleshooting and never
  include your API key." A failure shows "Couldn't open the logs folder." (`role="alert"`).

**As built (P7-01)**: an "Updates" card after Omni (`id="updates"`, focusable with
`tabIndex=-1`). Text `InvestPro {version} ({build} build)` (from `get_build_info`). Mock
build: the muted line "Updates are only available in release builds." and no button. Prod
build: a `Check for updates` button (label `Checking…` while it runs). **P8-04:** the
prod build also checks once, quietly, at launch; if that found a newer version
(`get_available_update` / `update-available`), the card already shows "InvestPro
{version} is available." with the Install button, without pressing Check. Opening
`/settings#updates` (the status-bar notice, §4) scrolls to and focuses this card. A manual
check result replaces the launch result (and hides the status-bar notice when it finds
nothing). Results in a `role="status"` area: "You're on the latest version.", or
"InvestPro {version} is available." with the date (`YYYY-MM-DD`, muted) and the release
notes as plain pre-wrapped text, then an `Install and restart…` button described by the
hint "Installing turns live trading off and restarts InvestPro. It waits until no order
change is being sent." While installing: "Downloading and installing. Confirm in the
dialog." (both buttons disabled). The safe button in the native dialog shows the muted
line "Cancelled. Nothing was installed."; any other error shows its message
(`role="alert"`, loss colour).

**As built (P5-03, P5-04)**: Notifications card with two checkboxes: "Show a desktop
notification when an alert fires" (`notificationsAlerts`) and "Keep running in the tray
when the window is closed" (`trayMode`) with the hint "Prices for your alerts and your
positions keep updating in the background so alerts still fire. Closing the window turns
live trading off. Use the tray icon to show InvestPro again or quit." Hiding the window to
the tray switches live trading off (SAFETY.md §7; the top-bar toggle shows off through the
usual `live-trading-changed`); showing the window again leaves it off. Tray menu items: "Show InvestPro",
"Quit"; tooltip "InvestPro". Notification title "InvestPro alert", body = the alert
message (e.g. "AAPL is at 215.10, above 215.00."). While hidden in tray mode, if alert
checking stops, one notification per pause (at most one per 30 min): title "InvestPro",
body "Alerts paused: reconnect InvestPro" (key expired / revoked, locked, no key) or
"Alerts paused: ClearStreet rate limit. InvestPro will retry." (rate limited) (IPC.md
`trayMode`).

**As built (P6-05)**: a third checkbox between the two, "Remind me on expiry day about
held options near or in the money" (`notificationsExpiry`, default on) with the hint "From
9:00 New York time on the day a contract you hold expires, once a day, for contracts in
the money or within 2% of it. Only while InvestPro is running and connected."
Notification title "InvestPro: option expiry", one per contract, body `{OSI} expires
today ({ITM|near the money}). Review instructions.` (exact OSI). Checked from the
portfolio poller (selected account's long option positions) with a fresh underlying
snapshot; at most once per contract, account and New York day (kv
`expiry_reminded:{account_id}` / `last_expiry_reminder_date:{account_id}`; an underlying
without a price leaves the day open, so the next poll retries without repeating the
contracts already notified).

### 5.11 Markets (`/markets`, task P8-01)
Read-only overview; nothing on it can place or change an order. Header "Markets" (page
title), then four cards in a grid (two columns when the window is ≥ 1280 px wide, one
below), in
this order: Market hours, Index ETFs, Economic calendar, Top headlines. Each card has its
own loading / empty / error state (§5); a failure in one never hides the others.

1. **Market hours** — data: `get_market_status` (the top bar's `["market-status"]` query)
   + the `market-status` event.
   - Status line (15/600, `role="status"`): the same dot and text as the top bar (§4):
     "Market open · closes 16:00 ET", "Pre-market", "After hours", "Overnight",
     "Market closed · opens Mon 09:30 ET". Follows `market-status` events; when the
     open/session state differs from the loaded schedule, the schedule is fetched again.
   - Two blocks side by side: "Today · Thu, Dec 10" (+ a `neutral` badge "Early close" /
     "Holiday" / "Weekend" when the day type says so) and "Next trading day · Fri, Dec 11"
     (date of the next regular session, else its first session). Each lists the sessions
     that exist, in order Overnight, Pre-market, Regular, After hours, as
     "09:30–16:00 ET" (mono, 24 h, New York time; maintenance windows are not shown).
     No sessions: "No trading today." / "Not announced yet."
   - Loading: skeleton lines (`aria-label` "Loading market hours"). Error: ErrorState.
2. **Index ETFs** — fixed tiles `SPY`, `QQQ`, `DIA`, `IWM` (list `aria-label` "Index ETF
   quotes"). Each symbol is looked up once with `get_instrument` (shared
   `["instrument", symbol]` cache) and its UUID subscribed with
   `set_quote_subscriptions("markets", ids)`; leaving the page sends `[]` for `markets`.
   - Tile (`--bg` on the card, `--r-md`, min 180 px): symbol (mono 13/600) and the
     instrument name (`--muted`, truncated) on one line; last trade price (mono 22/600,
     `fmtPrice`); session change and % as `Change` (price format, percent from the API,
     sign + arrow, e.g. "▼ −3.10 (−0.52%)"). The whole tile is a link to
     `/instrument/:id` named "{SYMBOL}: open the instrument page".
   - Loading (lookup or first quote pending): skeleton value + change, `aria-busy` on the
     tile. A failed lookup: that tile reads "Quote unavailable." and the card shows an
     ErrorState above the tiles (Retry re-runs the failed lookups). No empty state (fixed
     list).
   - Card header: `LastUpdated` "Quotes · 2s ago" from the newest tile quote (amber when
     stale, §4).
3. **Economic calendar** — `get_economic_events()` (US, today and the next 7 days, New York
   time; refreshed when older than 10 minutes). Table (caption, visually hidden: "US
   economic events, New York time"; max 420 px tall, scrolls, sticky header) with one row
   group per New York day, headed by the day ("Fri, Dec 11", `--s2` row). Columns: TIME
   (ET) ("08:30", mono, `<time>`), EVENT (row header), IMPACT (badge "High" `info`,
   "Medium" / "Low" `outline`; none / unknown → "—"), ACTUAL, ESTIMATE, PREVIOUS
   (right-aligned mono). Figures are shown exactly as ClearStreet sends them with their
   unit: "0.30%", "215K", "4.10M", "52.1 Points"; a leading minus is shown as "−"; no
   value → "—" (an event before its print has no ACTUAL). Never parsed to a number.
   - Loading: skeleton rows (`aria-label` "Loading economic calendar"). Empty: "No US
     economic events in the next 7 days." Error: ErrorState.
4. **Top headlines** — the News list of §5.6 (same component, same link rules: a headline
   is a `<button>` and Rust opens it via `open_news_link`, http(s) links it returned only;
   unsafe links show as plain text) with `get_news` **without** an instrument filter
   (general market news, 20 per page, "Load more"). Empty: "No headlines right now."

### 5.12 Options (`/options`, task P8-02)
Side nav "Options". Read-only landing for options; `src/features/options/OptionsPage.tsx`.
Data: `get_option_positions` (re-read every 60 s while open, and on "Refresh") and
`list_option_instructions`. Expiry, call/put, strike and the moneyness flags all come from
Rust (the expiry-reminder rule, §5.10 / P6-05); the UI never parses the OSI symbol for them.
Page title "Options", then, top to bottom:

1. **Card "Find an underlying"**: "Search for a stock or ETF to open its option chain." +
   the symbol search (label "Search underlyings for options", no ⌘K). Choosing a result
   opens `/options/:underlyingId` (the chain, §5.6).
2. **Card "Expiring in the next 7 days"** (header action "Refresh"): held contracts (long
   or short) expiring today through 7 New York calendar days ahead. Muted note: "ITM: the
   underlying is past the strike. Near the money: within 2% of the strike. The same rule as
   the expiry-day reminders." Table (comfortable rows): CONTRACT (exact OSI, `font-num`,
   `white-space: pre`, + "Instruction…" for long contracts, §5.7), EXPIRES ("Dec 11, 2026"
   with "Today" / "Tomorrow" / "In n days" under it), TYPE (Call / Put), STRIKE, QTY (short
   in `--live`), UNDERLYING (the price used), MONEYNESS (badge "ITM" `info`, "Near the
   money" `outline`; a row Rust couldn't price (`unpriced`) gets badge "No price — check
   yourself" `neutral`; a priced row far from the money "—"). Short contracts are flagged
   too (assignment risk) but get no instruction button. Empty: "None of your option
   contracts expire in the next 7 days." If any upcoming row couldn't be priced (the
   snapshot request failed, or just some underlyings): loss callout "Couldn't get
   underlying prices." / "ITM and near-the-money flags aren't shown, so check these
   contracts yourself. Refresh to try again." (rows still shown; unpriced rows carry the
   "No price — check yourself" badge, never "—").
3. **Card "Option positions"**: every held option contract, soonest expiry first. Columns
   CONTRACT (as above), TYPE, EXPIRY (date + "Expired" once past), STRIKE, QTY, AVG COST,
   LAST, MKT VALUE, DAY P&L, UNREALISED (signed, arrow, as §5.3). Row click (Enter/Space)
   → the underlying's chain `/options/:underlyingId` (row label "{OSI}, open option
   chain"); without an underlying id → `/instrument/:id`. Empty ("no option positions"):
   "No option positions. Search for an underlying above to see its option chain." (the
   search card is the action).
4. **"Option instructions"** list, the same card as on the Orders page (§5.7).

Loading: skeleton rows in both position cards. Error: ErrorState (message, request ID,
Retry) in both. Nothing on this screen sends an order or an instruction: "Instruction…"
opens the existing dialog, and only `submit_option_instruction` (Rust gate + native
confirm) can send.

---

## 6. Global states and banners

### 6.1 Live trading toggle (top bar)
- Off (default at every launch): `--s2` bg, `--line` border, hollow dot, text "LIVE
  TRADING OFF" (12/600 caps, `--text-2`), `aria-pressed="false"`.
- On: `--live-soft` bg, `--live` border and text, filled dot, "LIVE TRADING ON" (12/700),
  `aria-pressed="true"`.
- Clicking Off→On calls `set_live_trading(true)`; Rust shows the native dialog; the UI
  updates only from the `live-trading-changed` event. On→Off calls
  `set_live_trading(false)`, no dialog.

### 6.2 Banners (top of content area, full width, dismissible unless noted)
| Trigger | Style | Text | Action |
|---|---|---|---|
| 401 from any call | loss, `role="alert"`, not dismissible | "**Key expired or revoked.** Live updates are paused. Paste a new key to reconnect." | "Paste new key" → `/connect` |
| Key expires ≤ 7 days | live | "Your API key expires in {n} days." | "Replace key" |
| 403 | loss | "ClearStreet says this key isn't allowed to do that. ({message})" | — |
| Rate limited (429) | live | "ClearStreet is rate limiting requests. Updates are slowed down." | — |
| Offline / network errors | live | "Can't reach ClearStreet. Retrying…" | — |
| Mock build | accent-soft, not dismissible | "Mock build: no real orders, sample data." | — |

As built (P7-04 review, P8-07): all six banners exist (`features/shell/Banners.tsx`), in
the order 401, 403, offline, key expiry, rate limit, mock. The 401, key-expiry,
rate-limit (from the `rate-limited` event, `role="status"`, dismissible) and mock banners
are as in the table.
- **403 and offline** are driven by `poller-health` (its `errorKind`, IPC.md § Events)
  from the quotes, portfolio, orders and clock pollers (Omni has its own notice, §5.8),
  and only while the session is `connected`. Each poller's latest event counts: a
  `forbidden` failure shows the 403 banner with Rust's message (the §6.5 sentence, with
  ClearStreet's reason in brackets when it gave one; loss colours, `role="alert"`); a
  `network` failure shows "Can't reach ClearStreet. Retrying…" (live colours,
  `role="status"`). Both clear by themselves as soon as those pollers' next runs succeed
  (or the pollers pause). Both are dismissible ("Dismiss", aria-labels "Dismiss permission
  notice" / "Dismiss connection notice"); a dismissed banner stays hidden until its
  condition clears, so the next outage (or a different 403 message) shows it again.
- 5xx (`server`) and 429 failures don't show these (429 has its own banner). A 403 or
  network error from a user action is still shown where the action was started (§6.5);
  the global banners only reflect the background pollers.

### 6.3 Native dialog copy (Rust, `tauri-plugin-dialog`)
Exact strings. The safe/cancel button is the default (Enter/Esc both pick it).

**Submit batch**
- Title: `Send {n} live order(s)?`
- Message: `Account {Margin|Cash} ••••{last4}` blank line, one line per order
  `{SIDE} {QTY} {SYMBOL} {TYPE} {PRICE} {TIF} {CLOSE|OPEN (short)}`, blank line,
  `Est. proceeds|cost  ${x}` and `BP after  ${y}`, blank line, `Assumes a full fill at
  the limit price. Not a guarantee of fill or final cost. Real money.`
- Buttons: `Cancel` / `Send {n} order(s)`.

**Turn on live trading**
- Title: `Turn on live trading?`
- Message: `Orders and option instructions will go to ClearStreet and use real money.
  Account {…}. Every order still needs its own confirmation. You can turn this off at any
  time from the top bar.`
- Buttons: `Keep off` / `Turn on`.

**Cancel all** (not shown when nothing is open: no dialog, no request)
- Title: `Cancel all {n} open orders?` (`Cancel 1 open order?` when n = 1)
- Message: one line per order, at most 20 lines, then `…and {N} more` for the rest;
  blank line, `Filled shares are not reversed.`
- Buttons: `Keep orders` / `Cancel all`.

**Cancel one** — Title `Cancel this order?`, message = the order line (e.g.
`BUY 10 TSLA LMT 48.00 DAY`, plus ` · {x} filled` when partly filled), buttons
`Keep order` / `Cancel order`.

**Replace** — Title `Replace this order?`, message `Before: {order line}` newline
`After: {order line with the changes}`, buttons `Keep current` / `Replace`.

**Refusals (`blocked`, nothing sent).** Shown where the action was started (batch
preview / replace card callout, row action error, cancel-all callout), never as
`outcome_unknown`:
- `ClearStreet asked us to slow down. Nothing was sent. Try again in a moment.` — an
  order change while the client is paused by a 429 (it never waits out the pause).
- `Checking your new API key…` — any preview, submit, replace, cancel or turn-on while a
  pasted key is being validated.
- `Session changed. Preview again.` — the account, key or connection changed while a
  preview (batch or replace) was in flight, or since a replace preview.
- `The account changed while you were confirming. Nothing was sent.` — the selected
  account changed while a dialog was open or right before sending.
- `Turn on live trading to submit.` — live trading went off before a submit/replace was
  sent (cancels never need it).

**Install update** (`install_update`, task P7-01) — shown after the package is downloaded
and verified. Title `Install InvestPro {version} and restart?`, message `Live trading will
be turned off. InvestPro will close and open again on the new version. Orders already at
ClearStreet are not changed.`, buttons `Not now` / `Install and restart`. Refusal
(`blocked`, before the download and again after the dialog): `An order change or option
instruction is still being sent. Wait for it to finish, then install the update.`

**Delete watchlist** (`delete_watchlist`, task P2-04) — Title `Delete watchlist
“{name}”?`, message `It has {n} symbol(s). Deleting it can't be undone.`, buttons
`Keep watchlist` / `Delete watchlist`.

**Option instruction** — Title `{Exercise|Do not exercise|Contrary exercise} {qty}
contract(s)?`, message: OSI symbol, quantity, `This instruction is sent to ClearStreet
and may not be reversible.`, buttons `Cancel` / `Send instruction`.
As built (P6-04): title e.g. `Exercise 2 contracts?` / `Do not exercise 1 contract?`;
message `Account {Margin|Cash} ••••{last4}` blank line, `{OSI}` (exact) newline
`Quantity {qty}` blank line, `This instruction is sent to ClearStreet and may not be
reversible.` (the account line was added, matching the submit dialog).
If the account already has an instruction for the same contract (`instrument_id`) today
that is still live or unresolved (ClearStreet lists it with a status other than
`REJECTED` / `CANCELLED`, e.g. `SENT` or `ACCEPTED`, or a local `UNKNOWN` row), a
paragraph is added before the footer line: `You already sent an instruction for this
contract today ({STATUS}). Check Option instructions before sending another.` It never
blocks. In the main-window dialog (§5.7) "Review instruction…" starts at most one send at a
time (a synchronous guard, so a double click can't start two); Rust also refuses a
second concurrent instruction for the account with `blocked` "An instruction is already
being sent."

### 6.4 Safety tour (first run, task P7-03)

An in-window modal (not a native dialog) that explains the safety model in four steps.
It is informational only: it calls no trading command, changes no trading state and
enables nothing. Code: `src/features/onboarding/` (copy in `safetyTourCopy.ts`, which must
match this section word for word; a test checks it).

**When it opens.** By itself, once, the first time the session is `connected` (after the
first successful connect or unlock) while `safetyTourSeen` is `false` (IPC.md
`Settings`). It never opens before settings have loaded, or when they can't be read.
Finishing (Done) or skipping (Skip tour, Esc) closes it and saves `safetyTourSeen: true`;
if that save fails it stays closed for the rest of the run and opens again at the next
launch. Settings → Safety → "Show safety tour" opens it again at step 1 at any time, with
no write. Existing installs see it once after updating (the setting defaults to `false`).

**Layout.** Backdrop `--bg` at 80%, panel `--s1`, `--line` border, `--r-lg`, 520 px max
width, 24 px padding. Top line (12/600 `--muted`): `Safety tour · Step {n} of 4`. Step
title (17/600 `--text`, the dialog's accessible name), then for steps 1 and 4 a static,
non-interactive picture of the control (`aria-hidden`, labelled "Top bar:"): the
LIVE TRADING OFF chip (§6.1 off style) and the `Cancel all (n)` button (`--danger`, the
one place besides the real button where it appears). Body paragraphs 14/400 `--text-2`
(the dialog's description). Four progress dots (decorative; current `--accent-text`,
others `--s3`). Footer: `Skip tour` (ghost, left), `Back` (secondary, hidden on step 1),
`Next` / `Done` on the last step (primary, 44 px).

**Keyboard and a11y.** `role="dialog"`, `aria-modal="true"`. Focus starts on Next and is
trapped (Tab / Shift+Tab wrap); Esc = Skip tour, from any step, and doesn't reach
anything behind the dialog; ⌘/Ctrl+K, J and 1–8 are swallowed while it is open. Focus
returns to the opener (the Settings button) on close. The step text sits in a polite
live region so a step change is read out. No animation (nothing to disable for
`prefers-reduced-motion`). Standard focus ring (§3).

**Copy (exact).**

Step 1, `Live trading starts off` (picture: LIVE TRADING OFF):
- While the top-bar switch reads LIVE TRADING OFF, nothing can be submitted: no new
  orders, no replaces and no option instructions. You can still look around and preview
  orders.
- It is off every time InvestPro starts. To turn it on, click the switch and press Turn
  on in the system dialog. Click it again to turn it off; that needs no confirmation.
- It also turns itself off when your key expires, is removed or is locked, when you
  switch accounts or paste a new key, and when you close the window to the tray.

Step 2, `Every order is previewed first`:
- Add orders to the ticket and press Preview batch. ClearStreet checks them and
  InvestPro shows the estimated cost or proceeds and your buying power after. Preview
  never sends anything.
- Only the orders in the preview can be submitted, and a preview lasts 60 seconds. If
  you change the batch, or the account or connection changes, preview again.
- Short sales are checked before the preview: selling short is allowed only in a margin
  account, for easy-to-borrow stocks that aren't restricted from shorting, and writing
  options is blocked.

Step 3, `You confirm every action in a system dialog`:
- Submit, replace, cancel, cancel all and option instructions each open a system dialog
  that lists exactly what will be sent. Nothing goes to ClearStreet until you press the
  confirm button, for example “Send 2 orders” or “Cancel order”. Any other choice
  sends nothing.
- No keyboard shortcut submits an order, turns on live trading or cancels all. Omni
  suggestions only fill in the ticket or open a screen; they go through the same preview
  and confirmation.
- Order changes are never retried automatically. If ClearStreet's answer doesn't arrive,
  InvestPro says so and checks the order's status with ClearStreet (unconfirmed new
  orders show as UNKNOWN); you decide what to do next.

Step 4, `Cancel all is your kill switch` (picture: Cancel all (n)):
- Cancel all (n) in the top bar cancels every open order in the selected account; n is
  how many are open. It is greyed out when nothing is open.
- It works even when live trading is off. You still confirm in a system dialog first.
  Filled shares are not reversed.
- To cancel one order, use Cancel on its row on the Orders page. To stop new orders from
  being sent, switch live trading off.
- (last step only, 13 px `--muted`) You can open this tour again from Settings.

Buttons: `Skip tour`, `Back`, `Next`, `Done`.

Settings → card `Safety` (first card): text "A short tour of live trading, previews,
confirmations and Cancel all." and a secondary button `Show safety tour`.

Sources for each claim: S-2/S-3 and §7 (step 1), §4 and S-6/S-7 (step 2), S-4, S-12,
S-13 and §8 here (step 3), §4 here and S-2 (step 4). If any of those rules change,
update this copy in the same change.

### 6.5 Error messages (`AppError.kind`, task P7-04)
Rust writes the user-facing `message` (`src-tauri/src/error.rs`); the UI shows it as is.
`src/lib/errors.ts` is the only place the UI turns a rejection into text: every `invoke`
rejection goes through `toAppError` (in `lib/ipc.ts`). It keeps a well-formed error
unchanged; a known kind with an empty message (or one that looks like it carries a JWT /
bearer token) gets the default below; an unknown kind or anything else becomes `internal`
with the generic text, keeping `requestId`. Components never map kinds to text themselves.

Rules for every message: one or two plain sentences ending in a full stop; say what
happened and what to do; no Rust, serde, HTTP or OS detail (that goes to the log via
`tracing`); never the API key. Nothing about an order change (`outcome_unknown`, an
accepted-but-unreadable replace, `internal` from a bug) suggests trying again; they point
to the order list. Where it's shown: data views use `ErrorState` (message + "Request ID:
{id}" in mono + "Retry"); actions show a callout or line where the action was started,
with the request ID when there is one. Tone: amber (`live`) only for `outcome_unknown`,
loss colours for everything else (`errorTone`). `cancelled_by_user` is normally not shown
(the safe button means nothing happened); where an action reports it, it's the muted line
"Cancelled. Nothing was sent.".

| kind | When | Message (Rust default; the UI fallback is the same unless noted) |
|---|---|---|
| `unauthorized` | 401 from any call (also `session-changed` → `expired` banner, §6.2) | "Key expired or revoked. Paste a new key to reconnect." On Connect: "That key was rejected. Check it hasn't expired or been revoked." (§5.1) |
| `forbidden` | 403 | "ClearStreet says this key isn't allowed to do that. ({ClearStreet's message})"; without a message, no brackets. Submit: "This key isn't allowed to place orders." |
| `validation` | our own checks failed; `details` holds field errors shown on their fields | "Some fields need attention." or a specific sentence (e.g. "Change at least one field.") |
| `api` | ClearStreet 4xx with an envelope error | ClearStreet's own message (e.g. "Buying Power: required > available"); fallback "ClearStreet refused the request." |
| `rate_limited` | 429 on a read or a non-order write | "ClearStreet is rate limiting requests. Wait a moment, then try again." (the banner keeps its own §6.2 text; order changes during a pause are `blocked`, §6.3) |
| `network` | timeout, DNS, TLS, connection (reads and non-order writes; order changes become `outcome_unknown`) | "Couldn't reach ClearStreet. Check your connection and try again." / timeout: "ClearStreet didn't respond in time. Check your connection and try again." |
| `server` | ClearStreet 5xx after retries (GET only) | "ClearStreet had a problem. Try again in a moment." |
| `blocked` | a safety gate refused; nothing sent | the gate's sentence (§6.3 refusals, SAFETY.md); UI fallback "That isn't allowed right now. Nothing was sent." |
| `cancelled_by_user` | safe button in a native dialog | "Cancelled. Nothing was sent." |
| `outcome_unknown` | a cancel / replace / cancel-all timed out or failed after leaving the app | with the read-back: "ClearStreet didn't confirm the {cancel\|replace}. The order now shows as {STATUS}. Nothing was retried. Check the order list for the final status." Cancel all: "… {n} order(s) still show as open. …". Read-back failed: "ClearStreet didn't confirm the {what}, and the order couldn't be read back. Nothing was retried. Check the order list for the final status before you act on it again." Default: "ClearStreet didn't confirm in time, so it may or may not have gone through. Nothing was retried. Check the order list before you act on it again." (Batch submits report unknown orders in the result, §5.4; instructions use the §5.7 UNKNOWN text.) |
| `not_connected` | no key loaded | "Connect your ClearStreet account first." |
| `internal` | a bug or local failure | a specific sentence when the user can act ("Couldn't use the system keychain. Check it's unlocked and try again.", "The key file is damaged. Forget the key and paste it again.", "Local database error. Restart the app; if it persists, report it."); a replace ClearStreet accepted but whose answer and read-back both failed: "ClearStreet accepted the replace, but the order couldn't be read back. Check the order list for its status. Don't replace it again until it shows there."; otherwise "Something went wrong inside InvestPro. This is a bug; please report it." (also the UI fallback for unknown kinds) |

---

## 7. Components (`src/components/`)

Build these first (task P2-00); screens compose them. Each gets a vitest + Testing
Library test for its states.

| Component | Props (TS) | Notes |
|---|---|---|
| `Button` | `variant: 'primary'\|'secondary'\|'ghost'\|'danger'; size: 'sm'\|'md'\|'lg'` | sm 32, md 40, lg 44 px |
| `IconButton` | `label: string` (→ aria-label), `icon` | 32 px square |
| `Field` | `label, id, error?, hint?` + child input | label above, error below in `--loss-text` |
| `TextInput`, `NumberInput`, `Select`, `Checkbox` | standard | NumberInput keeps a string value, mono font |
| `Segmented` | `options, value, onChange, ariaLabel` | `role="group"`, `aria-pressed` |
| `Badge` | `tone: 'info'\|'gain'\|'loss'\|'live'\|'neutral'\|'outline'` | 11–12 px 600–700, pill |
| `StatusBadge` | `status: OrderStatus \| 'UNKNOWN'` | maps tones per §5.4 |
| `Change` | `value: string; pct?: string; arrow?: boolean` | sign + arrow + colour |
| `Money`, `Price`, `Qty` | `value: string` | wrap the formatters, mono |
| `Callout` | `tone: 'live'\|'loss'\|'info'; title?` | triangle / circle icon |
| `Card` | `title?, actions?` | `--s1`, border, `--r-md` |
| `DataTable<T>` | `columns, rows, rowKey, onRowClick?, density` | sticky header, zebra, right-aligned numeric, horizontal scroll box; the Settings density (`DensityContext`, P8-03) makes it comfortable too |
| `Tile` | `label, value, sub?, tone?` | dashboard tiles |
| `Skeleton` | `w, h` | `--s2` pulse (disable with `prefers-reduced-motion`) |
| `EmptyState` | `text, action?` | |
| `ErrorState` | `error: AppError; onRetry` | shows `requestId` in mono |
| `LastUpdated` | `at: string; intervalMs` | turns amber when stale |
| `Banner` | `tone, children, onDismiss?` | §6.2 |

Icons: inline SVG components, 1.6–1.8 px stroke, `currentColor`, `aria-hidden` when
decorative. No emoji anywhere. No icon font.

---

## 8. Keyboard shortcuts

| Keys (mac / win+linux) | Action |
|---|---|
| ⌘K / Ctrl+K | Focus search |
| ⌘1…⌘8 / Ctrl+1…8 | Side nav items in order |
| ⌘J / Ctrl+J | Toggle Omni |
| B / S (when focus is not in an input, on an instrument page) | Open ticket as Buy / Sell |
| ⌘Enter / Ctrl+Enter (in ticket) | Preview batch |
| Esc | Close popover / dock |

Modifier shortcuts work from inside text fields; B / S never do (text fields, selects,
comboboxes, contenteditable), and none of B / S or ⌘1…⌘8 fire while an in-window modal
dialog is open (`src/lib/keyboard.ts`). Esc also cancels in-place forms (screener name,
Send to watchlist, alert form) unless a popover inside them uses it first.

There is **no** shortcut that submits an order, turns on live trading, or cancels all.

---

## 9. Motion and accessibility
- Transitions 120–160 ms ease-out on hover/press/dock open. No animated numbers; a price
  change may flash its cell background (`--gain-soft`/`--loss-soft`, 600 ms) unless
  `prefers-reduced-motion`.
- All interactive elements reachable by Tab in visual order; dialogs and popovers trap
  focus and restore it on close (`trapTab` in `src/lib/keyboard.ts`; a radio group is one
  Tab stop). Panels that open in place (Replace order mode, alert form, screener name form,
  Send to watchlist) give focus back to the button that opened them (`useReturnFocus`).
- `prefers-reduced-motion: reduce` turns all transitions and animations off globally
  (`global.css`); skeleton pulses are static.
- Tables use `<table>` with `<th scope>`; the positions table caption is visually hidden
  ("Positions").
- Live regions: order status changes and alert fires are announced via one polite
  `aria-live` region.

---

## 10. Novice redesign: Guided mode (in progress, N-phases)

**Status: in progress.** Only the parts marked "As built" exist. Rationale: `NOVICE_REDESIGN.md`. Rules:
`SAFETY.md` §9. Commands/events: `IPC.md` § Novice redesign. Everything in §1–§9 still
applies (tokens, components, four data states, focus, no emoji). **Pro mode is today's
app, unchanged** (§4–§8 describe it). Strings in quotes are exact; `{x}` is filled in.

### 10.0 Voice and reading level

- Target: **US grade 8** (Flesch–Kincaid ≤ 8) for every Guided string, lesson and coach
  answer (the coach's system prompt asks for it). Sentences ≤ 20 words. One idea per
  sentence. Active voice. "You" and "your plan".
- Every financial term is defined on first use on a screen, with a glossary chip (§10.16).
- Name first, ticker second: "Apple (AAPL)". Numbers keep §2's formatting rules.
- No hype words ("soar", "crash", "skyrocket", "hot"). No urgency ("act now", "don't
  miss"). No grades of the user ("bad trade"); describe what happened.
- Copy written for Guided mode must also pass the advice-language rules (§10.13).

### 10.1 Tokens, PRACTICE badge, money chip

Add to `tokens.css` (and the Tailwind `@theme`, `--color-practice: var(--practice)` …):

```css
  /* practice money (Guided mode, §10.7): badge, banner, dialogs */
  --practice:      #B79CFF;  /* badge text, borders, icons */
  --practice-text: #DCD0FF;  /* body text inside practice callouts */
  --practice-soft: #211A38;  /* badge / banner background */
  --practice-line: #6A56B0;  /* practice borders */

  /* coach (§10.9): dock accents, coach cards. Never on numbers or gain/loss */
  --coach:      #4CC9BE;
  --coach-text: #B5EDE7;
  --coach-soft: #0E2422;
  --coach-line: #2C7A72;
```

Contrast (WCAG, add these rows to `contrast.test.ts`): `--practice` on `--bg` 8.48, on
`--s1` 7.95, on `--s3` 6.58, on `--practice-soft` 7.26; `--practice-text` on
`--practice-soft` 11.43; `--text` on `--practice-soft` 13.83; `--muted` on
`--practice-soft` 6.25; `--practice-line` on `--bg` 3.29 / `--s1` 3.08 (non-text ≥ 3:1).
`--coach` on `--bg` 9.58, on `--s1` 8.98, on `--coach-soft` 8.04; `--coach-text` on
`--coach-soft` 12.54; `--text` on `--coach-soft` 13.56; `--muted` on `--coach-soft` 6.13;
`--coach-line` on `--bg` 3.80 / `--s1` 3.57. All pass.

Colour rules (add to §1): violet (`--practice*`) only means **practice money**; teal
(`--coach*`) only marks **coach** content and controls. Neither is used for gain/loss,
live trading or errors. Amber stays reserved (§1).

- **PRACTICE badge** (`PracticeBadge`, new component): pill, `--practice-soft` bg,
  1 px `--practice-line` border, text "PRACTICE" 11/700 caps tracking 0.06em
  `--practice`, `aria-label` "Practice money: nothing is sent to ClearStreet". Shown, while
  `money == 'practice'`: in the top bar (left of the live toggle, which is hidden in
  practice), in every Guided page header, on every trade step, in every paper result, and
  in every practice notification title ("InvestPro (practice)").
- **Practice frame**: in practice, the content area gets a 2 px `--practice-line` top
  border, so practice screens never look like real ones.
- **REAL MONEY chip** (Guided real): pill, `--s2` bg, `--line` border, "REAL MONEY"
  11/700 `--text-2`. The live toggle (§6.1) shows next to it, unchanged.
- **Mode chip** (top bar, both modes): ghost button "Guided" / "Pro" 12/600 → opens
  Settings → Mode (§10.11). `aria-label` "Mode: Guided. Change mode".
- **As built (N1-07)**: `src/features/shell/ModeChips.tsx` (`ModeChip`, `RealMoneyChip`),
  in the top bar right of the market status, mode chip first, then the REAL MONEY chip
  (left of the live toggle). The mode chip opens `/settings#mode` (the Mode card gets
  focus). Both render nothing until `mode_get` has answered, so the Pro top bar is 0.1.2
  plus the "Pro" chip.
- **As built (N4-04, tokens)**: the `--coach*` tokens, their `@theme` colours and the
  contrast rows and ratios above in `contrast.test.ts`. Used by the dock, §10.9.
- **As built (N2-03, shell part)**: the `--practice*` tokens with
  the contrast rows above in `src/styles/contrast.test.ts` (which also checks the listed
  ratios). `src/components/PracticeBadge.tsx` (`role="img"` with the `aria-label`, so screen
  readers hear the label, not "PRACTICE"; 24 px tall like the REAL MONEY chip). In the top
  bar, `PracticeChip` (`ModeChips.tsx`) shows the badge where the REAL MONEY chip would be,
  and the live toggle is not rendered, while `mode == 'guided' && money == 'practice'`
  (`useGuidedPractice`); before `mode_get` answers the top bar is unchanged (live toggle
  shown). The practice frame is `ContentFrame` (`ModeChips.tsx`): the shell's `<main>` gets
  `border-t-2 border-practice-line` (below the global banners). As built (N2-03, screens):
  the badge is next to the `/practice` title (§10.7). As built (N3-05): in the Trade header
  (every step), on the review card and in paper results, and in the Journal header and its
  practice entries. Not built yet: the badge in the other Guided page headers and practice
  notification titles (their screens come later).

### 10.2 First run: welcome, About you, My plan, mode

Shown after the first `connected` session when no profile exists (`profile_get` →
`null`), before the safety tour (§6.4); the safety tour follows once the user reaches
Today. Route `/welcome`. Progress line "Step {n} of 4". "Skip for now" (ghost) on steps
2–3 goes to Today with the defaults; Today then shows the "Finish your plan" card until a
plan is accepted (that is the "nag").

1. **Welcome** — title "Welcome to InvestPro". Body: "InvestPro helps you invest with a
   plan. You'll answer a few questions, make a simple plan, and practise with pretend
   money before using real money. It takes about 5 minutes." Button "Get started".
2. **About you** — title "About you". Fields (all required, one per card, radio groups):
   - "What are you investing for?" (checkboxes) Retirement / A home / Growing my money /
     Learning how investing works / Something else.
   - "When might you need this money?" Less than 3 years / 3–10 years / More than 10 years
     (→ `horizonYears` 2 / 7 / 15).
   - "How much have you invested before?" Never / A little / A lot.
   - "If your investments fell 20% in a month, what would you do?" Sell everything / Sell
     some / Wait it out / Buy more.
   - "Which matters more to you?" Avoiding losses / A balance / Bigger growth, even with
     bigger drops.
   - "Do you have savings for emergencies (about 3–6 months of costs)?" Yes / No.
   - "Do you owe money on credit cards or other high-interest loans?" Yes / No.
   When "No" to emergency savings or "Yes" to high-interest debt: info callout "Many
   people build emergency savings and pay off high-interest debt before investing. A
   credit card at 20% interest costs more than most investments earn. You can still
   continue." Button "Continue" → `profile_save`.
3. **My plan** — title "My plan". Lead: "This is your plan. Guided mode uses it to check
   every trade. You can change it later." The draft comes from `coach_plan_draft` when the
   coach is enabled (badge "Drafted by the coach · check it"), else from `plan_template`
   (badge "Starter plan"). Editable sections:
   - "Target mix": three inputs with a bar — "Broad funds (core)", "Single companies",
     "Cash" (must add up to 100%: "These must add up to 100%."). Hint: "Broad funds hold
     hundreds of companies in one investment."
   - "Limits": "Most in any one company" (default 10%, 2–20), "Never more than" (35%,
     limit–35), "Pause before orders bigger than" (20%, 5–20) with the hint "These come
     from your plan. Guided mode won't let you go past the 'Never more than' line."
   - "Review my plan every": Month / Quarter.
   - "I won't": margin, short selling, options, day trading, OTC stocks (all checked and
     locked in Guided mode, hint "Guided mode keeps these off.").
   - "In my own words" textarea (the plan summary, ≤ 4,000 chars).
   Buttons "Accept plan" (primary → `plan_save_draft` then `plan_accept`) / "Save as
   draft". Template mix (Rust `plan_template`, by `riskScore` and horizon): horizon < 3
   years → core 30 / companies 0 / cash 70; score < 35 → 60/10/30; 35–65 → 70/20/10;
   > 65 → 80/15/5.
   As built (N1-04, Rust only; no screen yet): `plan_template` follows this table
   (`guided::plan::template_mix`, 35 and 65 inclusive in the middle band; "< 3 years" =
   `horizonYears < 3`, so the "Less than 3 years" choice (2) gets 30/0/70). The About you
   "Which matters more to you?" answer is sent as `riskAnswers.priority` =
   `avoid_losses` | `balance` | `growth` (IPC.md `profile_save` as-built note). Rust's
   field errors use these `details` keys, for showing next to each input: `goals`,
   `horizonYears`, `riskAnswers.priority`; `title`, `summary`, `targetMix` (the "These
   must add up to 100%." message), `targetMix.corePct` / `.companiesPct` / `.cashPct`,
   `limits.positionLimitPct` / `.hardCeilingPct` / `.coolOffOverPct` / `.driftBandPct`.
4. **Practice or real?** — title "Start with practice money?". Two choice cards:
   "Practice (recommended)" — "Trade with pretend money and live prices. Nothing is sent to
   ClearStreet. Switch to real money any time." and "Real money" — "Trades use your
   ClearStreet account. Every order still needs your confirmation." Practice is
   pre-selected (D-N6). Practice → "Choose your practice amount" input (default
   "$10,000", 1,000–1,000,000) → `paper_create_account`. Real → `mode_set_money('real')`
   (native dialog, §10.11). Button "Finish" → `/today`.

**As built (N1-08), steps 1–3 and `/plan`:** `src/features/welcome/*` (`WelcomePage`,
`AboutYouStep`, `aboutSchema.ts`, `welcomeCopy.ts`, `firstRun.ts`) and `src/features/plan/*`
(`PlanPage`, `PlanEditor`, `PlanVersions`, `planSchema.ts`, `planCopy.ts`, `queries.ts`,
`usePlanStart.ts`). Step 4 is N2-03: until then accepting the plan (or saving it as a draft)
on step 3 ended the flow on `/today`. Step 4 is now built (N2-03, below).
- **When it opens**: `useFirstRunRedirect` (mounted in `Shell`) runs once per app run, in
  Guided mode with a `connected` session: `profile_get` → `null` sends the user to
  `/welcome` (a failed read doesn't). The safety tour waits while that check is pending or
  `/welcome` is on screen (`useFirstRunHoldsTour`), then opens as before. Pro is unchanged.
- **Skip for now** saves nothing (no profile, no draft) and goes to `/today`. The skip state
  is "no accepted plan" (`plan_get().accepted === null`, helper `needsPlan` in
  `features/plan/queries.ts`), which is what Today's "Finish your plan" card reads. Because
  nothing is saved, a user who skipped step 2 is sent to `/welcome` again at the next launch.
- **About you**: one `<fieldset>` card per question; the "Which matters more to you?" options
  are mirrored in the UI from `risk_questions.json` (no command sends the question set). The
  saved profile prefills the form when the user comes back. Unanswered → "Choose an answer." /
  goals "Choose at least one." (Rust's messages). Hint under goals: "Choose all that apply."
- **My plan / `/plan`**: the form starts from the current draft, else the accepted plan, else
  `plan_template` (badge "Starter plan"; `blocked` without a profile shows Rust's message
  and a link "Answer the questions" → `/welcome`). The percent inputs have a "%" suffix
  (screen readers hear "(percent)"). `driftBandPct` isn't on screen (kept from the
  template; a Rust error on it is shown under Limits). An extra "Plan name" field carries
  `title`. "I won't" items are disabled, checked checkboxes; Margin, Short selling, Options
  and Day trading carry glossary chips, as does "Broad funds" in the mix hint. Any edit
  sends `source: 'user'`; an untouched template keeps `'template'`. The summary is edited
  as plain text (the §10.12 renderer is not built yet), with "{n} of 4,000 characters".
  Rust `details` keys land on their inputs; `targetMix` shows under the mix bar; anything
  else is the form message. Accept = `plan_save_draft` then `plan_accept` on the returned
  version, then plan health and `mode_get` are refreshed (`canTurnOnPro` may change).
- **Copy written for N1-08** (not in this spec before): "Plan name"; "Plan accepted. Guided
  mode now checks your trades against it."; "Draft saved. It isn't used until you accept
  it."; "You're editing a saved draft. It isn't used until you accept it."; "Some fields
  need attention."; "Answer the questions"; plan history card "Plan history" with columns
  VERSION ("Version {n}") / TITLE / STATUS (DRAFT, IN USE, REPLACED) / SAVED / ACCEPTED and
  the empty line "No saved plans yet.".

**As built (N2-03), step 4:** `src/features/welcome/MoneyStep.tsx`. Accepting the plan or
saving it as a draft on step 3 opens step 4 ("Step 4 of 4", no "Skip for now"); the title
gets focus. The two choice cards are radios in a `<fieldset>` named by the title (each
radio's name is the card title, its description the card text); Practice is pre-selected.
"Finish": Practice while money is real first calls `mode_set_money('practice')` (no
dialog); Practice then calls `paper_get_account` and, when there is no practice account,
`paper_create_account(amount)`, then goes to `/today`. Real calls `mode_set_money('real')`
(Rust's "Use real money?" dialog) and applies the returned state, then `/today`. The
dialog's safe button (`cancelled_by_user`) leaves the user on step 4 with nothing shown;
other errors show Rust's message under the cards. Finish is disabled while a call is
pending. "Skip for now" on steps 2–3 skips step 4 too (money stays as Rust has it:
practice on a new install; no practice account is created, `/practice` then shows its
create state).
- **Coach draft (N5-06)**, step 3 and `/plan`: the order is saved draft, accepted plan, coach
  draft, template (`usePlanStart.ts`, `CoachDraft.tsx`). With the coach on and nothing saved,
  opening the form asks for a draft, and only once per run of the app; saving new About you
  answers allows one more. While it is written: "The coach is drafting your plan. It can take a
  minute." with "Use the starter plan now" (and "Skip for now" on step 3). The starter plan is
  then never replaced by itself: above the form stands "The coach is still drafting your plan.
  You can keep going without it.", then "The coach's draft is ready. Using it replaces what's on
  this page." + "Use the coach's draft". A failure opens the starter plan with "The coach
  couldn't draft a plan, so this is the starter plan. {message}" + "Try again". The badge follows
  `plan.source`, with the disclaimer (§10.13) under the coach's. Every string here but the badges
  is invented. The proposal's `changes` aren't shown.
- **"Choose your practice amount"** (N2-03, `src/features/practice/AmountField.tsx`, shared
  with `/practice`): shown under the cards while Practice is selected, unless
  `paper_get_account` (read on open, only with practice money, since paper commands are
  `blocked` with real money) found an account. Whole dollars in a `$`-prefixed input
  (label read as "Choose your practice amount (dollars)"), default `10000`. Checked before
  Rust: digits only, 1,000–1,000,000, else "Choose a whole-dollar amount from $1,000 to
  $1,000,000." under the input; hint "Whole dollars, from $1,000 to $1,000,000." (both
  invented). Rust's `validation` `details.startingCash` lands under the input too.

### 10.3 Navigation and Today (`/today`, Guided default route)

**Guided side nav**, in order: Today, Discover, Holdings, Trade, Journal, Learn, then a
divider, Practice (only while `money == 'practice'`), Settings. ⌘1…⌘7 follow this order.
The coach is the top-bar ✦ button (§10.9). Routes: `/today` (default in Guided; unknown
paths redirect here), `/discover`, `/holdings`, `/trade`, `/trade/:instrumentId`,
`/journal`, `/learn`, `/learn/:lessonId`, `/practice`, `/plan`, `/welcome`,
`/coach/consent`, `/settings/pro-check`, plus the shared `/instrument/:id` (with the Guided cards, §10.5),
`/settings`, `/connect`, `/unlock`. Pro routes (§4) are not reachable in Guided mode
(they redirect to `/today`); Guided routes redirect to `/portfolio` in Pro.

As built (N1-07): mode state lives in `src/features/shell/modeStore.ts` (Zustand,
`useModeSync()` in `SessionBootstrap` reads `mode_get` on launch and applies every
`mode-changed`: swap nav, `navigate('/today' | '/portfolio', {replace})`). The app shows
"Starting InvestPro…" until `mode_get` answers. If it fails the UI fails closed (review fix
M1): never the Pro shell, but an alert "Couldn't read your mode (Guided or Pro). Try again."
with a "Retry" button (`retryMode()`). Replies carry `epoch`; the store ignores any reply
older than the state it holds, and a `mode-changed` clears order-ticket drafts. Routes are in `src/routes.tsx`: in Guided the Pro paths
are simply not declared (catch-all → `/today`); in Pro the Guided paths fall to the
existing catch-all (`/portfolio`). `/practice` redirects to `/today` with real money.
`/today` (N1-09), `/plan` and `/welcome` (N1-08) are built. Screens later tasks build
(`/discover`, `/holdings`, `/trade`, `/trade/:instrumentId`, `/journal`, `/learn`,
`/learn/:lessonId`, `/practice`, `/coach/consent`) are a heading-only `GuidedPlaceholder`
inside the shell until their task replaces it; `/instrument/:id` and `/settings` are the existing pages.
Keyboard: ⌘1…⌘7 take the first seven items of the whole Guided nav in order, divider
ignored: with practice money ⌘7 = Practice (Settings has no shortcut); with real money
⌘7 = Settings. Pro keeps ⌘1…⌘8 (§8). `navShortcutIndex` in `src/lib/keyboard.ts`.

Today, top to bottom (each card has its own four states, §5):
1. **Health card** — data `plan_health` + `plan-health`. Title by status: "You're on
   track", "Slightly off your plan", "Needs your attention", "No plan yet" (+ "Make my
   plan" → `/plan`), "Can't check your plan right now". Under it up to 3 reasons, phrased
   from `PlanHealthReason.figures`:
   - drift: "Single companies are {now}% of your portfolio. Your plan says {target}%."
   - position_over_limit: "{Name} is {w}% of your portfolio. Your limit is {limit}%."
   - cash_low / cash_high: "Cash is {now}%. Your plan says {target}%."
   - big_move: "{Name} moved {pct} today."
   - earnings_soon: "{Name} reports earnings on {date}."
   - unknown_order: "An order's result isn't confirmed yet. Check Orders."
   - key_expiring: "Your ClearStreet key expires in {n} days."
   - history_short: "InvestPro has only {n} days of prices for {Name}, so some numbers
     aren't shown yet."
   As built (N1-04, Rust; the card is built in N1-09, below): the figures behind each `{x}`
   are drift `{now}` = `nowPct`, `{target}` = `targetPct`, plus `bucket` (`core` |
   `companies`; the drift string above only names single companies; N1-09 added the
   core sentence, see "As built (N1-09)" below); position_over_limit `{w}` =
   `weightPct`, `{limit}` = `limitPct`; cash_low / cash_high `nowPct` / `targetPct`;
   big_move `{pct}` = `changePct` (signed percent, e.g. "-6"); unknown_order `count`;
   key_expiring `{n}` = `days`; history_short `{n}` = `days`. `{Name}` isn't in the
   reason: look it up from `instrumentId` / `symbol`. earnings_soon isn't produced yet
   (IPC.md `plan_health` as-built note). history_short can appear once per holding while
   the closes recorder is new; it is `info` and sorts last.
   A mix bar shows current vs target (three segments, labelled; never colour alone).
2. **Today's brief** (coach) — when enabled: "Get today's brief" (secondary) →
   `coach_daily_brief`; cached answer shown with "Prepared {time} · from your holdings,
   news and events". Coach off: "Turn on the coach to get a short daily summary of your
   holdings." + "Set up the coach" → `/coach/consent`. Disclaimer under it (§10.13).
3. **Needs your attention** — the same reasons as a list with actions ("Review",
   "Rebalance…" (coach), "Open lesson").
4. **Holdings** (plain-language table, `DataTable`): NAME (name, then ticker mono
   `--muted`), WHAT IT IS ("Broad fund: {whatItIs}" from the broad-fund list, else
   "Single company · {sector}" from fundamentals, else "—"), VALUE, GAIN SINCE YOU BOUGHT
   (`Change` with `unrealized_pnl` and `unrealized_pnl_pct`), SHARE OF PORTFOLIO (%,
   with the plan limit marker "over limit" badge `live` when above). Row → `/instrument/:id`.
   Empty: "You don't own anything yet. Find ideas in Discover." + "Open Discover".
5. **Finish your plan** card (only when no plan is accepted): "Finish your plan so Guided
   mode can check your trades." + "Finish my plan".

**As built (N1-09)**: `src/features/today/` (`TodayPage`, `HealthCard` + `MixBar`,
`AttentionCard`, `HoldingsCard`, `PlanCards`, phrasing in `copy.ts`), replacing the `/today`
placeholder. Health and the attention list read `plan_health` (query key
`['plan','health']`, refetched once a minute while Today is open because `plan-health` only
fires on a status/reason change; the Shell's `usePlanHealthUpdates` writes every
`plan-health` into the cache and refetches on `mode-changed`). Core drift (no sentence
above) reads "Broad funds are {now}% of your portfolio. Your plan says {target}%."
`key_expiring` / `history_short` say "1 day" for one. Percent figures are shown as Rust
sends them ("14.2"), with U+2212 for negatives; big_move is signed ("+7%", "−6.1%").
earnings_soon expects `figures.date` (YYYY-MM-DD → "Jan 5, 2027") once Rust produces it.
`{Name}` = "Name (TICKER)": the broad-fund list name, else `get_instrument` `name`, else the
ticker. Card states: loading skeletons; error = `ErrorState` (a failed refetch keeps the last
check visible above it); stale = `LastUpdated` "Checked · …" on the health and attention
cards (stale after 3 minutes) and "Holdings · …" (portfolio poller interval) on the
holdings card; empty = "No plan yet" (health), "Nothing needs your attention right now."
(attention, invented: no sentence above), the holdings empty state above. Each reason in
the list has "Review" (`aria-label` "Review: {sentence}") → `/instrument/:id`
(position_over_limit, big_move, earnings_soon, history_short), `/holdings` (drift, cash),
`/settings` (key_expiring); `unknown_order` has none (Orders is a Pro screen).
"Rebalance…" (as built N5-05, next to "Review", `aria-label` "Rebalance… {sentence}") is on
the drift and cash reasons and opens `/holdings#rebalance`; it asks the coach nothing by
itself. "Open lesson" (as built N6-01, `aria-label` "Open lesson: {lesson title}") shows on a
reason whose idea has a lesson (§10.15 as built). The mix bar has a "Now" row and a
"Your plan" row (only with an accepted plan), each a labelled `role="img"` bar plus visible
percent text. Holdings: CASH rows hidden; SHARE OF PORTFOLIO = `market_value / equity`
(one decimal); "over limit" for a `COMMON_STOCK` that isn't a core fund above the plan's
`positionLimitPct` (10 without a plan), the same rule as Rust. With practice money (as
built N2-03) the holdings card reads the paper account instead and never the real
positions or balances: rows from `paper_get_positions` (each a long `COMMON_STOCK`, as in
Rust's practice plan health; a holding with no quote yet is valued at cost, like
`PaperAccount.marketValue`; GAIN uses `unrealizedPnl` / `unrealizedPnlPct`), SHARE OF
PORTFOLIO against `paper_get_account` `equity`, names from the paper engine until the
instrument lookups answer, age "Holdings · …" against the paper refresh (30 s). No
practice account yet → the empty state. "Finish your plan" uses `plan_get` and links to `/plan`.

**As built (N5-02):** `src/features/today/BriefCard.tsx`; the brief itself is `brief` in
`coachStore.ts`, next to the chat. Only "Get today's brief" and "Refresh" ask.
- `coach-response` events go by `route`: `daily_brief` to the brief, `ask` to the chat. The text
  streams as in the dock (§10.9), with "Stop"; "Today's brief is ready." is read out at the end.
  It keeps arriving while the user is on another screen.
- `{time}` is the local "HH:MM". After it come the answer, sources, thumbs and the disclaimer,
  then "Refresh". The old brief stays until the new one starts, and is back if that fails or is
  stopped. A brief from an earlier New York day isn't shown.
- An account, money, mode or session change, opt-out or key removal stops the running brief and
  clears the card, as it does for the chat.
- At the monthly limit: the cap message and "Open Settings". "Refresh" is disabled; "Get today's
  brief" isn't, because a brief stored today is still free.
- Invented copy: "Today's brief is ready."; the tooltip of "Refresh" "Makes a new brief. It
  counts toward your monthly limit."

### 10.4 Discover (`/discover`)

- Title "Discover". Lead: "Ideas to look into, based on your plan. Nothing here is a
  recommendation."
- **Starter ideas** (cards, each a pre-built screener on the existing engine, shown with
  "Why these filters" lines): "Core: broad funds" (the broad-fund list, no screener),
  "Dividend payers" ("Pays a dividend", "Profitable for the last 12 months", "Large
  company"), "Large, steady companies" ("Market value over $10 billion", "Profitable",
  "Lower price swings than the market"), "Companies you already know" (search box: "Type
  a company you use"). Each card: "See the list" → results.
- **Ask in your own words** (coach, §10.9): input "Describe what you're looking for",
  example placeholder "profitable US tech companies that pay a dividend". Result:
  "Here's how the coach read that:" + one line per filter in plain words + dropped parts
  in an amber callout "These parts couldn't be used:" + "Run search" (primary) /
  "Change filters" (an inline list of the filters, each with a "Remove" button). Nothing
  runs until "Run search".
- **Results**: NAME, WHAT IT IS, PRICE, FITS YOUR PLAN ("Fits", "Would be over your
  limit at $1,000", "Single company"), sorted by plan fit, then market value. Row →
  `/instrument/:id`. Footer: "Results come from ClearStreet's screener. Check the company
  page before you trade."

**As built (N5-03):** `src/features/discover/` (`DiscoverPage`, `ideas.ts`, `fit.ts`,
`FilterEditor`, `Results`, `discoverStore.ts`, `copy.ts`) replaces the `/discover` placeholder.
Only "See the list" and "Run search" call `run_screener`.
- The ideas' filters: `earnings_per_share` (`TRAILING_TWELVE_MONTHS`) > 0, `market_cap` >
  10,000,000,000, `beta` < 1 and `dividend_yield` > 0. Each is checked against the live
  catalog; one it can't run is left out together with its "why" line. **The API spec documents no
  dividend field for the screener.** Without one the "Dividend payers" card reads "Large,
  profitable companies" with "ClearStreet's search can't check for dividends, so this list can
  include companies that don't pay one."; without `beta`, "Large, steady companies" reads
  "Large companies" with "ClearStreet's search can't check price swings, so this list can
  include companies whose price moves a lot." With no usable filter the button is disabled:
  "ClearStreet's search can't run this idea right now."
- "Core: broad funds" lists `guided_broad_funds` ("InvestPro's own list of broad funds. No search
  is run."); funds without an instrument id are left out with "Some funds couldn't be found at
  ClearStreet and are left out." "Companies you already know" is the normal symbol search and
  opens the company page ("Search by name or ticker. The company page explains what it does.").
- In your own words: a teal "SUGGESTED SEARCH" card, with "Run search" off when every filter is
  removed ("There are no filters left, so there is nothing to search for."). Results are titled
  "Your search". "Change filters" is also on the results; "Run search" shows there after a
  change. Coach off: "The coach can turn your own words into a search. You check the filters
  before it runs." + "Set up the coach".
- Results are one page of up to 50 ("Showing {n} of {total}."), the largest first unless the
  coach's search has its own order. Sorting by fit is within that page. Names come from the
  screener's `name` column; without it only the ticker shows (no lookup per row).
- FITS YOUR PLAN uses data the app already has, with the "over limit" rule of §10.3 after
  adding $1,000. "Fits" needs an accepted plan, the holdings, a portfolio value above zero and
  a price for every practice holding; otherwise "Single company", "Broad fund" or "—". Broad
  funds have no company limit. Without a plan the default 10% can still say "Would be over…".
- The list and the suggestion are kept while the app is open (Back finds them) and dropped on a
  mode, money, account or session change. Also invented: "Searching…", "No companies match these
  filters.", "Filters".

### 10.5 Holdings (`/holdings`) and the company page in Guided mode

- `/holdings`: the Today holdings table (§10.3) full height, plus a "Mix" card (current vs
  target bars) and "Rebalance…" (coach, §10.9 proposals).
- `/instrument/:id` in Guided mode keeps the quote block and chart button (§5.5) but hides
  Buy / Sell, and the B / S shortcuts do nothing (no order-ticket draft is created; the
  Guided trade flow is §10.6, N3). As built (N3): Buy / Sell open the Guided trade for
  stocks and funds; for an option, an OSI-shaped symbol, an OTC stock or any other type
  they are hidden, B / S do nothing and the page shows "Not available in Guided mode"
  (view-only, N-4). Every `mode-changed` clears the order-ticket drafts. It adds,
  above them:
  - **"In plain English"** card (coach `coach_company_summary`): sections "What it does",
    "How it makes money", "Biggest risks" (3), "Recent results", "Price compared with
    similar companies" (words only, e.g. "priced higher than most similar companies").
    Each claim has citation chips ("Fundamentals · Dec 9", "News · Dec 8", "Earnings call ·
    Oct 30"). Footer "Prepared {date} · Refresh" + disclaimer. Coach off: the fundamentals
    `description` with "From ClearStreet's company data." For funds on the broad-fund
    list: "What it is: {whatItIs}" first. No "what's inside this fund" (the API has no fund
    data).
  - **"How it fits your plan"** card (Rust, no AI): "You own {value} ({w}% of your
    portfolio)." / "You don't own any." "Buying $1,000 would make it {w2}% of your
    portfolio." + "Your limit is {limit}%." (amber line when over) + same-sector line:
    "You already own {n} other {sector} companies."
  - "Analysts' average target: {price} (from ClearStreet analyst data, {date})" only
    when present; the coach never gives its own target.
  - Buttons "Buy", "Sell" open `/trade/:instrumentId`. Pro-only buttons (Option chain,
    Research) are hidden; Research data feeds the coach card.

**As built (N4-05):** `src/features/market/guided/{PlainEnglishCard,PlanFitCard}.tsx`, below
the quote and above the buttons, then the analysts' target line (`AnalystTarget.tsx`; nothing
when there is no target or it can't be read). Option chain, Research and the "All research"
link are hidden in Guided mode.
- "In plain English": opening the page asks for the summary once per company in each run of
  the app. It is about the company only, so it is the same for every account and kind of money
  and a switch doesn't ask (or pay) again. After that only "Refresh" or "Try again" asks; a
  window focus, reconnect, remount, invalidation or failure never does, because each request
  can cost money. A switch while it is being written ends it: "This summary was stopped before
  it was ready." with "Try again". While loading: "The coach is writing this summary. It can take a minute." On an error
  the message and "Try again" sit above ClearStreet's description. No description: "ClearStreet
  has no description of this company."
- "How it fits your plan": `guided_instrument_fit`, shown with the coach on or off, with the
  PRACTICE badge in practice. Amber comes only from `overLimit`. It is read again every 60 s
  and when the plan, money, account or held quantities change. A failed read shows the error
  with "Retry", never "You don't own any." An unknown portfolio value leaves out the
  percentages and adds "Your portfolio's value isn't known right now, so some numbers are
  missing." The sector line is left out at 0 and reads "1 other {sector} company" at 1.

**As built (N5-05), `/holdings`:** `src/features/holdings/` (`HoldingsPage`, `RebalanceReview`,
`rebalanceStore.ts`, `copy.ts`) replaces the placeholder. Order: the "Mix" card, then the
suggestion, the review or the results, then the holdings table of §10.3 (`useHoldings` is
shared by Today, Holdings and Discover). The mix comes before the table so that "Rebalance…" and
its review aren't below a long list. The rest of the rebalance is in §10.9.

### 10.6 Guided trade (`/trade`, `/trade/:instrumentId`)

A stepper (`aria-label` "Trade steps", "Step {n} of 6: {name}"), Back/Next buttons, one
step per screen, PRACTICE badge or REAL MONEY chip in the header.

1. **What** — "What do you want to trade?" search (stocks and funds only; options and
   OTC results show "Not available in Guided mode"). Side segmented "Buy" / "Sell" (Sell
   only lists what you own).
2. **Why** (required) — "Why are you buying {Name}?" (sell: "Why are you selling?")
   choice list: "It's part of my core plan", "I believe in the company long-term",
   "Rebalancing to my plan", "Someone recommended it", "It's going up fast", (sell) "I
   need the cash", "My reason for owning it changed", "Other" + optional note "Anything
   else? (optional)". For "Someone recommended it": info callout "Tips can be a starting
   point. Check how it fits your plan before you buy." For "It's going up fast": "Prices
   that jump fast can drop fast too. Buying after a big rise is called chasing." For a
   sell: the original buy reasons from the journal ("You bought it because: …").
3. **How much** — "How much?" money input in dollars (default) or "Shares" toggle; sell
   adds "Everything I own". Live gauge (from `guided_plan_order`, re-run on change,
   debounced 300 ms): "About {qty} shares at {price}" · "{Name} would be {w}% of your
   portfolio (limit {limit}%)" bar with the limit and ceiling marks · "Cash left after:
   {cash}". Blocks show as a loss callout with the Rust message; Next disabled.
4. **How** — "How we'll place it" box: "A protected buy: a limit order at {limit},
   a little above today's ask price, for today only. It won't fill at a worse price."
   (sell: "a protected sell … a little below the bid"). Link-button "Change how this order
   is placed" opens: Order type Limit / Market (Market disabled outside regular hours,
   tooltip "Market orders only while the market is open"), Limit price, "Good for" Today /
   Until cancelled. Nothing else.
5. **Coach check** — "Before you decide" list from `coach_pretrade_review`: each fact a
   row with an icon (check `--gain`, triangle `--live`, block `--loss`) and text:
   - fits_plan "Fits your plan's limits." · over_limit "This makes {Name} {w}% of your
     portfolio, above your {limit}% limit." · core_over_target "Broad funds would be {w}%,
     above your plan's {target}% plus 10." · cash_after "You'd have {cash} cash left."
   - earnings_soon "{Name} reports earnings on {date}. Prices often move a lot around
     earnings." · chasing "{Name} is up {pct} today. Buying after a big jump is called
     chasing." · panic_sell "{Name} is down {pct} today and you'd sell at a loss. Some
     people sell after a drop and regret it. Is this part of your plan?" ·
     wash_sale_may "You bought or sold {Name} in the last 30 days. Selling at a loss and
     buying back within 30 days may affect taxes (a 'wash sale'). Check with a tax
     professional." · recent_trade "You traded {Name} on {date}." · day_trade "This would
     be a day trade (bought and sold the same day)." · cool_off "This order is {p}% of
     your portfolio. You'll get a 30-second pause before you can send it."
   Under it, the coach's note (teal-bordered card, restricted renderer, disclaimer). Coach
   off or failed: the facts alone + "Coach unavailable. These checks still apply."
   **As built (N5-01, Rust):** the note has one bullet per check the coach explained, titled by
   the app, then a short summary. The titles (not in the list above, so new strings): "Your
   limits", "Over your limit", "Broad funds over your target", "Cash left", "Earnings soon",
   "Big rise today", "Big fall today", "Possible wash sale", "Recent trade", "Day trade",
   "Large order".
6. **Review and confirm** — the preview in plain words: "{Buy|Sell} about {qty} shares of
   {Name} at up to {limit}" · "Estimated {cost|proceeds}: {amount}" · "Assumes a full fill
   at the limit price. Not a guarantee of fill or final cost." · line "Practice money" /
   "Real money". Cool-off: the button reads "You can send in {n} s" (disabled, counts down
   from `coolOffUntil`, `aria-live` polite every 10 s). Button "Send order…" (primary
   44 px) → real: `submit_batch` (acknowledgment dialog if needed, then the unchanged
   native submit dialog, §6.3) / practice: `paper_submit` (§10.11 dialogs). Results:
   "Order sent." / "Practice order filled at {price}." / "Practice order placed. It fills
   if the price reaches {limit}." / unknown → §5.4's UNKNOWN text. Then "Add a note to your
   journal" (optional) and "Done".
- Live trading off (real): step 6 shows "Turn on live trading to send real orders. Use
  the switch at the top." and the button is disabled (S-2 unchanged).

**As built (N5-05):** preview, expiry, cool-off, live trading off, sending and its results are
in `useOrderReview.ts` and `ReviewControls.tsx`, shared by step 6 and the rebalance review.

**As built (N3-05):** `src/features/trade/` (`TradePage`, `ReviewStep`, `FactList`, `Gauge`,
`copy.ts`, `tradeSchema.ts`, `queries.ts`) replaces the `/trade` and `/trade/:instrumentId`
placeholders. One react-hook-form + zod form across the steps; amounts stay strings
(`compareDecimal`).
- Route: `/trade/:instrumentId?side=buy|sell` preselects the instrument and side. In
  Guided mode the instrument page's Buy / Sell (and B / S) now go there (Pro still opens
  the order ticket); no draft reaches the Pro ticket store from Guided mode. A new route
  starts a fresh trade.
- Header: h1 "Trade" + PRACTICE badge (practice) or the REAL MONEY chip (real). Stepper:
  `<nav aria-label="Trade steps">` with an ordered list (`aria-current="step"`, each item's
  screen-reader text "Step {n} of 6: {name}"), and the current "Step {n} of 6: {name}"
  above the step's h2. Focus moves to the step's h2 on every step change. Back (secondary,
  hidden on step 1 and after a result) / Next (primary, the form's submit button, so Enter
  in a field goes on).
- Step 1: Buy / Sell `Segmented`. Buy: the top-bar `SearchBox` in place (new optional
  `unavailable` prop): options (type `OPTION` or an OSI symbol), OTC venues (`isOtcVenue`)
  and any type other than `COMMON_STOCK` show "Not available in Guided mode" instead of the
  type badge and can't be chosen; after choosing, "Chosen: {Name}" + "Choose something
  else" (focus goes there). A route instrument Guided can't trade shows the same text as a
  loss callout. Sell: a radio list of the current money's long stock holdings (real
  positions or the practice account) "{Name} · {qty} shares"; empty: "You don't own
  anything to sell yet." Next needs a choice.
- Step 2: the choices as radios (the h2 is the fieldset legend). Buy: core plan, long-term,
  rebalancing, recommended, going up fast, Other. Sell (interpretation of the spec's
  "(sell)" marks): "Rebalancing to my plan", "I need the cash", "My reason for owning it
  changed", "Other". The two tips show for a buy only (the "going up fast" one in the
  `live` tone). Sell: "You bought it because: {labels joined by '; '}" from
  `journal_list({instrumentId, money})` Guided buy entries, when there are any. Errors:
  "Choose a reason." / "Use 280 characters or fewer."
- Step 3: unit `Segmented` "Dollars" / "Shares" (+ "Everything I own" on a sell → `{all:
  true}`); switching unit clears the amount. Field "Amount in dollars" (2 decimals) /
  "Number of shares"; "Enter an amount above zero."; "Everything I own" shows "You'll sell
  every share you own." `guided_plan_order` runs **500 ms** after the last change (the
  300 ms above was raised in N3-05: each call reads balances, positions, orders and a
  snapshot) for any change of instrument, side, reason, note, amount, order type, limit or
  TIF; the query key includes the money and the mode epoch. Next is enabled only when the
  plan for exactly the current answers has arrived with no blocks. The summary card keeps
  the previous plan (dimmed, `aria-busy`) while a new one is computed. The gauge line is
  left out when Rust omits `weightAfterPct` (portfolio unknown). Gauge (`Gauge.tsx`): bar
  0 … ceiling × 1.2 (`--accent`, `--live` above the limit, `--loss` above the ceiling),
  marks "Limit {l}%" / "Ceiling {c}%" from the accepted plan (defaults 10 / 35), placed
  with CSS `calc()` on the strings, `role="img"` named "Share of your portfolio after this
  order: {w}%. Limit {l}%. Ceiling {c}%." Blocks: a loss callout (`role="alert"`) with each
  block's Rust message; a plan error shows Rust's first field detail or its message.
  "Checking your plan…" before the first plan.
- Step 4: the box text is the exact protected buy/sell copy while the order is the default
  (LIMIT, no user limit, DAY), with `Term` chips for limit order and ask/bid under it.
  Otherwise: "A limit {buy|sell} at {limit}, {for today only|until you cancel it}. It won't
  fill at a worse price." / "A market {buy|sell}: it fills at the price when it reaches the
  market, {…}. That price can differ from what you see now." "Change how this order is
  placed" is a disclosure button (`aria-expanded`) that stays put; the panel has Order type
  Limit / Market (Market disabled unless the regular session is open, from
  `market-status` / `get_market_status`; the tooltip text also shows as a hint), "Limit
  price" (hint "Leave empty to use the protected price."), "Good for" Today / Until
  cancelled, and "Use the protected order" (resets all three). Blocks show here too.
- Step 5: h2 "Before you decide"; the plan's facts (`FactList`: check `--gain` / triangle
  `--live` / block `--loss`, each icon with an accessible name "Fits" / "Heads up" /
  "Blocks"), "Nothing to flag for this order." when there are none, then the coach's note
  (N5-01, below).
- Step 6: the plan, name and money are frozen on entry; Back drops them and re-plans. The
  preview runs on entry (`preview_batch([plan.draft], planId)` real /
  `paper_preview([plan.draft], planId)` practice; "Getting the preview…"). Card: the review
  line (MARKET: "{Buy|Sell} about {qty} shares of {Name} at the market price", never "at
  up to"), "Estimated {cost|proceeds}: {amount}" from the preview entry's `netAmount`
  (unsigned), the limit or market ("…at the current price.") assumption line, and
  "Practice money" + badge / "Real money". N-5 `acknowledge` adds "This goes above your
  plan's limit. You'll be asked to confirm before it's sent."; `day_trade_third` adds "This
  would be your 3rd day trade in 5 trading days. A 4th would be stopped in Guided mode." A
  rejected entry shows "The order wasn't accepted: {message}". The token expires after 60 s
  (or `expiresAt`) or on `preview-invalidated` → "Preview expired. Preview again." +
  "Preview again". Cool-off: the button reads "You can send in {n} s" (disabled; ticks
  every 250 ms toward Rust's `coolOffUntil`) and a separate polite live region says "You can
  send in 30 s / 20 s / 10 s" (only when the tens change). Send: `submit_batch(token)` /
  `paper_submit(token)` (Rust raises the acknowledgment and confirm dialogs).
  `cancelled_by_user` shows nothing and keeps the preview; `blocked` / `validation` /
  `not_connected` show Rust's message and keep the preview (e.g. the N-6 refusal); any
  other error drops the preview (Send disabled, "Preview again") so nothing is one click
  from being sent twice; `outcome_unknown` adds §5.4's UNKNOWN text.
- Results (`role="status"`, PRACTICE badge in practice): "Order sent." when accepted, "The
  order wasn't accepted: {message}" per rejection, §5.4's UNKNOWN text for unknown orders;
  practice "Practice order filled at {price}." / "Practice order placed. It fills if the
  price reaches {limit}." (a resting MARKET: "Practice order placed. It fills at the next
  price the app sees.") / the rejection. Then "Add a note to your journal" (textarea, "Save
  note" → `journal_add({money, instrumentId, note})`, then "Note saved to your journal.")
  and "Done" (→ `/today`). Journal, paper and plan-health queries are refreshed after any
  send attempt.
- Invented copy (not above): "Choose something else", "Chosen: {Name}", "What you own",
  "You don't own anything to sell yet.", "{qty} shares", "Choose a reason.", "Use 280
  characters or fewer.", the unit and field labels, "You'll sell every share you own.",
  "Enter an amount above zero.", "Checking your plan…", the gauge's name and marks, the
  custom limit / market sentences, "Use the protected order", the limit hint, the fact icon
  names, "Nothing to flag for this order.", "Getting the preview…", "Preview again", the
  acknowledgment and 3rd-day-trade notes, the market review line, the rejected line, the
  resting market practice line, "Save note", "Note saved to your journal.".

**As built (N5-01), step 5:** `src/features/trade/CoachCheck.tsx`. The facts are the plan's own,
so they show at once; Next depends on the plan alone.
- With the coach on, coming to the step asks for the note, once per plan id. Until it arrives:
  "The coach is reading these checks. You don't have to wait for it." The card is titled "The
  coach's note" and has the sources, thumbs and disclaimer of §10.9.
- A plan that is replaced while the step is open or by going Back from step 6 has new checks,
  perhaps for another account. The old note goes away and the new plan isn't sent by itself:
  "These checks are new. The coach hasn't read them yet." + "Ask the coach".
- Off or failed: "Coach unavailable. These checks still apply."; over the monthly limit the cap
  message follows it. Nothing is asked for a blocked plan.
- New consent text (§10.10): also "Reviewing it leaves this trade. You'd start it again."
- All strings but "Coach unavailable…" and the disclaimer are invented.

### 10.7 Practice (`/practice`, Guided practice only)

- Title "Practice" + PRACTICE badge. Lead: "Pretend money, real prices. Nothing here is
  sent to ClearStreet."
- Tiles: PRACTICE VALUE (equity), CASH, GAIN SINCE START (vs starting cash), TRADES.
- Open practice orders (Cancel per row, no dialog), recent practice fills.
- Card "Graduate to real money" (`learn_graduation`): checklist "Accept your plan",
  "Make 5 practice trades with a reason", "Do one rebalance", "Finish the basics lessons",
  each with a tick when done. Note: "This is a suggestion. You decide when you're ready."
  Button "Switch to real money…" (`mode_set_money('real')`).
- "Reset practice account…" (secondary) → native confirm (§10.11), then amount input.
- Note: "Practice cash settles right away. Real trades take a business day to settle."

**As built (N2-03):** `src/features/practice/` (`PracticePage`, `AmountField`, `copy.ts`,
`queries.ts`), replacing the `/practice` placeholder (still redirects to `/today` with real
money). Only `paper_*` commands; nothing here can reach a ClearStreet order endpoint.
- Header: h1 "Practice" + `PracticeBadge`, then the lead.
- Data: `paper_get_account` / `paper_get_positions` re-read every 30 s (the engine values
  holdings from its quote cache) plus every `paper-update` (Shell `usePaperUpdates`, which
  also marks the order and fill lists and `plan_health` stale and announces new fills in
  the live region: "Practice order filled: Bought 4 AAPL at 210.14."). States: skeletons
  while the account loads; `ErrorState` + Retry; **no account** (`null`) → a card "You
  don't have a practice account yet. Choose how much pretend money to start with." with
  "Choose your practice amount" (§10.2, default $10,000) and "Start practising" (primary)
  → `paper_create_account`; the tiles' age is `LastUpdated` "Practice · …" (stale after
  3 × 30 s). Orders and fills cards each have their own skeleton / error / empty states.
- Tiles (`Tile`): PRACTICE VALUE = `equity` (sub-line "Started with {startingCash}"); CASH;
  GAIN SINCE START = `equity − startingCash` as `Change` with the percent of
  `startingCash`; TRADES = filled orders in `paper_list_orders({status:'all'})` ("200+"
  at Rust's 200 cap).
- "Open practice orders" (`DataTable`): ORDER ("Sell 2 AAPL · Limit 215.00 · Until
  cancelled"; "Today" for DAY, "Market" without a limit), PLACED, and a "Cancel" button
  (`aria-label` "Cancel practice order: {summary}") → `paper_cancel_order`, no dialog;
  Rust's error shows above the table. Empty: "No open practice orders."
- "Recent practice fills": TIME ("Dec 10, 10:42:17"), TRADE ("Bought|Sold {SYMBOL}"),
  SHARES, PRICE; the first page (50) only. Empty: "No practice trades yet."
- Reset: `paper_reset_account` takes the new starting cash and raises the native confirm
  itself, so the order is **amount first, then Rust's dialog** (the spec above says confirm
  then amount): "Reset practice account…" (secondary) opens a card "Choose the cash your
  practice account starts again with." + the amount input (prefilled with the current
  `startingCash`) + "Reset" (secondary) / "Don't reset" (ghost). The dialog's safe button
  (`cancelled_by_user`) leaves the form open with nothing shown; success closes it and
  shows "Practice account reset." (`role="status"`).
- No order ticket here: practice orders are placed from the Guided trade flow (§10.6, N3).
  The "Graduate to real money" card is built (N6-03, below).
- Invented copy (not above): the create-state sentence and "Start practising", the amount
  hint and error, "Started with {x}", the two card titles and empty lines, the reset lead,
  "Don't reset", "Practice account reset.", the order summary format, the Cancel label and
  the fill announcement text after "Practice order filled:".

**As built (N6-03, UI):** `src/features/practice/GraduationCard.tsx` (copy in
`src/features/learn/copy.ts` `GRADUATION_COPY`), between the tiles and the open orders, shown
whenever the practice account exists. Reads `learn_graduation` (`['learn','graduation']`,
read again on every `paper-update` and after a lesson is marked done). Each item: a tick when
done (an empty circle when not), the label, a hidden "(Done)" / "(Not yet)" for screen
readers, and Rust's `detail` under it in `--muted`. Then the note and "Switch to real money…"
(secondary) → `mode_set_money('real')`, which raises Rust's "Use real money?" dialog; the
safe button (`cancelled_by_user`) shows nothing, other errors show under the card, success
stores the new mode (the `/practice` route then goes to Today). The button never waits on the
list: it works while the list loads, after an error, and with items left (a suggestion, never
a gate). States: skeleton rows; `ErrorState` + Retry inside the card.
- The second item reads "Make 5 practice trades with a reason"; Rust counts 5 filled practice
  orders (IPC.md N6 decisions).
- Invented copy: the lead "Some things to try with pretend money first." and the hidden
  "Done" / "Not yet".

### 10.8 Journal (`/journal`)

- Title "Journal". Lead: "Why you made each trade, and what you learned."
- Filter segmented: All / Practice / Real. List newest first: date, "Bought|Sold
  {Name}", reason label, outcome badge (SENT info, FILLED gain, NOT SENT neutral,
  CANCELLED neutral, UNKNOWN live), PRACTICE badge for practice entries. Expand: the
  facts shown at the time, the coach note at the time (plain text), price and amount,
  plan version, "What happened next?" textarea (`journal_update` `outcomeNote`, "Save").
- "Add a note" (`journal_add`).
- Card "Monthly review" (coach, N6): "Review {Month}" for finished months →
  `coach_monthly_review` (streamed). Tone rule: learning, never a grade (§10.13).
- Holding rows with big moves or earnings show "Revisit why you bought it" →
  `coach_thesis_revisit`.
  As built (N6-02, Rust strings): "You can review a month once it has ended." and "There's
  nothing in your journal from that month." (`details.month`); the revisit's "There's no
  reason saved for this one yet." is IPC's.
- Empty: "No trades yet. Your reasons will show up here after your first trade."

**As built (N3-05, without the coach parts):** `src/features/journal/` (`JournalPage`,
`copy.ts`) replaces the `/journal` placeholder.
- Header: h1 "Journal" (+ PRACTICE badge with practice money) and the lead. Filter
  `Segmented` (`aria-label` "Show") All / Practice / Real → `journal_list({money})`; 50 per
  page with "Show more" (the next page token). "Add a note" (secondary) opens a card with
  "Your note" + "Save" / "Cancel" → `journal_add({money, note})` (money: the filter's, or
  the current money under All), then "Note added."; Rust's `details.note` shows under the
  field.
- Rows (newest first, as Rust returns them): a disclosure button (`aria-expanded`) with the
  date ("Dec 10, 2026"), "Bought|Sold {Name}" (name from the instrument, else the symbol)
  or "Note" + the note's text, the reason label, the outcome badge (as above) and the
  PRACTICE badge. Expanded (a named region): "Your note: {reasonNote}", "Checks at the
  time" (the same fact sentences and icons as §10.6 step 5; "No checks were shown."),
  "Coach note at the time" (`coachSummary` as plain text, never parsed), "Price at the
  time: {price} · {qty} shares · Amount: {amount}", "Plan version {n}", and "What happened
  next?" + "Save" → `journal_update(id, {outcomeNote})` only, then "Saved."; Rust's
  `details.outcomeNote` shows under the field. A note entry expands to its text.
- States: skeletons, `ErrorState` + Retry, the empty sentence above.
- N5-06: under "Your note: …", "The coach read your note as: {reason label}" when the entry has a
  `reasonTag` (invented). The tag `other` says nothing new and isn't shown.
- Invented copy: "Show", "Note", "Your note", "Cancel", "Saved.", "Note added.", "Show
  more", "Checks at the time", "No checks were shown.", "Coach note at the time", "Your
  note: …", the price/amount line, "Plan version {n}".

**As built (N6-02, UI):** `src/features/journal/{MonthlyReviewCard.tsx,months.ts}`,
`src/features/holdings/{Revisit.tsx,revisitRule.ts,revisitStore.ts}`.
- "Monthly review" card, between the filter / "Add a note" and the list. A "Month" select of the
  finished New York months of the entries the page has loaded **for the money in use** (newest
  first; the current month never), then "Review {Month}" ("Review November 2026") →
  `coach_monthly_review(month)`. It works like Today's brief: only the button asks; a stored
  review shows at once with "Review of {Month} · prepared {date}"; a new one streams as plain
  text from `coach-response` events with `route: 'monthly_review'` (the chat's and the brief's
  never mix in), with the "working" line and Stop; Rust's errors and a refusal show under it;
  then "Refresh" (`refresh: true`, off at the limit) keeps the old review until a new one is
  done. The review lives in the coach store (`review`), so leaving the Journal neither stops it
  nor asks again, and a money, account, mode or session change cancels and clears it. While it
  runs the select is off. Picking another month hides the review; picking it again shows it.
  At the limit: the cap line and "Open Settings"; a stored review still opens. Coach off:
  `CoachOff` with the sentence below. Disclaimer always.
- Scope: when the filter isn't the money in use, "Reviews cover only your {practice|real-money}
  trades."; when it shows only the other money there are no months to choose, and it adds
  "Show All or {Practice|Real} to choose a month.". Months come only from loaded pages, so a
  month older than the last loaded page shows after "Show more".
- "Revisit why you bought it" is on Guided `/holdings` rows (not on the Journal): a
  full-width row under the holding row (not clickable, so it never opens the company page),
  shown only while the coach is on. Rule (IPC.md N6 decisions), all with exact decimals: a day
  move of at least 5% either way (`instrument_price` against `closing_price`, as Rust's
  `big_move`; else `daily_unrealized_pnl_pct`; or a `big_move` plan-health reason), or
  `unrealized_pnl_pct` at least 20% either way, or an `earnings_soon` plan-health reason dated
  0 to 7 New York days ahead (the only earnings date the screen has; Rust doesn't produce it
  yet); and a `BUY` trade entry for the instrument in the money in use (`journal_list({
  instrumentId, money })`, read only for rows that moved enough; the first page, newest 50).
  The press calls `coach_thesis_revisit` once; "The coach is reading why you bought it. It can
  take a minute." while it runs; then the answer (`Answer`: RichText, sources, feedback,
  disclaimer) and "Dismiss". Errors, the `blocked` "There's no reason saved for this one yet."
  included, show under the button with the request id; the button stays for another try. At
  the limit the cap line and "Open Settings" replace the button. Answers are kept per
  instrument in memory and dropped (a reply on its way too) whenever the coach is cleared.
- Invented copy: "Month", "The coach can look back at a finished month of your trades and
  describe your habits." (coach off), "You can review a month once it's over and has trades in
  your journal." (no finished month), the two scope sentences above, "Review of {Month} ·
  prepared {date}", "Makes a new review. It counts toward your monthly limit." (Refresh's
  title), "Your monthly review is ready." (announced), "The coach is reading why you bought it.
  It can take a minute.", "Why you bought {Name (SYMBOL)}" (the accessible name of the part
  under a row).

### 10.9 Coach dock

- The top-bar ✦ button in Guided mode is "Coach" (`aria-label` "Open the coach",
  ⌘J / Ctrl+J). Same dock geometry and resize as Omni (§5.8), header "Coach" with a teal
  ✦ (`--coach`) and, when Omni is entitled, tabs "Coach" / "Ask ClearStreet Omni" (the
  existing Omni panel, unchanged).
- Not set up: "The coach explains numbers, terms and how trades fit your plan. It uses
  Claude, an AI from Anthropic, with your own API key." + "Set up the coach" →
  `/coach/consent`.
- Suggested questions per screen (chips, max 3): Today "What changed in my holdings
  today?", "Am I on track with my plan?"; instrument "What does this company do?", "Why did
  this move today?", "How would this fit my plan?"; trade "Is this a lot of risk for
  me?"; journal "What patterns do you see in my trades?"; learn "Explain this in simpler
  words."
- Messages: user bubbles as Omni's; coach answers left, rendered with §10.12, each
  followed by citation chips, "Answered by {model}" (only after a fallback), "Was this
  helpful?" thumbs (local `coach_feedback`) and the disclaimer line. While streaming:
  plain text + "Looking up {tool}…" line + "Stop" (`coach_cancel`).
- **Proposal cards** (teal border `--coach-line`, bg `--coach-soft`), each through
  `coach_proposal_to_drafts` (N-10) where it makes orders:
  - "SUGGESTED ORDER" (order line mono) → "Open in trade": `/trade/:instrumentId` prefilled
    at step 3 (reason preset to the user's choice at step 2; nothing skipped).
  - "SUGGESTED REBALANCE" (one mono line per order) → "Review orders": `/holdings`
    "Rebalance review" panel = a batch preview (`preview_batch` or `paper_preview` with all
    drafts; rows READY / REJECTED as §5.4; not-added lines "Not added: {SYM} — {message}"),
    then "Send {n} orders…" → the normal gate (acknowledgment, cool-off, one native dialog
    listing every order). Journal reason `rebalancing`.
  - "SUGGESTED ALERT" → "Review alert" (alert form prefilled, saved only by the user).
  - "SUGGESTED SEARCH" → "Open in Discover" (filters shown, not run).
  - "SUGGESTED PLAN CHANGE" → "Review change" (`/plan` with the draft).
  Footnote on every card: "The coach only suggests. Nothing happens until you review and
  confirm."
- Errors: "Coach unavailable. Try again in a moment." / cap: "You've reached this
  month's coach limit of {cap}. Change it in Settings." / refusal: "The coach can't help
  with that one." / cut off: "The coach's answer was cut off. Try a shorter question." /
  too long: "The coach's answer was too long to show. Try a shorter question."
- Composer: textarea "Ask the coach" (2→6 rows), send 44 px `aria-label` "Send
  question", footer spend meter "This month: {spent} of {cap}" (12 px `--muted`; `--live`
  at ≥ 80 %).

**As built (N5, Rust texts of the proposals).** No "SUGGESTED ORDER" card: the coach proposes
no single orders (IPC.md). `lines` read "SELL 5 AAPL". Strings the spec didn't have:
"Unsupported suggestion.", "This suggestion has expired. Ask the coach again.", "These orders
don't match the suggestion. Ask the coach again.", "This trade wouldn't bring you closer to
your plan.", "This would put {SYM} above your limit of {n}% for one company.", "Couldn't check
which of your holdings are broad funds. Try again.", "Type what you're looking for.", "Use 500
characters or fewer.", "Include the price or percent the alert should use, like $180 or 5%.".
Review fixes: `lines` read "SELL 5 AAPL · Apple Inc." (ClearStreet's name; none when it has only
the ticker; OSI symbols untouched), and also invented: "You already have an open order for
{SYM}. Wait until it fills, or cancel it first.", "You don't own {SYM}, and it isn't on the
broad-fund list. A rebalance only buys those.", "Couldn't value your open order for {SYM}. Try
again.", "Couldn't tell which instrument one of your open orders is for. Try again.", "{SYM}: This
trade wouldn't bring you closer to your plan.", "These orders may already have been sent. Check
your holdings, then ask the coach again.", "Say whether you mean a gain or a loss: write a loss
with a minus sign, like -$500, and a gain like +$500.".

**As built (N4-04, without proposal cards, N5):** `src/features/coach/` (`CoachDock`,
`CoachPanel`, `coachStore.ts`, `queries.ts`, `copy.ts`) in `src/features/omni/DockFrame.tsx`,
which Omni's dock shares. Pro keeps the Omni dock and makes no coach calls.
- The conversation lives in memory only. The dock is cleared only when Rust clears too: when
  the account, money or mode changes, the session ends or the coach is turned off. The same
  account connecting again clears nothing, so a running answer keeps its "Stop". Wherever the
  screen clears on its own, it first stops the running answer.
  A `validation` error from `coach_ask` starts a new conversation with the next question.
- Streamed text is plain and outside the live region; screen readers hear only status changes
  ("Getting an answer…", "The coach answered."). Esc closes an open tooltip first, then the
  dock.
- "Stop" ends the turn and keeps the text so far, with "Stopped. This answer still counts
  toward your monthly limit." An error also keeps the text; a refusal removes it.
- Citation chips are inline and repeated in a "Sources" row. The disclaimer is under each
  answer and in the footer.
- In the mock build a line at the top of the chat says "Fake coach (mock build). Answers don't
  come from Claude."
- Over the limit the cap message shows with "Open Settings", and questions can't be sent.
- N5: the suggested questions are `Suggestions.tsx`. What every coach surface shares (the
  finished answer, the "Stop" line, the disclaimer, the coach-off state) is in `CoachParts.tsx`.

**As built (N5-04), alerts in words:** `src/features/alerts/AlertInWords.tsx`. `/alerts` is a Pro
screen, so this is in the dock: a switch "Ask a question" / "Set an alert" (accessible name "What
to do with the coach"), always shown. Field "Describe your alert", placeholder
"tell me if Apple drops below $180", button "Ask the coach". "Review alert" opens the normal alert
form (§5.6) prefilled, in one column; only "Save alert" saves. Then "Alert saved: {SYM} ·
{condition} · {repeat}".
- **"Your alerts"** (`YourAlerts.tsx`), below it: every saved alert, also ones made in Pro, as
  "{SYM} {condition} · {repeat}", the status badge, "Turn off" / "Turn on" and "Delete", with the
  wording, commands and native delete dialog of §5.6 (shared in `AlertControls.tsx`; keeping the
  alert shows nothing), then the §5.6 line about alerts running only while the app is open.
  Empty: "No alerts yet. Get notified when a price or P&L crosses a line." A failed read shows
  the error with "Retry" above the last list.
- The card shows ClearStreet's name under the rule (not when it is only the ticker).
- P&L alerts are checked against the real account's positions whatever the money. With practice
  money the card (for a P&L alert), each P&L row of "Your alerts" and the alert form's P&L hint
  say "P&L alerts watch your real account's holdings, not your practice money." (invented).
- Alerts run without the coach, so the switch and the list also work with the coach off, over its
  limit or failing; only the field gives way to "Set up the coach", the limit message or the
  error. The list makes no coach call. An alert can't be edited here: delete it and make a new
  one.

**As built (N5-05), rebalance:** `src/features/holdings/`.
- "Rebalance…" ("The coach suggests orders that bring you closer to your own plan.") calls
  `coach_rebalance` once per press. While asking: "The coach is comparing your holdings with
  your plan. It can take a minute." Coach off: "The coach can suggest orders that bring you closer
  to your own plan. Nothing is sent until you confirm." + "Set up the coach".
- The card has "Dismiss"; without lines it has no "Review orders". An expired suggestion (a
  `validation` error) is dropped with Rust's message; other errors keep it.
- The review makes one preview with every draft and the proposal id as plan id, for the money in
  use when it opened. The button counts the READY rows. No drafts: "None of these orders can be
  placed right now." and no preview. A block (N-rules) fails the whole preview, as in §10.6, and
  shows Rust's message; one order can't be taken out.
- Each READY row shows ClearStreet's name under the order (not when it is only the ticker) and
  the facts Rust computed for that order with the Guided trade's fact list (label "What to know
  about {SYM}", invented); they are the facts the journal records.
- After a send: "Rebalance results", orders grouped by what happened to them, until "Done". An
  error that may have sent something closes the review, drops the suggestion and shows the
  results with "Some of these orders may have been sent. Check your holdings before you go on.";
  Rust refuses new drafts or previews of that suggestion.
- A refusal (nothing sent) that arrives after the user left the page is kept: coming back shows
  it in "Rebalance results" (`role="alert"`) with "Nothing was sent." (invented) and "Done".
- Leaving the page closes the review and keeps the suggestion. Leaving during a send keeps the
  result ("Your orders are being sent…"); a second rebalance can't start until it is back. A mode,
  money, account or session change drops the suggestion and the review, but never the result of
  orders on their way.

The suggestion cards share `coach/{suggestion.ts,SuggestionCard,AskInWords,CoachGate}`. A question
costs money, so nothing asks on opening a screen, focus or retry. Every card also has the
disclaimer.

### 10.10 Coach consent, key and settings

**Consent screen** (`/coach/consent`): title "Turn on the coach?". Body: "The coach sends
some of your information to Anthropic, the company that makes Claude, to answer your
questions. Here is exactly what is sent:". Two lists (from `coach_consent_text`):
- "Sent when it's needed for an answer": "Your plan and your About you answers: goals, time
  frame, experience, comfort with risk, emergency fund, debt, your limits, and how your
  holdings compare with your plan", "Your holdings: names, tickers, number of shares, value,
  average cost, today's change and share of your portfolio (real or practice)", "Your cash and
  portfolio value: now and, with real money, on past days", "Your journal: dates, what you
  bought or sold, your reasons, outcomes and your notes, for any question that needs them",
  "A trade you're preparing or just sent: what you would buy or sell, how much, the price, your
  reason and note, and the app's checks of it", "Prices, company data, news, events, analyst ratings and earnings calls: for the companies
  and funds involved or found in a search", "Your question: or what you type for a search or
  an alert, with your earlier questions and the coach's answers in the same conversation", "Where you are in the app: the screen, the
  company, word or lesson on it, today's date, and whether you use practice or real money",
  "The app's own word list, lessons and list of broad funds".
- "Never sent": "Your ClearStreet API key", "Your Anthropic API key, except to Anthropic
  as the sign-in for each request", "Your account number or name, unless you type it yourself
  in a question, note or plan", "Anything while the coach is off".
- Then: "Anthropic's own terms and data rules apply to what is sent. The coach is
  educational, not investment advice, and it can be wrong." Link-styled text (plain,
  not a link) "anthropic.com/legal".
- Step 2 on the same screen, "Your Anthropic API key": password input "Anthropic API
  key", hint "Create one at console.anthropic.com, for a single workspace. It's stored in your
  system keychain and never shown again." (Linux fallback: plus "Passphrase" input.) Errors:
  "That Anthropic key was rejected." / a key for the whole organization "This key covers your
  whole Anthropic organization. Create one for a single workspace and paste that instead." /
  network "Couldn't reach Anthropic. Check your connection and try again."
- "Monthly limit" money input, default "$10.00", allowed $1.00–$100.00 (OQ-3), hint "The coach
  stops for the rest of the month when it reaches this. Choose $1 to $100." Out of range:
  "Enter an amount from $1 to $100."
- Under it: "Asked for without a button press (each counts toward the limit):" and a list "the
  note when the trade check opens", "a plan draft when an empty plan form opens", "the summary
  on a company page", "reading the note of a trade whose reason is "Other"". It is screen text,
  not part of `coach_consent_text`, so it needs no new consent version.
- Buttons "Turn on the coach" (primary; `coach_consent_accept` then `coach_set_key`) /
  "Not now". Mock build line: "Mock build: answers come from a fake coach, not Claude."

**Settings → card "Coach"** (after Omni): status "Coach: On|Off", "This month: {spent}
of {cap}" + bar, "Monthly limit" input, per-route model selects (label "Model for
{route label}", options "Claude Opus 5.5", "Claude Sonnet 5.5", "Claude Haiku 5.5", with "(default)"
after the route's default model: Haiku for Explain a term, Find stocks in words, Alert in
words and Tag trade reason; Opus for the rest), "Replace key…", "Remove key…" (native confirm), "Turn off the coach" (opt-out),
"Review what's sent" → consent screen. Hint: "Usage is counted from Anthropic's replies.
Your Anthropic bill is the final word."

**As built (N4-04):** `src/features/coach/{ConsentPage,KeyFields}.tsx` and
`src/features/settings/CoachCard.tsx` (Guided only, `/settings#coach`).
- The order is consent, key, limit. Each step can be retried after a failure without repeating
  the ones that worked. With a key already saved, the key input is replaced by "Your Anthropic
  API key is already saved." Opened while the coach is on, the screen is titled "What the coach
  sends" and has only "Done".
- The key is held only in the input's local state (never a store, query or mutation) and is
  cleared on success and on leaving. "Passphrase" appears only when Rust asks for it, and the
  hint then says the key is in an encrypted file, not the keychain.
- New consent text (N5): an older accepted version turns the coach off until the user accepts the
  new one. The dock, Today's brief card, the Settings card and step 5 of a trade then say "The
  consent text changed. Please review it again." with "Review what's sent", instead of "Set up
  the coach", and the consent screen says it too. It leads back to the screen it was opened from.
- If only the limit fails, the coach stays on: "The coach is on, but your monthly limit wasn't
  saved. {message}".
- If turning off or removing the key can't be saved, the coach is still off until the app
  closes, and the card says: "The coach is off, but the app couldn't save that. It may be on
  again after a restart. If it is, turn it off again." or "The coach is off, but the app
  couldn't delete your key. It may be on again after a restart. If it is, remove the key
  again."

### 10.11 Mode switch, Pro check and native dialog copy

**Settings → card "Mode"** (first card in Guided mode, before Safety): "You're in Guided
mode with {practice|real} money." Buttons: "Use real money…" / "Use practice money",
"Turn on Pro mode…" (disabled with the blocker text "Accept your plan first." / "Pass the
Pro mode check first." + "Take the check"). Once Pro was unlocked (`proUnlockedAt` set; free
switching, user decision 2026-12-10) the blockers and the check are gone and the card
shows a plain "Switch to Pro mode" button (still the native dialog). In Pro mode the card
reads "You're in Pro mode." + "Back to Guided mode" (no dialog).

**Pro mode check** (`/settings/pro-check`, in-window): title "Pro mode check". Lead:
"Pro mode has every order type and no Guided limits. Answer these to turn it on." Five
static questions (`mode_pro_check_questions`), e.g. "A limit order to buy at $50…" (fills
at $50 or less), "Selling short means…", "Buying on margin means…", "A stop order…",
"An option can expire…". Result: "All correct. You can turn on Pro mode." / "{n} answers
need another look." (wrong ones marked, retry anytime).

As built (N1-07): `src/features/settings/ModeCard.tsx` and `ProCheck.tsx`, through
`ipc.ts` (`modeSetMoney`, `modeSetPro`, `modeSetGuided`, `modeProCheckQuestions`,
`modeProCheckSubmit`). The card is the first card in Guided mode and the last card in Pro
mode (after About), `id="mode"`, hidden until `mode_get` answers. The disabled "Turn on
Pro mode…" is described by the first blocker line; "Take the check" (ghost, →
`/settings/pro-check`) shows whenever `check_not_passed` is a blocker. The safe dialog
button (`cancelled_by_user`) shows nothing; other errors show under the card. Copy not
fixed above, chosen in N1-07: the submit button "Check my answers", the per-question
marker "Needs another look." (the group gets `aria-invalid`), the link "Back to Settings"
(→ `/settings#mode`), and the singular "1 answer needs another look.". A pass re-reads
`mode_get` (Rust emits no event for it) so the card's blockers update.

**Native dialogs** (Rust, `tauri-plugin-dialog`; safe button first per S-4):
As built (N1-03, `mode.rs`): "Turn on Pro mode" and "Use real money" exactly as below
(the account reads `Margin ••••9816` / `Cash ••••2070`, or just `••••9816` when the
subtype is unknown, as in §6.3). The Pro check's five questions are in
`src-tauri/resources/pro_check.json`. The Settings card and the check screen are N1-07.
- **Turn on Pro mode** — Title `Turn on Pro mode?`, message `Pro mode shows every order
  type and turns off Guided limits: no checks against your plan, short selling and
  options allowed where your account permits. Pro mode uses real money in account
  {Margin|Cash} ••••{last4}. Live trading will be turned off. You can go back to Guided
  mode with one click.` (just `••••{last4}` when the subtype is unknown; no selected
  account → `not_connected`, no dialog; user decision 2026-12-10), buttons `Stay in Guided` / `Turn on Pro mode`.
- **Use real money** — Title `Use real money?`, message `Trades will go to ClearStreet
  and use real money from account {Margin|Cash} ••••{last4}. Guided limits still apply and
  every order needs its own confirmation.`, buttons `Keep practising` / `Use real money`.
- **Go above your plan's limit** (N-5; before the submit dialog) — Title `Go above your
  plan's limit?`, message `This makes {SYM} {w}% of your portfolio. Your plan's limit is
  {limit}%.` (core: `Broad funds would be {w}% of your portfolio. Your plan's target is
  {target}%.`) blank line `You can change your limits in your plan.`, buttons `Keep within
  plan` / `Go above limit`.
- **Practice order** (`paper_submit`) — Title `Send {n} practice order(s)?`, message
  `PRACTICE MONEY: nothing is sent to ClearStreet.` blank line, one line per order (as
  §6.3), blank line `Est. cost|proceeds  ${x}`, buttons `Cancel` / `Send practice
  order(s)`.
- **Reset practice account** — Title `Reset practice account?`, message `All practice
  orders and holdings will be deleted and your practice cash set back. Your journal is
  kept.`, buttons `Keep account` / `Reset`.
- As built (N2-02, `paper/engine.rs` `practice_dialog_copy` / `reset_dialog_copy` /
  `acknowledge_dialog_copy`, raised from `commands/paper.rs`): "Practice order", "Reset
  practice account" and "Go above your plan's limit" exactly as above. "Practice order"
  uses the singular/plural per `{n}`; the estimate line is `Est. cost  $x` for a net buy
  and `Est. proceeds  $x` for a net sell. The "Go above" message is the N-5 gate's text
  (N3 supplies it; N2-02 has a no-op rules hook). As built (N3-02): the copy constants are
  `guided::rules::ACK_*` and the message `Acknowledgment::message` (company or core
  variant exactly as above); `submit_batch` (real, Guided) raises the same dialog before
  the §6.3 submit dialog; its answer is audited as `guided_ack` (`ok` / `declined`, real
  and practice). Safe button → `cancelled_by_user`; for
  reset the decline is audited as `dialog_declined`, a confirmed reset as `paper_reset`.
- **Remove the coach key** — Title `Remove the coach key?`, message `The coach turns off
  until you add a key again. Your Anthropic account isn't changed.`, buttons `Keep key` /
  `Remove key`.
- Submit (real, Guided): the §6.3 "Submit batch" dialog unchanged, with one extra line
  before the footer: `Guided mode · reason: {reason label}`. As built (N3-04,
  `safety/submit.rs` `submit_dialog_copy_guided` / `guided_reason_line`): shown when the
  batch was previewed with a `guidedPlanId`, as its own paragraph between `BP after  $y`
  and the `Assumes a full fill…` footer (blank line before and after); `{reason label}` is
  the §10.6 step-2 choice text (`TradeReason::label`, e.g. "It's part of my core plan",
  "Other"). A Guided batch without a plan (e.g. "Send again") and Pro batches show the
  dialog unchanged.

### 10.12 Restricted renderer (coach answers, plan summary, lessons)

Our own component `RichText` (`src/components/RichText.tsx`; no Markdown library, OQ-2).
Input is plain text; it supports only:
- Paragraphs (blank line), line breaks.
- `**bold**`, `*italic*` (no nesting beyond one level).
- Bullet lists (`- ` at line start) and numbered lists (`1. `), one level.
- Headings `### ` only (rendered 15/600, a section title).
- `{{fig:<id>}}` → the `Figure` from `CoachAnswer.figures`, formatted with §2's
  functions in `--font-num` with a dotted underline and tooltip "{label} · {source} ·
  {asOf}". Unknown id → nothing.
- `[[c:<id>]]` → a citation chip ("{label} · {date}", 11 px `--muted`, `--s2` pill,
  focusable, tooltip with the source). Unknown id → nothing.
- Unverified spans (C-5) → dotted `--live` underline, tooltip "Not checked against your
  data".
Everything else is literal text: no links (URLs are plain text), no images, no HTML, no
code blocks, no tables. React escaping only; never `dangerouslySetInnerHTML`. While
streaming, text is shown raw (no parsing) and re-rendered once on `done`.

**As built (N4-04):** `RichText` (props `text`, `figures?`, `citations?`, `unverified?`,
`streaming?`, `className?`; the shapes of `CoachAnswer`) over our own linear-time parser
`src/components/richTextParser.ts`. Used by the coach dock (§10.9) and the "In plain English"
card (§10.5). The plan summary only appears in its edit textarea on `/plan` (§10.2), and the
lesson screens come later. A tooltip near the right edge moves left so it isn't cut off.
- Emphasis: italic inside bold or bold inside italic, no deeper. Markers must hug their text
  and sit at a word edge, so "2*3*4" and "5 * 3" stay as typed; runs of four or more
  asterisks and markers without a partner are literal. Emphasis may cross a line break but
  not a paragraph.
- Lists: items separated only by blank lines are one list; a numbered list starts at its
  first number; an indented item is literal. `### ` is an `<h3>`.
- Ids are at most 128 characters; a longer or unfinished token is literal. A block left empty
  by unknown ids isn't rendered.
- `unverified` spans are read as UTF-16 code units (JavaScript string indexes) of `text`;
  out-of-range spans are clamped or ignored.
- Figures, chips and unverified spans are all focusable; the tooltip opens on hover and focus
  and closes on Esc, like §10.16. Figures keep §2's sign rules (`pct` / `pctRaw` always show
  a sign). A chip's tooltip is the source. Dates
  are "YYYY-MM-DD"; a figure's `asOf` timestamp adds the local "HH:MM".
- News chips are labelled "{publisher} · {date}" ("News" without a publisher), never with the
  headline: a headline such as "Buy this stock now" would look like the coach's words. The
  tooltip is `News · The article's own headline: "{headline}" · {newsUrl}`, all plain text.
- Invented copy, the {source} names: "Your holdings", "Your balances", "Your plan", "Your
  About you answers", "Market quote", "Company data", "News", "Earnings call transcript",
  "Analyst ratings", "Company events", "Your journal", "Lesson", "Glossary", "Your portfolio
  history", "Your practice account".

### 10.13 Advice-language rules (D-N2: the user and family/friends)

Applies to **every coach prompt, coach answer, lesson, Guided string and notification**.

- The coach is **educational and plan-relative**. It explains what something is, how it
  fits or doesn't fit *the user's own plan*, and what the trade-offs are.
- **Banned instructions**: "you should buy", "you should sell", "you should invest", "I
  recommend", "I'd recommend", "my recommendation", "buy now", "sell now", "act now", "don't
  miss".
- **Banned claims**: "guaranteed", "can't lose", "risk-free", "sure thing", "will go up",
  "will go down", "will rise", "will fall", "price target" (as the coach's own), "best
  stock", "safe investment", "you can't go wrong", "get rich".
- The **lint** (our own copy, lessons, prompts) refuses every phrase above, whatever is around
  it; case-insensitive, whole words.
- The **runtime scan** of coach answers (SAFETY.md C-8, `coach/advice.rs`) treats the two lists
  differently and knows many more forms than these:
  - An instruction is always removed, whatever else the sentence says, so "It's not
    guaranteed, but you should buy it." goes. Also removed: words in between ("You should
    definitely buy"), "I'd buy", "Consider buying", "It's a good time to buy", "You should
    hold", "is a strong buy" and an order such as "Buy AAPL today.", with links, emphasis or
    look-alike letters too. It becomes "[Removed: the coach doesn't give buy or sell
    instructions.]".
  - A claim is removed unless the sentence denies it ("Returns are not guaranteed."), makes it
    conditional ("If rates rise, bond prices will fall."), says nobody knows, or uses a fixed
    term ("the risk-free rate"). It becomes "[Removed: this sounded more certain than anyone
    can be about investing.]".
  - Descriptions stay: "When you buy a share, you own a small part of the company.", "Analysts
    rate it a strong buy" with its source, "You shouldn't buy something only because a friend
    did."
- **Use instead**: "Here's how {Name} fits your plan…", "Your plan says…", "Some
  investors…", "One thing to consider…", "This is above your limit because…", "Nobody
  knows where prices go next."
- No personal financial, tax or legal advice: tax notes say "may" and "check with a tax
  professional".
- Uncertainty is stated: when data is missing or short, the coach says so.
- Reviews are about habits, never grades ("3 of your 4 sells happened on down days",
  not "you panic").
- **Disclaimer on every coach surface** (dock footer, every coach card, the brief, the
  pre-trade note, the monthly review, the plan draft, Discover's NL search), 12 px
  `--muted`: "Educational only, not investment advice. The coach can be wrong; check the
  numbers and sources." The company card adds "Not a recommendation to buy or sell."
- Lessons and the plan template follow the same rules.

### 10.14 Pre-share review checklist (before a build is shared with anyone)

Do every item, in order, and record the date in `docs/notes/pre-share-review.md` (one
section per shared version). A failed item blocks sharing.

1. `pnpm test` includes the advice-language lint (UI strings, lessons, prompt files): it
   passes with zero banned phrases.
2. The golden-set evals pass on the fake (`cargo test coach_eval`).
3. The manual real-model eval (`TESTING.md` §7.5) was run on this build's prompts with
   the user's key, and its advice-language category has no failures; the user read the
   transcripts.
4. Every coach surface shows the §10.13 disclaimer (walk through each: dock, brief,
   pre-trade, company card, monthly review, plan draft, NL search, proposals).
5. The consent screen lists exactly what the request builders send (compare
   `coach_consent_text` with `coach/context.rs`).
6. Lessons: every lesson was read and approved by the user (D-N7) since its last change.
7. The broad-fund list was re-checked (symbols still exist, names right).
8. The recipient uses **their own** ClearStreet account and **their own** Anthropic key;
   no key is ever shared or bundled.
9. The build starts in Guided + Practice for a new user (N-8 first run).
10. A short note to the recipient says: InvestPro is a hobby project, not a licensed
    adviser; the coach is educational; real orders are their own decisions.

### 10.15 Learn (`/learn`, `/learn/:lessonId`)

- Title "Learn". Lessons (static, AI-drafted and user-reviewed, D-N7), 3–5 minutes each,
  grouped "Basics", "Placing orders", "Risk", "Taxes basics". First set: "What is a
  stock?", "What is an index fund?", "Why spread your money out (diversification)",
  "Limit vs market orders", "What happens on an earnings day", "What drops feel like (and
  what people do)", "Taxes basics: short vs long-term gains", "What is a wash sale?".
- Lesson page: title, "{n} min read", body (§10.12), a 2–3 question check, "Mark as done",
  "Ask the coach about this lesson" (opens the dock with the lesson as context). Coach
  answers link back: "From the lesson: {title}".
- Lessons are linked where the idea comes up (glossary chips, facts in step 5, health
  reasons).

As built (N6-01, N6-03, Rust): the 8 lessons are `src-tauri/resources/lessons/*.md` (drafts,
awaiting the user's approval, D-N7); topics: 3 Basics, 1 Placing orders, 2 Risk, 2 Taxes basics.
Unit tests (`learn.rs`) hold every lesson to §10.13 (banned list, "price target", hype words),
§10.12 (no links, code, HTML, tokens), §10.0 (sentences of at most 20 words) and, for tax
lessons, "may" and "check with a tax professional". Invented copy, from Rust: "That lesson
doesn't exist."; graduation details "You've accepted a plan.", "No accepted plan yet.", "{n} of
5 practice trades", "You've done a practice rebalance.", "No practice rebalance yet.", "{n} of
{m} Basics lessons".

**As built (N6-01, UI):** `src/features/learn/` (`LearnPage`, `LessonPage`, `LessonLink`,
`FromLesson`, `lessonTerms.ts`, `queries.ts`, `copy.ts`), replacing the two `/learn`
placeholders (`GuidedPlaceholder` is gone; every Guided route is a real screen now). Local
reads only (`learn_lessons`, `learn_lesson`, `learn_mark_done`); nothing here calls the coach
by itself.
- `/learn`: h1 "Learn", a lead, then one `Card` per topic that has lessons, in the order
  Basics, Placing orders, Risk, Taxes basics. A row: the title (a link to the lesson), "{n} min
  read" under it, and a "Done" badge (`gain`, check icon plus the word) when done. States:
  skeletons; `ErrorState` + Retry; empty "No lessons yet.".
- `/learn/:lessonId`: "All lessons" (link back), h1 = the title with the "Done" badge when
  done, "{n} min read", the body in `RichText` (§10.12; no figures or chips), then the quiz:
  "Check what you learned" (h2, only with questions) and one `fieldset` per question (legend
  "{n}. {text}", native radios, so arrow keys move within a group). "Mark as done" (primary)
  → `learn_mark_done(id, answers)` with whatever is chosen (an unanswered question is wrong,
  Rust lists it). Wrong: the questions in `wrong` get a `--loss` border, `aria-invalid` and
  "Needs another look." (their description), and a callout "{n} answer(s) need(s) another
  look."; the answers stay so the user can change them. Right: callout "Lesson done.", the
  badge, and the lesson list, the lesson and the graduation checklist are read again. A
  failed call shows Rust's message (`role="alert"`). Loading: skeletons. Error (an unknown
  id too: Rust's `validation` "That lesson doesn't exist."): h1 "Learn", `ErrorState` + Retry, and the way back.
- "Ask the coach about this lesson" (secondary, next to "Mark as done") shows only while the
  coach is enabled in Guided mode. It opens the dock at the question box (as "Ask the coach
  about this" does, `openCoachDock`) and asks nothing: the dock's questions carry
  `lessonId` because `coachContext` reads it from `/learn/:lessonId`, and the dock suggests
  "Explain this in simpler words." there. The dock's footer has the §10.13 disclaimer; the
  lesson page itself is not a coach surface.
- "From the lesson: {title}": under every coach answer (`Answer`, so the dock, the brief, the
  trade note), one line per distinct `lesson` citation, using the citation's `label` (Rust's
  `get_lesson` labels it with the lesson title). It links to the lesson when a lesson in
  `learn_lessons` has that exact title, else it is plain text. Lessons are read only when an
  answer has a lesson citation.
- Lesson links ("Open lesson", `aria-label` "Open lesson: {title}", → `/learn/:id`): the
  lesson is always the glossary's (`GlossaryTerm.lessonId`), so no lesson id is written in the
  UI and nothing shows until a term links a lesson that is in the app. Reasons and facts map
  to a glossary term in `lessonTerms.ts`: health reasons drift → rebalancing,
  position_over_limit → diversification, big_move → volatility, earnings_soon → earnings
  (Today's "Needs your attention", §10.3); facts over_limit / core_over_target →
  diversification, earnings_soon → earnings, chasing / panic_sell → volatility,
  wash_sale_may → wash-sale, day_trade → day-trade, shown next to the journal's "facts shown
  at the time" (§10.8; `FactList lessonLinks`). **Not on step 5 of the trade flow**: the
  trade's state is local to the page, so leaving it for a lesson would lose the trade.
- Glossary chips: the Shell provides `TermLessonContext` in Guided mode, so every `Term` whose
  entry has a `lessonId` shows "Read more" → `/learn/:lessonId` (a caller's `onReadMore`
  still wins). Pro has no `/learn`, so no "Read more" there.
- Invented copy: the lead "Short lessons, 3 to 5 minutes each.", "No lessons yet.", "Done",
  "All lessons", "Check what you learned", "Checking…" (while marking), "Lesson done.",
  "Needs another look.", "{n} answers need another look." / "1 answer needs another look."
  (as the Pro check), "Open lesson: {title}" (the accessible name).

### 10.16 Glossary chips

`Term` component: the term text with a 1 px dotted underline (`--muted`), focusable
(`tabIndex=0`, `role="button"` only when it opens something), hover/focus tooltip (max
320 px, `--s3` bg) with the static `short` definition (`learn_glossary`), then "Read more"
(lesson, when linked) and "Ask the coach about this" (`coach_explain_term`, coach
enabled only). Esc closes. Static glossary first set (N1): stock, fund, index fund, ETF,
diversification, portfolio, limit order, market order, bid, ask, spread, dividend,
earnings, P/E ratio, market value, gain/loss, unrealized, settled cash, margin, short
selling, option, day trade, wash sale, volatility, rebalancing.

As built (N1-05): `src/components/Term.tsx`, `<Term termId="pe-ratio">P/E</Term>` (text
defaults to the glossary `term`). The glossary comes from `useGlossary()` (TanStack Query
`['learn','glossary']`, fetched once, never stale). The term is a `tabIndex=0` span with no
role, `underline decoration-dotted decoration-1 decoration-muted`; the popup is
`bg-s3 border-line rounded-md p-3`, 13 px, `max-w-[320px]`, below the term. It opens on
hover and on focus (focus moving into its buttons keeps it open) and closes on pointer
leave, blur, or Esc (a document listener, so Esc also closes a hover popup; focus stays on
the term). The `short` text sits in a `role="tooltip"` element that the term references
with `aria-describedby` at all times, so screen readers read the definition as the term's
description even while it is hidden. "Read more" shows only when the entry has a
`lessonId` and the caller passes `onReadMore`; "Ask the coach about this" only when the
caller passes `onAskCoach` (pass it only while the coach is enabled). As built (N6-01):
`onReadMore` defaults to `TermLessonContext`, which the Shell provides in Guided mode. An id that isn't in
the glossary, or a glossary that hasn't loaded, renders the text plainly (no tab stop).
The 25 terms are in `src-tauri/resources/glossary.json` (draft, awaiting the user's
review like lessons, D-N7).

As built (N4-05): `TermCoachContext`, provided by the shell only in Guided mode with the coach
enabled, gives every `Term` "Ask the coach about this" (an `onAskCoach` prop still wins). It
opens the coach dock and shows the `coach_explain_term` answer there as the turn "What does
"{term}" mean?".
