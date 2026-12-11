# InvestPro: IPC contract (Rust core ↔ React UI)

This is the complete list of Tauri commands and events. **Do not add, rename or change a
command or event without updating this file in the same change** (and say so in your
report). Names are exact.

- Commands are `#[tauri::command] async fn` in `src-tauri/src/commands/<group>.rs`,
  registered in `lib.rs`, and allowed for the `main` window only in
  `src-tauri/capabilities/main.json`. The `chart` window gets **no** commands.
- The UI calls them only through typed wrappers in `src/lib/ipc.ts`
  (`export const getBalances = () => invoke<Balances>('get_balances')`).
- Argument names: Rust `snake_case` params are passed from TS as **camelCase** keys
  (Tauri v2 default). E.g. Rust `fn get_snapshots(instrument_ids: Vec<String>)` ⇢ TS
  `invoke('get_snapshots', { instrumentIds })`.
- Return payloads are serialised with `#[serde(rename_all = "camelCase")]` for our own
  types. API objects passed through unchanged keep the API's snake_case and are typed in
  TS from `src/api-types/clearstreet.ts` (generated).
- Money/quantity fields are `string` on both sides of the bridge (Rust holds `Decimal`,
  serialises with `rust_decimal::serde::str`).

---

## Errors

Every command returns `Result<T, AppError>`. On the TS side the promise rejects with:

```ts
type AppError = {
  kind:
    | 'unauthorized'      // 401 → also emits session-changed {state:'expired'}
    | 'forbidden'         // 403
    | 'validation'        // our own validation failed (details has field errors)
    | 'api'               // ClearStreet 4xx with envelope error
    | 'rate_limited'      // 429
    | 'network'           // timeout / DNS / TLS / connection
    | 'server'            // ClearStreet 5xx after retries (GET only)
    | 'blocked'           // safety gate refused (live off, short not allowed, token expired…)
    | 'cancelled_by_user' // user pressed the safe button in a native dialog
    | 'outcome_unknown'   // submit/cancel/replace/instruction timed out; see SAFETY.md
    | 'not_connected'     // no key loaded
    | 'internal';
  message: string;          // user-facing sentence, no jargon
  requestId?: string;       // ClearStreet metadata.request_id when there was a response
  httpStatus?: number;      // ClearStreet's HTTP status when a response caused it (e.g. 409)
  details?: Record<string, string>; // e.g. { limitPrice: 'Required for LIMIT orders' }
};
```

Rust: `src-tauri/src/error.rs` defines `AppError` with the same variants and
`impl Serialize` producing exactly this shape. The copy for each kind, and how the UI
falls back for an empty message or an unknown kind (`src/lib/errors.ts`), is in
`UI_SPEC.md` §6.5.

---

## Shared types (`src/lib/types.ts` mirrors `src-tauri/src/types.rs`)

```ts
type Side = 'BUY' | 'SELL';
type OrderType = 'MARKET' | 'LIMIT' | 'STOP' | 'STOP_LIMIT' | 'TRAILING_STOP' | 'TRAILING_STOP_LIMIT';
type Tif = 'DAY' | 'GOOD_TILL_CANCEL' | 'IMMEDIATE_OR_CANCEL' | 'FILL_OR_KILL'
         | 'GOOD_TILL_DATE' | 'AT_OPEN' | 'AT_CLOSE';
type Strategy = 'SOR' | 'VWAP' | 'TWAP' | 'DMA';
type PositionIntent = 'OPEN' | 'CLOSE';

// What the ticket builds. Rust turns it into one or two API NewOrderRequests.
type OrderDraft = {
  draftId: string;          // UI-generated uuid, for matching results to rows
  symbol: string;           // ticker or OSI symbol, exact
  instrumentId?: string;    // uuid when known
  side: Side;
  quantity: string;
  orderType: OrderType;
  limitPrice?: string;
  stopPrice?: string;
  trailingOffset?: string;
  trailingOffsetType?: 'PRICE' | 'BPS';
  limitOffset?: string;
  timeInForce: Tif;
  expiresAt?: string;       // ISO UTC, only for GOOD_TILL_DATE
  strategy: Strategy;
  dmaDestination?: string;  // required when strategy is DMA (API: {type:"DMA", destination})
  strategyStartAt?: string; // optional ISO UTC for VWAP/TWAP
  strategyEndAt?: string;
  extendedHours: boolean;
  source: 'ticket' | 'omni';
};

type ShortAnalysis = {
  heldLong: string;         // long qty held
  openSellQty: string;      // qty already in open SELL orders
  shortQty: string;         // qty this draft would open short ("0" if none)
  closeQty: string;         // qty that closes the long
  allowed: boolean;
  blockReason?: 'hard_to_borrow' | 'not_shortable' | 'short_prohibited' | 'cash_account' | 'unknown_shortability'
             | 'shorts_disabled'    // SHORTS_ENABLED = false (true since P6-03): "short selling is turned off in this build"
             | 'option_writing';    // option SELL beyond the long: "Can't sell {OSI} to open: writing options isn't supported in InvestPro."
  shortableAttribute?: 'EASY_TO_BORROW' | 'HARD_TO_BORROW' | 'NOT_SHORTABLE' | null;
  rule201: boolean | null;  // fresh snapshot short_sale_restricted; null = unknown (also fetch failed / not fetched)
  borrowRate?: string;      // from /locates/rates, percent string ("0.3" = 0.3 %); absent = no rate
};
// rule201 / borrowRate are fetched only for an allowed short (allowed && shortQty > 0);
// otherwise rule201 is null and borrowRate absent (SAFETY.md §3).

// One API order Rust will actually send (after splitting).
type PlannedOrder = {
  draftId: string;
  clientOrderId: string;    // "ip-<uuidv7>", sent as `id`
  side: Side;
  quantity: string;
  positionIntent: PositionIntent;
  summary: string;          // "SELL 40 XLE LMT 89.40 DAY · CLOSE"
};

type ValidationResult = {
  ok: boolean;
  fieldErrors: Record<string, string>;  // keys are OrderDraft field names
  planned: PlannedOrder[];              // 1 or 2 entries when ok
  short: ShortAnalysis | null;          // null for BUY and for an option SELL that only closes;
                                        // an option SELL that would open (write) gets an analysis
                                        // with allowed:false, blockReason:'option_writing'
};

type PreviewEntry =
  | { clientOrderId: string; draftId: string; ok: true;
      summary: string; netAmount: string; grossAmount: string;
      buyingPowerAfter: string; buyingPowerChange: string; equityAfter: string;
      errors: { type: string; description: string }[] }   // preview.errors (warnings)
  | { clientOrderId: string; draftId: string; ok: false;
      summary: string; errorType: string; errorMessage: string };

type PreviewResult = {
  token: string;            // one-time, expires at expiresAt or on any edit
  expiresAt: string;        // ISO, now + 60 s
  entries: PreviewEntry[];
  readyCount: number;
  rejectedCount: number;
};

type SubmitResult = {
  accepted: { clientOrderId: string; orderId: string; status: string }[];
  rejected: { clientOrderId: string; errorType: string; message: string }[];
  unknown:  { clientOrderId: string }[];   // timed out → reconciliation running
  requestId?: string;
};

type SessionState =
  | { state: 'no_key' }
  | { state: 'locked' }                      // Linux encrypted file awaiting passphrase
  | { state: 'needs_passphrase' }            // Linux: valid key pasted; choose a passphrase to save it
  | { state: 'connected'; host: string; build: 'mock' | 'prod';
      accountIds: number[]; selectedAccountId: number; keyExpiresAt?: string }
  | { state: 'expired' };                    // got 401
```

---

## Commands

Grouped by file. "Gate" = goes through the `safety/` module and may raise a native dialog.

### `commands/session.rs`
| Command | Args | Returns | Notes |
|---|---|---|---|
| `get_session_state` | — | `SessionState` | Called on app start. |
| `connect_account` | `key: string` | `SessionState` | Validates with `GET /v1/accounts` (401/403 → `validation` "That key was rejected…"). Keychain: saves and returns `connected`. Linux fallback: returns `needs_passphrase`; the key is held in memory until `set_key_file_passphrase`. Never echoes the key. |
| `set_key_file_passphrase` | `passphrase: string` | `SessionState` | Linux fallback only; min 10 chars (`validation` with `details.passphrase`). Encrypts the pending key to the file and returns `connected`. |
| `unlock_key_file` | `passphrase: string` | `SessionState` | Errors: `validation` "Wrong passphrase…" with `details.triesLeft`, `blocked` with `details.retryInSeconds`. |
| `forget_key` | — | `SessionState` | Raises native confirm ("Disconnect ClearStreet?" / Linux: "Delete the encrypted key file?"); safe button → `cancelled_by_user` (nothing changes). On confirm, turns live trading off **before** deleting (a failed delete still leaves it off), then deletes keychain entry / file, stops pollers, clears Omni's polls and stored answers. |
| `select_account` | `accountId: number` | `SessionState` | Restarts account pollers and saves `selectedAccountId` to settings; the next launch opens on it (falls back to the first account if the key no longer has it). |

### `commands/accounts.rs`
| Command | Args | Returns | API |
|---|---|---|---|
| `list_accounts` | — | `Account[]` | `GET /v1/accounts` |
| `get_balances` | — | `AccountBalances` | `GET /v1/accounts/{id}/balances` |
| `get_positions` | — | `Position[]` (all pages) | `GET …/positions` |
| `compute_exposure` | `positions: Position[]` (as returned by `get_positions` / `position-update`) | `{ long: string; short: string; gross: string; net: string }` | None. P8-06: Decimal maths in Rust (`exposure.rs`); definitions in UI_SPEC §5.3. `short` is a positive amount, `net` = long − short. Sums too large for a decimal are `validation` "That amount is too large." (never a crash). |
| `get_portfolio_history` | `range: '1D'\|'1W'\|'1M'\|'YTD'` | `PortfolioHistorySegment[]` | `GET …/portfolio-history?start_date&end_date` |
| `get_executions` | `pageToken?: string` | `{ items: Execution[]; nextPageToken?: string }` | `GET …/executions` |

### `commands/market.rs`
| Command | Args | Returns | API |
|---|---|---|---|
| `search_instruments` | `q: string` | `InstrumentCore[]` (max 20) | `GET /v1/instruments/search?q=` |
| `get_instrument` | `instrumentId: string` | `Instrument` | `GET /v1/instruments/{id}` |
| `get_snapshots` | `instrumentIds: string[]` | `MarketDataSnapshot[]` | `GET /v1/market-data/snapshot`, chunks of 100 |
| `get_option_expiries` | `underlyingId: string` | `string[]` (dates) | `GET /v1/instruments/options/contracts` (distinct `expiry`) |
| `get_option_chain` | `underlyingId: string, expiry: string` | `{ contracts: OptionsContract[]; snapshots: MarketDataSnapshot[] }` | contracts + snapshot with `underlying_instrument_id`+`expiry` |
| `get_market_status` | — | `MarketHoursDetail` | `GET /v1/calendars/market-hours` |
| `get_economic_events` | `params?: { days?: number }` | `EconomicEvent[]` | `GET /v1/calendars/economic-events` (read-only, P8-01; details below the table) |
| `get_borrow_rate` | `instrumentId: string` | `string \| null` | `GET /v1/locates/rates/{id}`. Returns a **percent** string: the spec gives `rate` as a fraction ("0.037012" = 3.7012 %), so Rust multiplies by 100 (Decimal, normalised → "3.7012"). `null` on 404 (no cached rate). |
| `set_quote_subscriptions` | `owner: string, instrumentIds: string[]` | `void` | No API call. Tells the quote poller what is on screen. `owner` is a stable key per view (e.g. `"watchlist:<id>"`, `"ticket"`). Empty list removes the owner. Owner `"alerts"` is reserved: the alerts engine sets it from Rust. While the main window is hidden in tray mode only `"alerts"` is polled (see `trayMode`). |

`get_economic_events` (as built, P8-01; service `src-tauri/src/economic_calendar.rs`):
- Sends `country=US`, `timestamp.gte` = 00:00 New York today and `timestamp.lt` = 00:00
  New York on the day after today + `days` (RFC 3339 UTC; so today and the next `days`
  calendar days), `page_size=500`. `days` defaults to 7; outside 1–30 → `validation` with
  `details.days` ("Choose between 1 and 30 days."), nothing sent. One page only (≤ 500
  events), sorted by `timestamp` (stable).
- `EconomicEvent` = the API object unchanged (snake_case): `timestamp` (ISO UTC), `name`,
  `country`, `currency | null`, `impact: 'NONE'|'LOW'|'MEDIUM'|'HIGH'|'OTHER' | null`
  (unknown values → `"OTHER"`), `unit: string | null` (free text: `%`, `K`, `M`, `B`, `T`,
  `Points`, …), and `actual`, `estimate`, `previous`, `change`, `change_percentage`:
  `string | null`. Those figures are provider text kept exactly as sent (not `Decimal`:
  they are display-only and never used in money logic; a non-numeric value must not fail
  the whole list). The UI never parses them.

### `commands/orders.rs` (Gate for everything that changes orders)
| Command | Args | Returns | Notes |
|---|---|---|---|
| `list_orders` | `filter: { status?: 'open'\|'today'\|'all'; pageToken?: string }` | `{ items: Order[]; nextPageToken?: string }` | `open` = statuses PENDING_NEW, QUEUED, PENDING_TRIGGER, NEW, PARTIALLY_FILLED, PENDING_CANCEL, PENDING_REPLACE; `today` = `from` New York midnight; missing = `all`. One page of 100. Read-only (service `fetch_orders_page` in `pollers/orders.rs`, shared with the orders poller). For `open` and `all`, the **first** page (no `pageToken`) starts with the account's local `unknown_orders` rows in state `checking`/`not_found`, newest first, as `Order`s built from the stored request: `status: 'UNKNOWN'` (local only; an API value `UNKNOWN` still reads as `OTHER`), `id` = the client ID, nothing filled, `venue: ''`. Rows ClearStreet already lists by client ID aren't repeated. `today` and later pages are ClearStreet's only; page tokens are unaffected. The UI's open-list fallback drops these rows (unknown state comes from `order-update.unknown`); "All orders" shows them. |
| `validate_order` | `draft: OrderDraft` | `ValidationResult` | Pure + reads cached positions/open orders/instrument. Called on every ticket change (debounce 250 ms). Never errors for bad input; returns `ok:false`. For an allowed short only, also fetches a fresh snapshot (Rule 201) and the borrow rate (SAFETY.md §3); their failure never blocks. |
| `preview_batch` | `drafts: OrderDraft[]` (1–50) | `PreviewResult` | Refreshes positions + open orders first, re-validates (SAFETY.md §2), splits, assigns client IDs, calls `POST …/orders/preview`, stores the batch under a token. Field errors → `validation` with `details` keyed `"<draftId>.<field>"`; blocked short → `blocked`. Only one token is live: a new preview invalidates the previous one (`preview-invalidated {reason:'edited'}`); the UI drops its token on any ticket edit. |
| `submit_batch` | `token: string` | `SubmitResult` | Gate: live trading on → token valid & unexpired → native dialog → `POST …/orders` with exactly the stored orders. `cancelled_by_user` if the safe button is pressed. |
| `preview_replace` | `orderId: string, changes: { quantity?; limitPrice?; stopPrice?; trailingOffset?; trailingOffsetType?; limitOffset? }` | `{ token: string; expiresAt: string; before: string; after: string }` | Reads the order fresh (GET), validates against the order type (field errors → `validation` with `details` keyed by the `changes` field names; nothing changed → `validation` `details.changes`; closed / pending-cancel / pending-replace → `blocked`). A SELL whose quantity goes up is short-checked again from fresh positions, open orders, balances and the instrument (SAFETY.md S-7, §5): if the new leaves would open a short → `blocked` with "This replace would sell more than you hold. Cancel it and place a new order instead." (some held long), the `option_writing` message (option contract), or the S-7 block-reason message (an OPEN short that is no longer eligible); no token is stored. Sends only the fields that differ. One live token at a time, 60 s, single use, dropped on account switch. Sends nothing. |
| `submit_replace` | `token: string` | `Order` | Gate: live trading on (S-2) → token valid → native dialog → one `PATCH …/orders/{id}` (never retried). Returns the order as ClearStreet answered (real API `PENDING_REPLACE`, mock `NEW`). 4xx → `api` with ClearStreet's message; timeout/5xx → `outcome_unknown` whose message carries the order's re-read status. |
| `cancel_order` | `orderId: string` | `void` | Reads the order (GET; not open → `blocked`), native dialog → one `DELETE …/orders/{id}` (never retried). Allowed with live trading off. `PENDING_CANCEL` (real API) and `CANCELED` (mock) both succeed. 4xx → `api` with ClearStreet's message; timeout/5xx → `outcome_unknown` with the re-read status. |
| `cancel_all_orders` | — | `{ requested: number }` | Reads open orders (GET; none → `{requested:0}` with no dialog and no request), native dialog → one `DELETE …/orders` (no filters, never retried). Allowed with live trading off. 404 "No orders match the specified filters" → `{requested:0}`, not an error. Timeout/5xx → `outcome_unknown` saying how many still show as open. |
| `check_unknown_order` | `clientOrderId: string` | `{ found: boolean; order?: Order }` | `GET …/orders?order_ids=<clientOrderId>`; updates SQLite (`found`, or `not_found` unless the automatic 0–60 s schedule is still running for it). `blocked` for a dismissed/resent row. |
| `dismiss_unknown_order` | `clientOrderId: string` | `void` | Only allowed after a check returned `found:false` (row state `not_found`, else `blocked`); marks it `dismissed` (DB_SCHEMA.md state name). |
| `resubmit_unknown_order` | `clientOrderId: string` | `PreviewResult` | Only for a `not_found` row of the selected account, and only if one more lookup still finds nothing (else `blocked`). Creates a **new** preview (new client ID) from the stored leg draft and marks the row `resubmitted`; the user must submit it normally. |

### `commands/live.rs`
| Command | Args | Returns | Notes |
|---|---|---|---|
| `get_live_trading` | — | `boolean` | |
| `set_live_trading` | `on: boolean` | `boolean` | `true` raises the native dialog; result also emitted as `live-trading-changed`. `false` no dialog. In-memory only (off at every launch). |

### `commands/instructions.rs`
| Command | Args | Returns | Notes |
|---|---|---|---|
| `list_option_instructions` | — | `{ remote: PositionInstruction[]; localRejected: LocalInstruction[] }` | Merge of `GET …/positions/instructions` and SQLite rejections. |
| `get_option_positions` | — | `OptionPositions` | Read-only (task P8-02, Options screen). `GET …/positions` (all pages) for the selected account; if a held contract expires within 7 days, one `GET /v1/market-data/snapshot` for those underlyings. See below. |
| `submit_option_instruction` | `req: { instrumentId: string; osiSymbol: string; instructionType: 'EXERCISE'\|'DO_NOT_EXERCISE'\|'CONTRARY_EXERCISE'; quantity: string }` | `{ status: 'accepted'\|'rejected'\|'unknown'; clientInstructionId: string; instruction?: PositionInstruction; rejection?: { reason: string; description: string }; requestId?: string }` | Gate: live on → native dialog → `POST …/positions/instructions` with `client_instruction_id = "ipi-<uuidv7>"`. Records every result in SQLite. |

**As built (P6-04).** `clientInstructionId` and `requestId` are additions to the result
above. Order of checks in `submit_option_instruction` (`safety/instruction.rs`; the POST
itself is the private `safety/trading.rs::submit_instructions`, guard required, 15 s
timeout):
0. Another `submit_option_instruction` for the same account still in progress (dialog
   included) → `blocked` "An instruction is already being sent." (one at a time per
   account).
1. Live trading off → `blocked` "Turn on live trading to submit." (also `blocked`
   "Checking your new API key…" while a pasted key is validated).
2. Field checks → `validation` with `details` keyed `instrumentId` ("Choose a held option
   contract."; must be a UUID), `instructionType`, `quantity` ("Enter a quantity greater
   than 0." / "Options trade in whole contracts.").
3. Fresh `GET …/positions`: no OPTION position with that instrument id → `blocked` "You
   don't hold this contract in this account. Nothing was sent."; symbol not byte-equal →
   `blocked` "The contract symbol doesn't match your position. Nothing was sent."; short →
   `blocked` "Instructions apply to long option positions only. Nothing was sent.";
   quantity above `min(quantity, available_quantity)` (all three types) → `validation`
   on `quantity`: "You hold {n} contract(s) available to instruct. Enter {n} or fewer."
4. Native dialog (UI_SPEC §6.3). Before it, one `GET …/positions/instructions?instrument_id=…`
   and the local rows: an instruction for the same contract today that is still live or
   unresolved (remote status other than `REJECTED` / `CANCELLED`, or a local `UNKNOWN` /
   `PENDING_SEND`) adds the warning paragraph "You already sent an instruction for this
   contract today ({STATUS}). Check Option instructions before sending another." (never
   blocks; a failed read just shows no warning). Safe button → `cancelled_by_user`,
   nothing stored or sent.
5. Live trading and the selected account are checked again (account changed → `blocked`
   "The account changed while you were confirming. Nothing was sent."), a `PENDING_SEND`
   row is written to `option_instructions`, then exactly one POST.
6. Result: our row `SENT`/`ACCEPTED`… → `accepted`; our row `REJECTED` (in a 2xx, 4xx
   **or 5xx** answer: the spec puts the batch's rejected rows in a 5xx's `data` too), or a
   400 / 403 / 404 / 409 / 422 without our row → `rejected` (stored at once; 403 is
   stored as reason `FORBIDDEN`); timeout / a 5xx without our `REJECTED` row (or with an
   unreadable body) / any other status without our row (e.g. 408) / a 2xx without our
   row → one `GET …/positions/instructions?instrument_id=…` looks for our
   `client_instruction_id`: found → its status, absent or failed → `unknown` (row
   `UNKNOWN`). Never retried. If the request never left (guard refused just before
   sending) the `PENDING_SEND` row is deleted and the refusal is returned. Every attempt
   is audited (`action = 'instruction'`).

`LocalInstruction` (camelCase): `{ clientInstructionId; instrumentId; osiSymbol (exact);
instructionType; quantity: string; status: 'REJECTED'|'UNKNOWN'; rejectionReason?;
rejectionDescription?; requestId?; createdAt; updatedAt }`. `list_option_instructions`
returns ClearStreet's list unchanged in `remote` (`PositionInstruction`, snake_case API
fields) and, in `localRejected`, the selected account's local `REJECTED` / `UNKNOWN`
rows that ClearStreet's list does not show; an `UNKNOWN` row that does appear remotely is
settled to the remote status and dropped from `localRejected`.

**`get_option_positions` (P8-02).** Service `expiry::option_positions`; uses the same OSI
parser and moneyness rule as the expiry reminders (P6-05), so the UI never re-implements
them. Never touches an order or an instruction. `not_connected` without a selected account.

```ts
type OptionPositions = {
  today: string;               // New York date (YYYY-MM-DD) the rows were computed for
  positions: OptionPositionRow[]; // soonest expiry first, then symbol; non-OSI symbols last
  pricesUnavailable: boolean;  // the snapshot request failed: no row is flagged
};
type OptionPositionRow = {
  position: Position;          // API object unchanged (snake_case); OSI symbol exact
  expiry: string | null;       // from the OSI symbol; null if the symbol isn't OSI
  optionType: 'CALL' | 'PUT' | null;
  strike: string | null;       // Decimal string, e.g. "245.000"
  daysToExpiry: number | null; // New York calendar days; negative once expired
  upcoming: boolean;           // 0 ≤ daysToExpiry ≤ 7
  underlyingPrice: string | null; // upcoming rows only: last trade, else quote midpoint
  moneyness: 'ITM' | 'NEAR' | null; // upcoming rows only: call u > k / put u < k → ITM;
                                    // else |u − k| ≤ 2 % × k → NEAR; else / no price → null
  unpriced: boolean;           // upcoming row whose underlying couldn't be priced (no
                               // underlying id, no last/mid, missing, or request failed):
                               // moneyness unknown, not "far OTM". false when not upcoming
};
```

Rows are positions with a non-zero quantity whose `instrument_type` is OPTION or whose
symbol parses as OSI (so an unrecognised type never hides a contract), long **and** short (shorts are
flagged too; only long rows can be instructed). A failed snapshot doesn't fail the
command: `pricesUnavailable: true`, every `moneyness` is `null` and every upcoming row is
`unpriced`. An underlying without a last trade or midpoint, an underlying missing from the
response, or a row without an `underlying_instrument_id` leaves just those rows unflagged
and `unpriced: true`.

### `commands/watchlists.rs`
`list_watchlists() → WatchlistEntry[]`, `get_watchlist(id) → WatchlistDetail`,
`create_watchlist(name) → WatchlistEntry`, `delete_watchlist(id) → void` (native confirm),
`add_watchlist_item(watchlistId, instrumentIdOrSymbol) → void`,
`remove_watchlist_item(watchlistId, itemId) → void`.

### `commands/screeners.rs`
`get_screener_catalog() → Catalog` (cache 24 h in memory),
`run_screener(req: ScreenerSearchRequest) → ScreenerRowList`,
`list_saved_screeners() → ScreenerEntry[]`, `save_screener(req: CreateScreenerRequest) → ScreenerEntry`,
`update_saved_screener(id, req: PatchScreenerRequest) → ScreenerEntry`,
`delete_saved_screener(id) → void`.

**As built (P5-01, P5-02).** None of these touch orders; POSTs/PATCH/DELETE go through
`send_json` (never retried, 15 s timeout). `req` objects use the spec's snake_case shapes
(`filters`, `sorts`, `columns`, `page_size`, `page_token`, `sort_case_sensitive`), so a
saved screener or an Omni `open_screener` action can be forwarded unchanged.

| Command | Args | Returns | Notes |
|---|---|---|---|
| `get_screener_catalog` | — | `Catalog` (spec shape) | `GET /v1/screener/catalog`, cached in memory 24 h (one fetch at a time; a failed fetch isn't cached). Struct-of-arrays made consistent (cut to the shortest array, fields with an out-of-range `kind` dropped). |
| `run_screener` | `req: ScreenerSearchRequest` | `{ rows: ScreenerColumn[][]; nextPageToken?: string; totalItems?: number }` | **Not a bare `ScreenerRowList`**: the spec pages results (`metadata.next_page_token`, `total_items`), so Rust returns one page plus paging. `page_size` default 100, max 500; with `pageToken` no `page_size` is sent (spec). Each row starts with the `instrument_id` column. |
| `list_saved_screeners` | — | `ScreenerEntry[]` | `GET /v1/saved-screeners` (not paginated in the spec). |
| `save_screener` | `req: CreateScreenerRequest` | `ScreenerEntry` | `POST /v1/saved-screeners`. `name` trimmed, 1–64 chars. |
| `update_saved_screener` | `id: string, req: PatchScreenerRequest` | `ScreenerEntry` | `PATCH /v1/saved-screeners/{id}`: only fields given are sent; `[]` clears (spec). Nothing given → `validation` `details.changes`. |
| `delete_saved_screener` | `id: string` | `void` | Reads the screener (`GET …/{id}`) for the **native confirm** "Delete screener “{name}”?" (safe button → `cancelled_by_user`), then `DELETE …/{id}`. |

- **Validation (Rust is authoritative).** `run_screener`, `save_screener` and
  `update_saved_screener` check the request against the catalog before sending: field
  exists; at most one of `period`/`lookback` and only an offered combination; operator
  known and listed in `operators_by_value_type` for the field's value type (a value type
  with no entry there can't be filtered: "{Field} can't be filtered."; the builder offers
  no operator for it); value count
  (`BETWEEN`/`NOT_BETWEEN` 2, `ONE_OF` ≥ 1, `IS_NULL`/`IS_NOT_NULL` 0, others 1); each
  `right` entry is exactly one of `value`/`variable`; literals non-empty, ≤ 256 chars,
  plain decimals for `DECIMAL` (no exponent, grouping or spaces), whole numbers for
  `INTEGER`, `YYYY-MM-DD` for `DATE` (text operators take any text); variables are
  built-ins or catalog fields, and a variable's `modifier.name` must be in the catalog's
  `enums.modifier_op`. `page_token` (sent in the JSON body, never a URL) is any printable
  non-space ASCII, 1–512 characters. Limits: 50 filters, 5 sorts, 60 columns. Errors →
  `validation` with `details` keyed `filters.<i>`, `sorts.<i>`, `columns.<i>`, `name`,
  `pageSize`, `pageToken`.
- **Numbers.** Filter literals (`FilterValue.value`) and result cells
  (`ScreenerColumn.value`) are always strings to the UI: a JSON number from ClearStreet
  becomes decimal text (`1000000000.0` → `"1000000000"`). Limit: integers that fit 64
  bits are exact; a non-integer JSON number has already been parsed as an `f64` by
  `serde_json` (no `arbitrary_precision`), so its text is the shortest that round-trips
  that `f64`: exact up to ~15 significant digits, rounded to ~17 beyond. Values sent as
  JSON strings are kept exactly. Literals are always
  **sent** as strings (the spec allows number or string; its `OpenScreenerAction` example
  sends a string). Response-only `value_type` is stripped from references before sending,
  and an empty `right` on `IS_NULL`/`IS_NOT_NULL` is omitted.
- Omni `open_screener` actions get the same number → string rewrite in Rust
  (`filters[].right[].value`), so the UI never sees a float there.

### `commands/research.rs`
All read-only GETs through the shared client (rate limiter, GET retries, error mapping).
Nothing here touches orders.

| Command | Args | Returns | API |
|---|---|---|---|
| `get_research` | `instrumentId: string, kind: 'fundamentals'\|'income'\|'balance'\|'cashflow'\|'analysts'\|'transcripts'\|'events', pageToken?: string` | `{ kind, data }`, typed per kind (below) | `GET /v1/instruments/{id}/` + `fundamentals` \| `income-statements` \| `balance-sheets` \| `cash-flow-statements` \| `analyst-reporting` \| `earnings-transcripts` \| `events` |
| `get_news` | `params: { instrumentIds?: string[]; pageToken?: string }` | `{ items: NewsItem[]; nextPageToken?: string }` | `GET /v1/news` |
| `open_news_link` | `url: string` | `void` | none: Rust opens the URL in the system browser (`tauri-plugin-opener`, Rust API) |

As built (P6-01, P6-02):
- **`get_research` result** (`#[serde(tag = "kind", content = "data")]`):
  `{ kind: 'fundamentals'; data: Fundamentals | null }`,
  `{ kind: 'income'|'balance'|'cashflow'; data: { items: StatementPeriod[]; nextPageToken? } }`,
  `{ kind: 'analysts'; data: AnalystConsensus | null }`,
  `{ kind: 'transcripts'; data: { items: EarningsTranscript[]; nextPageToken? } }`,
  `{ kind: 'events'; data: InstrumentEvents }`. API objects keep snake_case (spec
  `InstrumentFundamentals`, `InstrumentAnalystConsensus`, `InstrumentEarningsTranscript`,
  `InstrumentEventsData`); every money / ratio / per-share field is a decimal string,
  `null` = no data; unknown enum values (`rating`, `period_type`, `report_time`,
  `period`) arrive as `"OTHER"`. Fundamentals `average_volume` (a JSON integer in the
  spec) is sent as a whole-number string.
- **`StatementPeriod`** (our shape, not the spec's): `{ year, period, period_type,
  reported_currency, filing_date, accepted_date, values: Record<string, string> }`.
  `values` holds every other field whose value is a decimal string, keyed by the API
  field name (`revenue`, `total_assets`…); null / missing / non-decimal fields are left
  out. This keeps the 30–60 line items per statement typed as decimals without freezing
  the list; the UI owns row order and labels and shows unknown keys at the end.
- **Validation:** `instrumentId` must be a hyphenated UUID (tickers / OSI symbols are
  refused with `validation`, `details.instrumentId`; the Research page resolves a URL
  symbol with `get_instrument` first). Unknown `kind` → `validation` `details.kind`.
  `pageToken` only for statements and transcripts (else `details.pageToken`), printable
  non-space ASCII, 1–512 chars, sent exactly as received.
- **Paging:** statements `page_size=8` (periods, newest first), transcripts
  `page_size=1` (each is a whole call). With `pageToken`, `page_size` isn't sent (spec).
  Events use the API's default range (today − 365 days … today + 60 days).
- **Missing data:** fundamentals answering 404 or 400 ("not applicable", e.g. an index)
  and analysts answering 404 become `data: null` (empty state), not errors. All other
  errors propagate as usual.
- **`get_news`:** `page_size=20` on the first page; `instrumentIds` (≤ 50, each a UUID)
  are sent comma-joined as `instrument_ids` on every page (the UI resends them with
  `pageToken`). No `instrumentIds` (or `[]`) sends no filter: general market news (the
  Markets screen's Top headlines, P8-01). `NewsItem` = the API's `NewsItem` (snake_case: `instruments`,
  `news_type` (`NEWS`|`PRESS_RELEASE`|`OTHER`), `published_at`, `publisher`, `site`,
  `text`, `title`) **minus `image_url`** (the CSP blocks remote images) and with
  **`url: string | null`**: Rust keeps it only when it is an `http`/`https` URL with a
  host, no user name/password, ≤ 2048 chars, normalised by the `url` crate; anything
  else (`file:`, `javascript:`, `data:`, custom schemes, relative) becomes `null` and the
  UI shows the headline without a button.
- **`open_news_link`:** opens the URL only if it is exactly one `get_news` returned
  recently (Rust keeps the last 1000 returned links in memory, oldest forgotten first)
  **and** it still passes the http(s) check; otherwise `blocked` "That link can't be
  opened from here. Reload the news list and try again." A browser launch failure →
  `internal` "Couldn't open your browser. Try again." The webview has **no** opener
  permission (capabilities unchanged apart from `allow-open-news-link`), so it can't
  open arbitrary URLs or paths.

### `commands/omni.rs`
| Command | Args | Returns | API |
|---|---|---|---|
| `omni_entitlement_status` | — | `{ enabled: boolean }` | `GET /v1/omni-ai/entitlement-status` (code `omni.account_data`) |
| `omni_agreements` | — | `EntitlementAgreementResource[]` | `GET …/entitlement-agreements` |
| `omni_enable` | `accountId: number, agreements: { agreementKey: string; agreementId: string; documentSha256: string }[]` (exactly what the consent screen showed) | `void` | `POST …/entitlements` |
| `omni_opt_out` | — | `void` | `POST …/entitlements/opt-out` |
| `omni_list_threads` | — | `Thread[]` | `GET …/threads` |
| `omni_get_messages` | `threadId: string` | `Message[]` | `GET …/threads/{id}/messages` |
| `omni_send` | `accountId: number, threadId?: string, text: string` | `{ threadId: string; responseId: string }` | New thread: `POST …/threads` (`type: "instant"`, `capabilities: [PREFILL_ORDER, OPEN_CHART, OPEN_SCREENER, OPEN_ENTITLEMENT_CONSENT]`, `account_id`). Existing: `POST …/threads/{id}/messages`. Starts the Omni poller for `responseId`. |
| `omni_cancel` | `responseId: string` | `void` | `DELETE …/responses/{id}` |
| `omni_feedback` | `messageId: string, rating: 'up'\|'down', comment?: string` | `void` | `POST …/messages/{id}/feedback` |
| `omni_action_to_drafts` | `accountId: number, responseId: string, actionId: string` | `OrderDraft[]` | Converts a stored PREFILL_ORDER (new) into drafts (`source:'omni'`). Modify/cancel variants return `{ kind:'modify'\|'cancel'; orderIds: string[] }` instead (see SAFETY.md §6). |

As built (Phase 4):
- Every Omni command needs a selected account (else `not_connected`) and uses it as
  `account_id`. `omni_entitlement_status` reads that account's `omni.account_data` entry;
  no entry → `enabled: false` (show consent rather than assume access). **User decision:**
  this deliberately differs from the spec, which says accounts are enabled by default.
  The mock starts every account with Omni disabled (user decision) so the consent flow
  can be exercised.
- **Pre-call account check (user-approved contract change).** `omni_send`, `omni_enable`
  and `omni_action_to_drafts` take `accountId`: the account the UI believes is selected
  (read from the session store at call time). If it isn't the selected account, Rust
  refuses with `validation` "The selected account changed. Try again." before any API
  call (nothing is read, posted or tracked).
- `omni_enable` re-reads `GET …/entitlement-agreements` and accepts only the agreements
  the user was shown: every shown `agreementKey` must still be offered with the same
  `agreementId` **and** `documentSha256`. If any differs or is gone, the whole call is
  refused with `validation` "The agreement changed. Please review it again." and nothing
  is posted (an agreement id the user wasn't shown is never posted). The UI then fetches
  the agreements again and shows the new text (Enable is disabled while they load). On a
  match it sends one `POST …/entitlements` per agreement (`agreement_id`, its
  `entitlement_codes`, `account_ids: [selected]`). An empty list → `validation`
  (`details.agreements`). `omni_agreements` returns `[]` when the API answers 404.
- `omni_list_threads` / `omni_get_messages` return the first (latest) page of up to 100;
  there is no paging (user decision). `omni_get_messages` drops assistant messages with
  outcome `merged` (the spec says to hide them).
- `omni_send`: `text` is sent exactly as typed (no trimming, by the UI or Rust); blank
  (whitespace-only) or over 8,000 characters → `validation` (`details.text`). The
  composer disables Send for a whitespace-only message. Not retried. If the selected
  account changed while the send was in flight, Rust doesn't start polling the answer and
  the UI drops the result.
- `omni_cancel` refuses (`validation`) a response the poller knows under another
  account: being polled, in flight (a poll of it is running), or stored (finished, or read
  for an action). (After an account switch nothing is known for the old account anyway,
  see below.)
- `omni_feedback`: `up` → score `1`, `down` → `-1`; a blank comment is omitted.
- `omni_action_to_drafts`: NEW → a JSON **array** of `OrderDraft` (Rust generates each
  `draftId`, uuid v7; fields the order type doesn't use are dropped; Omni's `id` and
  `position_intent` are ignored). MODIFY / CANCEL → the `{ kind, orderIds }` **object**
  only (ids de-duplicated; an action whose `account_id` is another account is refused);
  MODIFY's suggested values are not returned (user decision): the UI reads them from the
  part. Any other action (`open_chart`, …), an unknown action id, an unknown action type
  or a malformed order → `validation` error with a user-facing `message`. When Omni names
  an instrument only by UUID, Rust looks up its symbol (`GET /v1/instruments/{id}`). It
  never sends, cancels or replaces anything (SAFETY.md S-13).
- **Account scoping (as built).** Every polled response is recorded under the account
  selected when it was sent, and so is its stored copy. `omni_action_to_drafts` refuses
  (`validation` "This Omni suggestion isn't for the selected account. Ask Omni again.")
  a response stored under another account. When the response is no longer in memory (the
  last 200 are kept) Rust re-reads it with `GET …/responses/{id}` and accepts it only if
  its `thread_id` is one of the selected account's threads (`GET …/threads?account_id=`,
  latest 100; the response itself names no account); otherwise the same refusal. That
  re-read is cached only if nothing was cleared meanwhile; if the session changed during
  it, the call is refused ("The session changed. Ask Omni again.") and nothing is cached.
  A result computed while the account changed is refused too. Rust drops every active poll and the
  whole response store when the selected account changes, when the session leaves
  `Connected` (forget/disconnect, lock, 401, needs passphrase) and when an API key is
  pasted (`connect_account`); a poll in flight at that moment is discarded (nothing stored
  or emitted). The session check and the clear happen under one lock, and every event
  (including time-limit give-ups) is emitted under the poller's lock after a generation
  check, so no event can follow a clear. The UI keys Omni threads, messages, live turns and drafts by account, drops
  `omni-response` events whose `accountId` isn't the selected account, starts a turn from
  an event that beat the `omni_send` result only while this dock has a send in flight
  for that account (at most one early turn per pending send), and on every
  account switch and every `session-changed` resets the dock (`useOmniStore.reset()`) and
  removes every `["omni", …]` query.

### `commands/alerts.rs`
`list_alerts() → AlertRule[]`, `save_alert(rule: AlertRuleInput) → AlertRule`,
`delete_alert(id) → void` (native confirm). Types in `DB_SCHEMA.md` (`alert_rules`).

As built (Phase 5, P5-03):

```ts
type AlertKind = 'price_above' | 'price_below' | 'pct_move' | 'position_pnl_above' | 'position_pnl_below';
type AlertRule = {
  id: string;                 // uuid v7, generated by Rust
  instrumentId?: string;      // absent = whole portfolio (P&L kinds only)
  symbol?: string;            // exact (OSI spaces kept); present when instrumentId is
  kind: AlertKind;
  value: string;              // canonical decimal string
  repeat: 'once' | 'every_time';
  enabled: boolean;
  lastFiredAt?: string;       // RFC 3339
  lastValue?: string;         // the observed value that fired it
  createdAt: string;
  updatedAt: string;
  quoteUnavailable?: boolean; // true: ClearStreet refuses quotes for its instrument now
};
type AlertRuleInput = {       // no id → create; id → edit (keeps createdAt, lastFired*)
  id?: string; instrumentId?: string; symbol?: string;
  kind: AlertKind; value: string; repeat: 'once' | 'every_time';
  enabled?: boolean;          // omitted: create → true; edit → keep the rule's current state
};
```

- **Alert rules are not tied to an account. P&L rules follow the selected account**: a
  position or portfolio P&L rule always checks the account currently selected in the top
  bar, so switching accounts switches what it watches. To avoid a fire just because of the
  switch, on **every account switch and every `session-changed`** (lock, 401, reconnect)
  every P&L rule is disarmed (it fires only after a poll where its condition was false)
  and the first `position-update` after the change is not evaluated. Every position
  update is also checked against the selected account (the poller passes the polled
  account id inside Rust; it isn't in the event payload), so a late update for the
  previous account is never evaluated. Price / % move rules keep their state.

- `save_alert` validates (field errors in `details`, keys `kind`, `value`, `repeat`,
  `instrumentId`, `symbol`, `id`): `instrumentId`, when given, must be a hyphenated UUID
  ("Choose a symbol."); price kinds need `instrumentId` + `symbol` and a value
  `> 0` with ≤ 4 decimals; `pct_move` needs them too and a value `> 0` with ≤ 2 decimals
  ("5" = 5 %); P&L kinds take any sign, ≤ 2 decimals, and `instrumentId` is optional
  (blank = portfolio). An unknown `id` → `validation` (`details.id` "This alert no longer
  exists."). At most 200 rules. Enable/disable is a `save_alert` with `enabled` given.
  An edit writes only the editable columns (`instrumentId`, `symbol`, `kind`, `value`,
  `repeat`, `enabled`), never `lastFiredAt` / `lastValue`, so a fire recorded while the
  form was open is kept; with `enabled` omitted a `once` rule that fired meanwhile stays
  off (the form never sends `enabled` on an edit; the row's Turn on / Turn off does).
- `delete_alert` reads the rule and raises the **native confirm** from Rust: title
  "Delete alert “{SYMBOL} {CONDITION}”?" (e.g. "Delete alert “AAPL Price above 215.00”?"),
  body "You won't be notified for it any more. Deleting it can't be undone.", buttons
  "Keep alert" (safe → `cancelled_by_user`, nothing deleted) / "Delete alert". An unknown id
  succeeds with no dialog.
- If the rules can't be read at startup the app still starts (error logged, no rules
  active); `list_alerts` / `save_alert` / `delete_alert` retry the read and return its
  error until it works (the Alerts screen shows the error with Retry).
- Engine (`src-tauri/src/alerts.rs`): price kinds compare the snapshot's last trade price
  (else the quote midpoint); `pct_move` compares `session.change_percent` (else computed
  from `previous_close`) by absolute value, so it fires on a move either way; P&L kinds
  compare the position's `unrealized_pnl` (portfolio: the sum over positions; if any
  position has no `unrealized_pnl` the total is unknown and the rule isn't evaluated) from
  the selected account's `position-update`. Rules are evaluated only while the session is
  `connected`: a poll that lands after a lock / forget / 401 is dropped. "Above"/"below" include the threshold. A poll
  with no data for a rule changes nothing. `once` → disabled when it fires;
  `every_time` → fires again only after a poll where the condition was false. The armed
  flag is memory only: on app start a rule that has fired before starts disarmed (no
  re-fire just because the app restarted while the price is still past the line).
  Saving a rule re-arms it. An `every_time` rule also never fires within **5 minutes**
  of its `lastFiredAt` (`REFIRE_GAP`, counted from the stored time, so across restarts and
  edits too; a `lastFiredAt` in the future, e.g. after the clock was set back, counts as
  the gap having passed); a crossing inside the gap keeps it armed, so it fires on the
  first poll after the gap if the condition still holds.
- Enabled price / % move rules subscribe their instruments to the quote poller as owner
  `"alerts"` (`set_quote_subscriptions` semantics, set from Rust). The poller fetches the
  alerts owner's ids that no view also shows in **separate chunks** after the views' ones:
  if those fail, the views' quotes are still emitted and the failure is only logged; if
  only alert ids are subscribed, the failure backs the poller off. If ClearStreet
  **refuses** the alerts chunk (4xx), the alert ids are fetched one by one (at most once
  every 10 polls): the ones that work are delivered, and each refused id is left out for
  20 polls, then tried again; its rules list with `quoteUnavailable: true` meanwhile.
  Network / 5xx / 429 failures get no single fetches. All read-only GETs.
- A fire whose rule was deleted meanwhile (no row to record it on) is not delivered.
- A fire writes `last_fired_at` / `last_value` (`mark_alert_fired`), then emits
  `alert-fired` to the `main` window and, when `notificationsAlerts` is on, shows an OS
  notification titled "InvestPro alert" with the same message. `notificationsAlerts: false`
  silences only the OS notification; rules still fire in the app.
- Alerts never place, cancel or change an order (the engine has no API client).

### `commands/app.rs`
`get_settings() → Settings`, `update_settings(patch: Partial<Settings>) → Settings`,
`open_chart_window(symbol: string, exchange: string, interval?: string) → void`,
`open_logs_folder() → void`, `get_build_info() → { version: string; build: 'mock'|'prod'; host: string }`,
`get_poll_intervals() → PollInterval[]`.

`open_logs_folder` (as built, P8-03): takes no arguments; Rust opens its own log directory
(`app_log_dir`, where `logging.rs` writes the daily files), creating it if missing, with
`tauri-plugin-opener` from Rust. The webview gets no opener permission, only
`allow-open-logs-folder`, so it can't open any other path. Failure: `internal` "Couldn't
open the logs folder."

`get_poll_intervals` (P8-03) feeds the read-only Settings → Polling card from the same
constants the pollers run on (`pollers/intervals.rs`), so the UI keeps no copy of them:

```ts
type PollInterval = {
  poller: 'quotes' | 'portfolio' | 'orders' | 'omni' | 'clock';
  openMs: number;      // while the market is open
  closedMs: number;    // while it is closed
  busyMs?: number;     // orders: while orders are open; omni: while an answer is coming in
  busyMaxMs?: number;  // omni: the busy pace backs off up to this
};
```

```ts
type Settings = {
  density: 'compact' | 'comfortable';
  defaultOrderType: OrderType;
  defaultTif: Tif;
  notificationsAlerts: boolean;
  notificationsExpiry: boolean;
  trayMode: boolean;
  omniDockWidth: number;
  selectedAccountId?: number;
  railWatchlistId?: string;  // dashboard right-rail watchlist; UI falls back to the first if absent/deleted
  safetyTourSeen: boolean;   // first-run safety tour finished or skipped (P7-03); default false
};
```
`liveTrading` is deliberately **not** in Settings.

`density`, `defaultOrderType`, `defaultTif` (as built, P8-03; edited in Settings →
Trading): `density` is read by every `DataTable` ("comfortable" makes all rows 44 px;
tables with row actions are comfortable anyway). The two defaults only pre-fill a new
order ticket (a prefilled price from another screen switches a type without a limit
price to `LIMIT`); every draft still goes through `validate_order` / `preview_batch`, and
Rust is authoritative. `update_settings` rejects `OTHER` / unknown values (`validation`).

`safetyTourSeen` (P7-03) only decides whether the safety tour (UI_SPEC §6.4) opens by
itself once the session is `connected`; the UI sets it to `true` when the tour is
finished or skipped. It gates nothing and enables nothing. Re-opening the tour from
Settings doesn't change it. A missing or malformed stored value reads as `false`.

**Single instance (prod build only).** In the `prod` build a second launch exits and the
running app shows and focuses its main window (also from the tray). Mock/dev builds have
no guard: they share the app identifier with prod, so a guard there would make
`pnpm tauri dev` focus a running prod app instead, or make two dev worktrees block each
other.

`trayMode` (as built, P5-04): on → a tray / menu-bar icon with "Show InvestPro" and
"Quit"; closing the main window hides it instead of closing, and the pollers keep
running while it is hidden (so alerts fire). While the main window is hidden (to the
tray, or minimized) the **quote poller polls only the `"alerts"` owner's instruments**;
the views' subscriptions stay registered but are skipped, and they poll again at once
when the window is shown. The portfolio poller keeps running (P&L rules). Hiding the
window to the tray also switches live trading off (SAFETY.md §7; `live-trading-changed`
is emitted); showing it again leaves it off. While hidden in tray mode, when alert
checking stops because the session leaves `connected` (401 / expired, locked, needs
passphrase, no key) or the client backs off after a 429, Rust sends **one** OS
notification per pause episode (title "InvestPro"; body "Alerts paused: reconnect
InvestPro" for a session stop, "Alerts paused: ClearStreet rate limit. InvestPro will
retry." for a 429; only when `notificationsAlerts` is on), and never more than one per
30 minutes overall. Hiding the window while already paused sends it too. The episode
ends when the session is `connected` again, or for a 429 once quote / portfolio polls
have succeeded for 3 minutes. On macOS clicking the Dock icon also shows it again. Off →
no icon; closing behaves as before. `update_settings` creates or removes the icon at
once.

### `commands/updates.rs` (task P7-01; prod build only)
`check_for_update() → UpdateCheck`, `install_update(version: string) → void`,
`get_available_update() → UpdateCheck | null` (P8-04).

```ts
type UpdateCheck = {
  available: boolean;
  currentVersion: string;  // the running version
  version?: string;        // offered version, only when available
  notes?: string;          // release notes from latest.json (plain text; never render as HTML)
  date?: string;           // publish date, RFC 3339
};
```

- Updates come from this repo's GitHub Releases:
  `https://github.com/tdfleming/investpro/releases/latest/download/latest.json`
  (`tauri.conf.json` → `plugins.updater`; packages signed with the Tauri updater key and
  verified against `plugins.updater.pubkey`). `tauri-plugin-updater` is used from Rust
  only; no updater or process permission is granted to any webview.
- **Mock/dev builds** (no `prod` feature): both commands reject with `blocked` "Updates
  are only available in release builds." (like single instance, the updater exists in
  the prod build only). The Settings card shows that sentence and no button.
- A prod build whose `pubkey` is still the placeholder `REPLACE_WITH_UPDATER_PUBKEY`
  rejects `check_for_update` with `blocked` "Updates aren't set up in this build.
  Download new versions from GitHub Releases."
- Nothing installs by itself: installs are started by the user (Settings → Updates). A
  failed `check_for_update` is `network` "Couldn't check for updates. Check your
  connection and try again."
- **Launch check (P8-04, prod build only):** once per launch, in the background, Rust
  runs the same check (`updater::startup_check`; skipped while the pubkey is the
  placeholder). Any error (offline, GitHub down, bad `latest.json`) is only logged
  (`tracing`, info level) and nothing is shown. A newer version is remembered exactly like
  a manual check's (so `install_update(version)` accepts it) and emitted to the main
  window as `update-available`. It never downloads or installs. Mock/dev builds never
  check.
- `get_available_update()`: the newer version the last check (launch or manual) offered,
  or `null` (no update, no check yet, the last check found nothing, or mock/dev build). No
  network call, never errors. The UI reads it once at start (the event may fire before
  the webview listens) and keeps it in the query cache with the event.
- `install_update(version)` installs only the version the last `check_for_update`
  offered (else `blocked` "Check for updates first."); a second call while one runs is
  `blocked` "The update is already being installed." Steps (`updater::install`):
  1. Refuse with `blocked` "An order change or option instruction is still being sent.
     Wait for it to finish, then install the update." while any order submit, replace,
     cancel, cancel-all or instruction request is being sent, or an instruction is in
     progress (`safety::order_changes_in_flight`, `InstructionsInFlight::any_busy`).
  2. Download and verify the package. Failure: `network` "Couldn't download the update.
     Nothing was installed. Try again later."; nothing else changes.
  3. Native confirm (UI_SPEC §6.3 "Install update"). Safe button → `cancelled_by_user`.
  4. Turn live trading off (the usual force-off path: `live-trading-changed {on:false}`,
     audit `live_off` if it was on).
  5. Check step 1 again (live trading stays off if refused).
  6. Install, then restart the app (`AppHandle::request_restart`). On Windows the
     installer closes the app and reopens it itself. The promise normally never settles
     because the app restarts. Install failure: `internal` "Couldn't install the update.
     Restart InvestPro; if it persists, download the new version from GitHub Releases."
  Nothing trading-related is retried; the API key is not involved.

---

## Events (Rust → UI, `app.emit(name, payload)`)

Payloads use camelCase for our wrapper fields; embedded API objects keep snake_case.

| Event | Payload | Emitted by | UI reaction |
|---|---|---|---|
| `session-changed` | `SessionState` | session, client on 401 | Route to `/connect`, `/unlock`, or show 401 banner. |
| `market-data` | `{ at: string; snapshots: MarketDataSnapshot[] }` | quote poller | `queryClient.setQueryData(['snapshot', id], …)` per snapshot. |
| `position-update` | `{ at: string; balances: AccountBalances; positions: Position[] }` | portfolio poller | Update `['balances']`, `['positions']`. |
| `order-update` | `{ at: string; accountId: number; open: Order[]; recentExecutions: Execution[]; unknown: { clientOrderId: string; state: 'checking'\|'found'\|'not_found' }[] }` | orders poller (2 s while orders are open, else 30 s); reconciliation (on every unknown-order state change, for the selected account). Both build the same payload. `unknown` lists the account's `checking` and `not_found` rows and rows `found` in the last 5 min; `dismissed`/`resubmitted` rows are never listed. | Update `['orders','open',accountId]`, `['executions','today',accountId]` (fills since New York midnight), `['orders','unknown',accountId]`; announce status changes in the live region; invalidate `['orders','all',accountId]` when the open set changed. `accountId` keys the cache even when `open` is empty. |
| `omni-response` | `{ accountId: number; responseId: string; threadId: string; status: ResponseStatus; parts: ResponseContentPart[]; final: boolean; continuedInResponseId?: string; error?: { code: string; message: string }; outputMessageId?: string }` | Omni poller | Render parts; when `final` stop spinner. If `error` is present (only on a `final` event), show `error.message` (already a user-facing sentence). `outputMessageId` (P8-05) = the response's `output_message_id` once ClearStreet reports it; the dock uses it as the `omni_feedback` target of a `succeeded` answer. |
| `market-status` | `{ at: string; isOpen: boolean; session: 'overnight'\|'pre_market'\|'regular'\|'after_hours'\|null; nextChange?: string }` | clock poller | Top-bar status; poll pacing. |
| `live-trading-changed` | `{ on: boolean }` | live.rs | Toggle appearance. |
| `poller-health` | `{ poller: 'quotes'\|'portfolio'\|'orders'\|'omni'\|'clock'; lastOkAt?: string; state: 'ok'\|'backing_off'\|'paused'\|'error'; message?: string; errorKind?: AppError['kind'] }` | every poller | Status bar. `errorKind` (P8-07) is the failed run's `AppError.kind` (only on a failure); `forbidden` / `network` drive the 403 / offline banners (UI_SPEC §6.2). |
| `rate-limited` | `{ until: string }` | client | Banner. |
| `alert-fired` | `{ alertId: string; message: string; at: string }` | alerts engine (main window only; after `last_fired_at` is written) | Highlight row, live region, refetch `["alerts"]`. (OS notification is sent from Rust.) |
| `preview-invalidated` | `{ token: string; reason: 'expired'\|'edited'\|'mode_changed' }` (`'mode_changed'` as built N1-03, § Novice redesign) | safety/ timer; `mode.rs` on a mode/money change | Disable Submit, show "Preview expired. Preview again." |
| `update-available` | `UpdateCheck` (`available: true`) | launch update check (P8-04; prod build only; main window) | Set `['update','available']`; the status bar shows "Update available" (UI_SPEC §4). Never installs. |

`omni-response` details (as built, Phase 4): emitted to the `main` window only.
`accountId` is the account the response was sent for; the UI ignores events for any other
account. `parts` are the API's parts unchanged (snake_case); the UI checks every part at
runtime and skips malformed ones. Polls at 1 s, then ×1.5 up to 5 s; an event is emitted only when status,
parts or `continuedInResponseId` changed, plus always for the final one. `steered` /
`merged` with a continuation → `final: false` and `continuedInResponseId` set; events for
the continuation's `responseId` follow at once (same `threadId`). An unknown API status is
terminal and arrives as `"other"`. The 15-minute limit never counts paused time: pollers
pause only while the session isn't connected, and that clears every Omni poll. `error` codes: `execution_interrupted` (message "Omni was
interrupted. Send your message again."), any other API failure code (message "Omni couldn't
finish that answer. Try again."), `unavailable` (the response can't be read any more: 4xx,
or a continuation loop; status `failed`), `timeout` (still not final after 15 min; polling
stops; status `failed` if it was still running).

The UI must call `unlisten()` for every `listen()` on unmount (wrap in a `useTauriEvent`
hook in `src/lib/events.ts`).

---

## Novice redesign: planned (N-phases)

**Status: planned (N-phases). None of these commands or events exists yet, except those
marked "As built" below.** Names,
arguments and types below are the contract for the N-tasks (`TASKS.md` § Novice
redesign); build them exactly as written, and update this section (drop "planned", add
"As built" notes) in the same change. Rules: `SAFETY.md` §9 (N-rules, C-rules). Screens:
`UI_SPEC.md` §10. Every command is registered in `lib.rs` and gets `allow-<command>` in
`capabilities/main.json` (main window only; the `chart` window still gets nothing). Same
conventions as above: camelCase args from TS, `#[serde(rename_all = "camelCase")]`
results, money/quantity/percent as decimal **strings**, `AppError` on failure.

**Changes to existing contracts (planned, with the phase that makes them):**
- `preview-invalidated.reason` gains `'mode_changed'` (N1; as built N1-03).
- `PreviewResult` gains `guided?: GuidedPreviewInfo` (N3), present only in Guided mode.
  As built (N3-02): `safety::guided::GuidedPreviewInfo` (Rust has no `types.rs`; it lives
  next to the gate), omitted (not `null`) in Pro mode; `paper_preview` always carries it
  (practice is Guided). `coolOffUntil` is RFC 3339 with milliseconds; `acknowledge` and
  `warnings` exactly as typed below; an allowed batch with nothing to say is
  `{ "warnings": [] }`.
- `preview_batch` gains an optional second argument `guidedPlanId?: string` (N3) that
  links the stored batch to a `GuidedOrderPlan` so Rust can write the journal entry at
  submit. Pro mode never sends it. As built (N3-04): TS `previewBatch(drafts,
  guidedPlanId?)`. Only used in Guided real money (the command ignores it otherwise, and
  the gate ignores it in Pro mode, logged). The plan must still be stored (else `blocked`
  "This trade plan expired. Plan the trade again."), be a real-money plan, and the drafts
  must be exactly `[plan.draft]` (else `blocked` "This order doesn't match its trade plan.
  Plan the trade again."), and (real money) be for the selected account (else `blocked`
  "This trade plan was for another account. Plan the trade again."); nothing is stored
  then. The batch keeps the plan's journal part
  (`StoredBatch.journal`). `paper_preview` behaves the same for practice plans.
- `preview_batch` / `submit_batch` apply the N-rules when `mode == 'guided'` (N3);
  `submit_batch` raises the N-5 acknowledgment dialog first when
  `guided.acknowledge` is set, and refuses before `coolOffUntil` (N-6). As built (N3-02):
  the decision is stored with the token, so `submit_batch` enforces it whatever the UI
  sends; a cool-off refusal is `blocked` with the N-6 message and keeps the token; the
  acknowledgment's safe button is `cancelled_by_user` and keeps the token;
  `resubmit_unknown_order` previews through the same rules. Same for `paper_preview` /
  `paper_submit`. SAFETY.md §9.2 "As built (N3-02)" lists the extra reads.
- `preview_replace` → `blocked` (`guided_replace`) in Guided mode; `submit_option_instruction`
  → `blocked` in Guided mode (N3). As built (N3-02), with the exact SAFETY.md N-1 / N-4
  messages, before any read; `submit_replace` is refused the same way in Guided mode.
- Every `mode`/`money` change forces live trading off (`live-trading-changed`) (N1; as built N1-03).
- `omni_*` commands are unchanged; in Guided mode Omni is reached from the coach dock's
  "Ask ClearStreet Omni" tab when entitled (UI_SPEC §10.9).

### Shared types (`src/lib/types.ts` mirrors `src-tauri/src/types.rs`)

```ts
type Mode = 'guided' | 'pro';
type Money = 'practice' | 'real';
type ModeState = {
  mode: Mode;
  money: Money;               // always 'real' when mode is 'pro'
  proUnlockedAt?: string;     // RFC 3339, last successful mode_set_pro
  canTurnOnPro: boolean;      // already unlocked, or plan accepted && knowledge check passed
  proBlockers: ('plan_not_accepted' | 'check_not_passed')[]; // empty once unlocked
  epoch: number;              // rises with every committed change; ignore older replies
};

type InvestorProfile = {
  goals: ('retirement' | 'house' | 'growth' | 'learning' | 'other')[];
  horizonYears: number;       // 1–50
  experience: 'none' | 'some' | 'experienced';
  drop20Reaction: 'sell_all' | 'sell_some' | 'hold' | 'buy_more'; // "If your investments fell 20%…"
  riskAnswers: Record<string, string>; // question id → answer id, from the static question set
  riskScore: number;          // 0–100, computed in Rust from the answers (never sent by the UI)
  hasEmergencyFund: boolean;
  hasHighInterestDebt: boolean;
  updatedAt: string;
};
type InvestorProfileInput = Omit<InvestorProfile, 'riskScore' | 'updatedAt'>;

type TargetMix = { corePct: string; companiesPct: string; cashPct: string }; // sum "100"
type GuidedLimits = {
  positionLimitPct: string;   // default "10", bounds 2–20
  hardCeilingPct: string;     // default "35", bounds positionLimitPct–35
  coolOffOverPct: string;     // default "20", bounds 5–20
  driftBandPct: string;       // default "5", bounds 2–15
};
type PlanInput = {
  title: string;              // 1–80 chars, e.g. "My plan"
  summary: string;            // plain-English policy, ≤ 4,000 chars (restricted markdown, UI_SPEC §10.12)
  targetMix: TargetMix;
  limits: GuidedLimits;
  reviewEvery: 'month' | 'quarter';
  wontDo: ('margin' | 'shorts' | 'options' | 'day_trading' | 'otc')[]; // shown in the plan; Guided enforces these anyway
  source: 'template' | 'coach' | 'user';
};
type PlanVersion = PlanInput & {
  version: number;            // 1, 2, …
  status: 'draft' | 'accepted' | 'superseded';
  createdAt: string;
  acceptedAt?: string;
};
type PlanVersionSummary = Pick<PlanVersion, 'version' | 'status' | 'title' | 'createdAt' | 'acceptedAt'>;

type PlanHealth = {
  at: string;
  status: 'on_track' | 'slightly_off' | 'needs_attention' | 'no_plan' | 'unknown';
  reasons: PlanHealthReason[]; // most important first
  mix: { corePct: string; companiesPct: string; cashPct: string } | null; // current, from positions
  money: Money;                // which account it was computed for
};
type PlanHealthReason = {
  kind: 'drift' | 'position_over_limit' | 'cash_low' | 'cash_high' | 'big_move'
      | 'earnings_soon' | 'unknown_order' | 'key_expiring' | 'history_short';
  severity: 'info' | 'warn';
  instrumentId?: string;
  symbol?: string;
  figures: Record<string, string>; // e.g. { weightPct: "14.2", limitPct: "10" }; UI_SPEC §10.3 phrases them
};

type GuidedOrderRequest = {
  instrumentId: string;       // UUID
  side: 'BUY' | 'SELL';
  amount: { dollars: string } | { quantity: string } | { all: true }; // all: SELL only
  orderType?: 'LIMIT' | 'MARKET';            // default LIMIT ("protected")
  limitPrice?: string;                        // only when the user changed "how"
  timeInForce?: 'DAY' | 'GOOD_TILL_CANCEL';   // default DAY
  reason: TradeReason;
  reasonNote?: string;                        // ≤ 280 chars
};
type TradeReason = 'core_plan' | 'long_term_belief' | 'rebalancing' | 'recommended'
                 | 'going_up_fast' | 'need_cash' | 'thesis_changed' | 'other';
type GuidedOrderPlan = {
  planId: string;             // uuid v7, kept in memory 10 min; input to coach_pretrade_review
  draft: OrderDraft;          // ready for preview_batch / paper_preview (source 'ticket')
  price: string;              // ask (BUY) / bid (SELL) used
  limitPrice: string;         // protected limit
  quantity: string;
  estimatedAmount: string;    // cost or proceeds
  weightBeforePct: string;
  weightAfterPct: string;
  cashAfter: string;
  facts: PretradeFact[];      // SAFETY.md §9.2 pre-trade facts, computed in Rust
  blocks: { code: GuidedBlockReason; message: string }[]; // empty = previewable
};
type PretradeFact = {
  kind: 'fits_plan' | 'over_limit' | 'core_over_target' | 'cash_after' | 'earnings_soon'
      | 'chasing' | 'panic_sell' | 'wash_sale_may' | 'recent_trade' | 'day_trade' | 'cool_off';
  level: 'ok' | 'warn' | 'block';
  figures: Record<string, string>;
};
type GuidedBlockReason = 'guided_instrument' | 'guided_otc' | 'guided_order_type'
  | 'guided_market_closed' | 'guided_tif' | 'guided_strategy' | 'guided_extended_hours'
  | 'guided_replace' | 'guided_no_short' | 'guided_margin' | 'guided_cash_unknown'
  | 'guided_option' | 'guided_concentration_ceiling' | 'guided_portfolio_unknown'
  | 'guided_day_trade_limit' | 'guided_day_trades_unknown';
type GuidedPreviewInfo = {
  coolOffUntil?: string;      // N-6; submit refused before this instant
  acknowledge?: { symbol: string; weightAfterPct: string; limitPct: string; kind: 'company' | 'core' }; // N-5
  warnings: ('day_trade_third')[];
};
```

### `commands/mode.rs` (N1; as built N1-03)
| Command | Args | Returns | Notes |
|---|---|---|---|
| `mode_get` | — | `ModeState` | |
| `mode_set_pro` | — | `ModeState` | N-8: needs a selected account (else `not_connected`); on the first unlock only, an accepted plan + knowledge check (else `blocked` with the N-8 message); then the native "Turn on Pro mode?" dialog naming the real-money account (safe → `cancelled_by_user`). Forces live trading off, drops tokens, audits `mode_change`, emits `mode-changed`. |
| `mode_set_guided` | — | `ModeState` | No dialog. Same side effects. Money returns to the last Guided money (default `practice`). |
| `mode_set_money` | `money: Money` | `ModeState` | Guided only (Pro → `blocked` "Practice is only available in Guided mode."). `real` raises the native "Use real money?" dialog; `practice` needs none. Same side effects. |
| `mode_pro_check_questions` | — | `{ questions: { id: string; text: string; options: { id: string; text: string }[] }[] }` | Static set (UI_SPEC §10.11), shipped with the app. |
| `mode_pro_check_submit` | `answers: Record<string, string>` | `{ passed: boolean; wrong: string[] }` | Passing = all correct. Stores `kv` `pro_check_passed_at`. Unlimited tries; `wrong` lists question ids. |

As built (N1-03): `src-tauri/src/mode.rs` (`ModeService` in `AppState.mode`) and
`commands/mode.rs`. `ModeState` (and the `mode-changed` payload) omits `proUnlockedAt`
until Pro was first unlocked; `proBlockers` is ordered plan, then check, and `mode_set_pro`
reports the first. Asking for the state already in effect (`mode_set_pro` in Pro,
`mode_set_guided` in Guided, `mode_set_money` with the current money) changes nothing:
no dialog, no side effects, returns the state. `mode_set_money` in Pro is `blocked` for
both values. `mode_set_money('real')` needs a selected account (`not_connected` otherwise)
because the dialog names it. After either dialog Rust re-checks the selected account; a different one (or a key being validated) → `blocked` "The account changed while you were confirming. Your mode didn't change. Try again." Free switching (user decision 2026-12-10): once `proUnlockedAt` is set, `canTurnOnPro` is true, `proBlockers` is empty and `mode_set_pro` needs only the dialog. First run: a new install is Guided + Practice; an existing install (any `audit_log` row) is Pro + Real with `proUnlockedAt` = now (SAFETY §9.1). Every committed change bumps `epoch`. A failed blockers read after a saved change is logged and the change is still returned and emitted. Practice money closes the Rust practice gate (SAFETY §9.1, N-9): real previews, submits, replace, option instructions and `set_live_trading(true)` are `blocked` "You're using practice money. Switch to real money in Settings → Mode to trade for real."; cancels stay allowed. Only one mode dialog at a time (a second → `blocked` "The
mode confirmation is already open."); a dialog whose flow sees another change commit
meanwhile → `blocked` "Your mode changed while the confirmation was open. Try again." A
safe button writes `audit_log` `dialog_declined`. Side-effect order on a change: live
trading forced off (`live-trading-changed {on:false}` + `live_off` only if it was on),
preview tokens dropped (`preview-invalidated {reason:'mode_changed'}`) and the replace
token dropped, `kv` `mode_state` saved, `audit_log` `mode_change` (`summary`
"guided/practice → guided/real"), then `mode-changed` (main window only), then (as built
in the N1 integration) plan health is recomputed for the new money and `plan-health` is
emitted, every committed change (not on a no-op request); a failed recompute is only
logged. That step runs under a 3 s timeout, so it can't hold the mode commands. The Pro check
questions are embedded from `src-tauri/resources/pro_check.json` (with answers, which
are never sent to the UI); `mode_pro_check_submit` lists unanswered questions in `wrong`
too.

### `commands/profile.rs` (N1; as built in N1-04)
| Command | Args | Returns | Notes |
|---|---|---|---|
| `profile_get` | — | `InvestorProfile \| null` | |
| `profile_save` | `profile: InvestorProfileInput` | `InvestorProfile` | Validates against the static question set (`validation`, `details` keyed by field). Rust computes `riskScore`. |

**As built (N1-04):** TS `profileGet()`, `profileSave(profile)`. Types and validation live in
`src-tauri/src/guided/plan.rs`. The static question set is
`src-tauri/resources/risk_questions.json` (embedded; `status: "draft"`, awaiting the user's
review like the broad-fund list). It has one question in `riskAnswers`: `priority`
("Which matters more to you?") → `avoid_losses` | `balance` | `growth`. The other About you
answers have their own fields. `riskScore` is the rounded mean (halves up) of four
0–100 values: the `priority` option (0/50/100), `drop20Reaction` (sell_all 0, sell_some 30,
hold 70, buy_more 100), `experience` (none 20, some 50, experienced 80) and the horizon band
(≤ 2 years 0, ≤ 10 years 50, ≤ 50 years 100). Field errors (`details` keys): `goals`
(empty or repeated), `horizonYears` (1–50), `riskAnswers.<questionId>` (missing, unknown
answer or unknown question). Unknown enum values or extra fields (e.g. a `riskScore` from
the UI) are refused when Tauri reads the argument, so they never reach validation. `goals`
are stored sorted.

### `commands/plan.rs` (N1; as built in N1-04)
| Command | Args | Returns | Notes |
|---|---|---|---|
| `plan_get` | — | `{ accepted: PlanVersion \| null; draft: PlanVersion \| null }` | |
| `plan_list_versions` | — | `PlanVersionSummary[]` | Newest first. |
| `plan_template` | — | `PlanInput` | Rules-based plan from the saved profile (no AI): mix by `riskScore` and horizon (UI_SPEC §10.2 table), default limits. `blocked` "Answer the About you questions first." without a profile. |
| `plan_save_draft` | `plan: PlanInput` | `PlanVersion` | Replaces the current draft (one draft at a time). Bounds per SAFETY.md §9.1 → `validation` with `details` keyed `targetMix.corePct`, `limits.hardCeilingPct`, …. |
| `plan_accept` | `version: number, createdAt: string` | `PlanVersion` | Draft → `accepted` (only if the draft still has that `createdAt`; else `blocked` "Your draft changed. Review it and accept again."); the previous accepted version → `superseded`. No dialog (no money moves). Recomputes and emits `plan-health`. |
| `plan_health` | — | `PlanHealth` | Rules-based (Rust, no AI) for the current money (`real`: positions/balances; `practice`: paper). |

**As built (N1-04):** TS `planGet()`, `planListVersions()`, `planTemplate()`,
`planSaveDraft(plan)`, `planAccept(version)`, `planHealth()`. Code: `guided/plan.rs`
(types, bounds, template), `guided/health.rs` (plan health), thin commands in
`commands/plan.rs`.
- `plan_save_draft` `details` keys: `title` (1–80 characters after trimming), `summary`
  (≤ 4,000), `targetMix.corePct` / `.companiesPct` / `.cashPct` (decimal 0–100; no
  exponent), `targetMix` ("These must add up to 100%."), `limits.positionLimitPct`,
  `limits.hardCeilingPct`, `limits.coolOffOverPct`, `limits.driftBandPct` ("Use a number
  from {lo} to {hi}."), `wontDo` (repeated item). Stored normalised: trimmed title,
  percents without trailing zeros ("10.0" → "10"), `wontDo` in a fixed order. `source`
  `'coach'` is accepted (coach drafts arrive in N5). The draft is replaced **in place**
  (it keeps its version number; `createdAt` = the save time); without a draft the next
  version number is used. `PlanVersion.source` comes from the `plan_versions.source`
  column.
- `plan_accept` on anything but the current draft → `blocked` "Only the current draft plan
  can be accepted. Reload the plan and try again." A draft saved again since the UI read it (each save gets a strictly later `createdAt`) → `blocked` "Your draft changed. Review it and accept again." A `createdAt` that isn't RFC 3339 → `validation` "The draft's date isn't valid. Reload the plan and try again." It then recomputes plan health and
  always emits `plan-health`; a failed recompute is only logged (the plan stays accepted).
- `plan_template`: title "My plan", the UI_SPEC §10.2 mix, D-N5 default limits,
  `reviewEvery: 'quarter'`, all five `wontDo` items, `source: 'template'`, and a short
  first-person summary (restricted markdown) built from the goals, horizon and mix; it adds
  a "Before I add more" note when there are no emergency savings or there is
  high-interest debt.
- `plan_health`: the current money comes from the mode service (`ModeService::current`
  in `mode.rs`, the single source of truth, which persists `kv` `mode_state`; first run =
  practice for a new install, D-N6; real for an existing one). As changed in the N1 integration: `guided/health.rs` no longer reads
  `kv` `mode_state` itself and uses the shared `mode::Money` type.
  Practice reads the paper account valued at a fresh snapshot (N2-02); without a practice
  account (or a held instrument without a price) the holdings are unknown (`mix: null`,
  status `unknown`, or `no_plan` without an accepted plan). With practice money
  `unknown_order` is never produced: it is about the real account's unconfirmed orders
  (N2-03, test `practice_health_has_no_unknown_order_from_the_real_account`). Real money reads
  balances and positions for the selected account (read-only GETs); a failed read gives
  `unknown` (logged), not an error.
- Portfolio value = `equity`; ≤ 0 → `unknown`. Mix: core = Σ `market_value` of positions on
  the broad-fund list (exact symbol **and** resolved instrument id, `learn::BroadFunds`);
  companies = Σ of every other non-`CASH` position (options included, shorts negative);
  cash = `equity − core − companies`. Percent figures have one decimal ("14.2", "10").
- Reasons (`figures` keys): `drift` `{bucket: 'core'|'companies', nowPct, targetPct,
  bandPct}` and `cash_low` / `cash_high` `{nowPct, targetPct, bandPct}` when more than
  `driftBandPct` from the target (`info`), more than twice the band (`warn`); needs an
  accepted plan. `position_over_limit` `{weightPct, limitPct, ceilingPct}` (`warn`) for a
  `COMMON_STOCK` that isn't a core fund above `positionLimitPct` (default 10 without a
  plan), biggest first. `big_move` `{changePct}` (`info`) when `instrument_price` vs
  `closing_price` (the last trading day's close) moved ≥ 5 % either way. `history_short`
  `{days}` (`info`) for each held `COMMON_STOCK` with fewer than 20 local `daily_closes`.
  `unknown_order` `{count}` (`warn`): `checking` / `not_found` unknown orders of the
  selected account. `key_expiring` `{days}` (`warn`): within the session's 7-day warning.
  **`earnings_soon` is not produced yet**: it needs each holding's instrument events, and
  no poller caches them (one extra GET per holding per poll); it stays in the type.
- Status: no accepted plan → `no_plan`; holdings unknown → `unknown`; any `warn` →
  `needs_attention`; an `info` `drift` / `cash_*` → `slightly_off`; else `on_track`
  (`big_move` and `history_short` alone don't change it). Order: `warn` first, then
  unknown_order, position_over_limit, drift, cash, key_expiring, earnings_soon, big_move,
  history_short.

### `commands/guided.rs` (N3; `guided_broad_funds` as built in N1-05)
| Command | Args | Returns | Notes |
|---|---|---|---|
| `guided_plan_order` | `req: GuidedOrderRequest` | `GuidedOrderPlan` | Guided mode only (else `blocked`). Fresh snapshot + instrument + positions + balances (paper in practice). Converts dollars → quantity and the protected limit (SAFETY.md §9.2), runs `guided::rules::check` and `guided::facts`. Sends nothing; previews nothing. |
| `guided_broad_funds` | — | `{ symbol: string; instrumentId: string \| null; name: string; whatItIs: string }[]` | The shipped broad-fund list (static), ids resolved once per session. |
| `guided_instrument_fit` | `instrumentId: string` | `InstrumentFit` | Added 2026-12-10 (user decision) for the "How it fits your plan" card (UI_SPEC §10.5). Guided mode only (else `blocked`). Read-only, no AI: current money's holdings and the accepted plan. Creates no plan, draft or order. |

```ts
type InstrumentFit = {
  money: Money;
  instrumentId: string;
  symbol: string;
  owned: { value: string; weightPct: string | null } | null;  // null = you don't own any
  exampleAmount: string;        // "1000.00", the example purchase
  weightAfterPct: string | null; // with the example added; null = portfolio value unknown
  limitPct: string | null;      // null = no single-position limit applies (broad funds, N-5)
  overLimit: boolean;           // weightAfterPct > limitPct, decided in Rust on unrounded values
  sector: string | null;        // null = unknown, or a fund
  sameSectorCount: number | null; // OTHER held companies in that sector; null = can't tell
  asOf: string;
};
```
Percents have at most one decimal ("14.2", "10"). Holdings that can't be read are an error, never "you don't own any".
A holding whose sector can't be read makes `sameSectorCount` `null`, not a lower count.

**As built (N4-05):** `commands/guided.rs` `instrument_fit`, with the holdings, limits and
weight maths of `guided_plan_order`.
- `blocked`: "How it fits your plan is only available in Guided mode."; "Your mode or account
  changed. Try again." (during the reads; the result is dropped); "Create a practice account
  first."; "Options are view-only in Guided mode." / "Guided mode trades stocks and funds
  only."; "No live price for {SYM} right now." (a held practice position). A bad id →
  `validation`; real money without an account → `not_connected`.
- Percents are written like those of `guided_plan_order`: at most one decimal, "10" for 10.0.
- Sectors: one `fundamentals` read per held company, 4 at a time, 10 s in all, remembered for
  24 hours. More than 30 other companies → `sameSectorCount` `null` without reading them. The
  API doesn't say what is a fund: one that isn't on the broad-fund list counts as a company,
  and usually has no sector, which makes the count `null`.

**As built (N1-05):** `guided_broad_funds` (TS `guidedBroadFunds()`, type `BroadFund`) works
in both modes. The list is `src-tauri/resources/broad_funds.json`, embedded at build time
(`include_str!`) and parsed by `learn.rs` (`learn::broad_funds()`, `learn::BroadFunds`; meant
to be reused by `plan_health` and the N-5 core exemption rather than parsed again). Each symbol is resolved with a
read-only `GET /v1/instruments/{symbol}`, kept only when the returned `symbol` matches
exactly. "Once per session" = once per app run: the first complete resolution is cached in
memory (`AppState.broad_funds`). A symbol ClearStreet doesn't know (4xx) or that resolves to
another symbol is logged (`warn`, with the symbol list) and gets `instrumentId: null`; that
is never an error. A transport/session failure (not connected, network, 401/403, 429, 5xx)
stops the lookups (no hammering), returns the whole list with `null` ids, and isn't cached,
so the next call tries again. As changed by review fix M2: a run that leaves any id unresolved is marked incomplete; the ids that did resolve are kept, and the next call retries no sooner than 5 minutes after the failure. Resolution is single-flight (a call during a run returns the current list without a second run). `plan_health` uses only a complete list: while it is incomplete, a held symbol on the broad-fund list is unclassified, so the mix is `null` and the status `unknown` (never counted as a company). The UI (`useBroadFunds`) refetches every 5 minutes while any id is `null`. The command itself only fails with `internal` if the shipped
file can't be parsed (unit tests parse it). The file also carries `status`/`reviewedOn` and a
per-fund `reviewNote` for the reviewer; neither is sent to the UI.

**As built (N3-03):** `guided_plan_order` (TS `guidedPlanOrder(req)`, types
`GuidedOrderRequest`, `GuidedOrderPlan`, `PretradeFact`, `TradeReason` in `types.ts`).
Rust: `commands/guided.rs` (`plan_order` service, pure `build_plan`, `GuidedPlanner` in
`AppState.guided_plans`), `guided/convert.rs`, `guided/facts.rs`.
- Outside Guided mode → `blocked` "Guided trades are only available in Guided mode." (no
  request made). Bad input → `validation` with `details` keyed `instrumentId`, `side`,
  `amount`, `orderType`, `timeInForce`, `limitPrice`, `reason`, `reasonNote` ("Use 280
  characters or fewer."). `{ all: true }` on a SELL with nothing held → `validation` with
  the N-2 text "Guided mode can't sell more than you own. You own 0 of {SYM}.".
- Reads, all `GET`: real money → balances, positions, open orders (all required; a failure
  is the error) and the last 30 days of executions (optional); practice → the paper account
  (none → `blocked` "Create a practice account first."), its positions valued at a fresh
  snapshot, open paper orders and the last 30 days of practice fills. Then the instrument, a
  snapshot (the instrument plus any open MARKET BUY's instrument), the accepted plan
  (defaults without one), the broad-fund list, instrument `events` (optional) and, only
  when needed, the market-hours calendar (weekdays if it can't be read).
- Conversion per SAFETY.md §9.2. A user `limitPrice` (LIMIT) replaces the protected
  limit. MARKET converts and estimates at N-3's prices (BUY ask × 1.01, SELL bid) and the
  draft carries no limit; `limitPrice` still reports the protected limit. `quantity` /
  `{ all }` are used as given (V-4 and the N-rules check them at preview).
- `estimatedAmount` = quantity × that price (2 dp). `cashAfter` = N-3 `cash_left` (settled
  cash or practice cash − open BUYs at limit, or last price × 1.01 for MARKET) − cost, or +
  proceeds for a SELL. `weightBeforePct` / `weightAfterPct` (1 dp) are **omitted** when the
  portfolio value is unknown (≤ 0, or a practice holding has no price); the TS type marks
  them optional.
- `draft`: new `draftId` (uuid v7), exact symbol, `instrumentId`, `SOR`, `extendedHours:
  false`, `source: 'ticket'`.
- ~~`blocks` is always empty for now~~ As built (N3 integration): `blocks` comes from
  `guided::rules::check` (the same function `preview_batch` / `paper_preview` run) on the
  plan's draft, with the inputs `safety::guided::check_batch` uses: holdings and open
  orders (`HoldingFacts` / `OpenOrderFacts`; practice via
  `paper::engine::paper_open_order_facts`), equity and settled (or practice) cash, margin
  facts (balances `margin_type` + the session's subtype), the accepted plan's limits, the
  broad-fund list, fresh quotes from the plan's snapshot (the instrument plus open BUYs
  without a limit), a fresh market-hours read **only for a MARKET order**
  (`safety::guided::market_hours_now`), and for a real margin account under 25,000 the
  N-7 window's holidays (`safety::guided::recent_holidays`, the planner's calendar) and the
  30-day executions the plan already read. At most one block (the rules stop at the first).
  `GuidedBlock.code` is `GuidedBlockReason` in Rust (serialised as its `.code()`, e.g.
  `"guided_concentration_ceiling"`), `message` the rule's exact text. Other refusals of the
  rules (an amount too large, no live price for a MARKET order) fail the plan like they
  would fail the preview. The preview stays authoritative (fresh reads, no cache).
- **Read cache (plan path only).** The UI re-plans as the user types, so
  `guided_plan_order` keeps, in memory (`GuidedPlanner`), the last 30 days of executions
  per real account and an instrument's `events` (earnings dates) for **20 s**
  (`READ_CACHE_SECONDS`); a failed read isn't cached. Balances, positions, open orders,
  the instrument and the snapshot are still read on every call. `preview_batch`,
  `paper_preview` and `check_batch` never use this cache.
- The stored plan also keeps the accepted plan's version (`planVersion` in the journal).
- Stored in memory for 10 minutes keyed by `planId` with the money, `reason` and
  `reasonNote` (for the journal and `guidedPlanId`); at most 200 plans (oldest dropped).

The flow after `guided_plan_order`: real money → `preview_batch([plan.draft])` →
`submit_batch(token)`; practice → `paper_preview([plan.draft])` → `paper_submit(token)`.
The journal entry is written by Rust at submit (from `reason`, `reasonNote` and the
facts), linked to the client order id or paper order id: `preview_batch`
and `paper_preview` take an optional `guidedPlanId?: string` second argument that links
the stored batch to the plan.

### `commands/paper.rs` (N2)
```ts
type PaperAccount = { id: string; startingCash: string; cash: string; equity: string;
  marketValue: string; createdAt: string; resetCount: number };
type PaperPosition = { instrumentId: string; symbol: string; name: string; quantity: string;
  avgPrice: string; costBasis: string; lastPrice: string | null; marketValue: string | null;
  unrealizedPnl: string | null; unrealizedPnlPct: string | null };
type PaperOrder = { id: string; draft: OrderDraft; status: 'open' | 'filled' | 'cancelled' | 'expired' | 'rejected';
  limitPrice?: string; filledPrice?: string; filledAt?: string; rejectReason?: string;
  createdAt: string; updatedAt: string };
type PaperFill = { id: string; orderId: string; instrumentId: string; symbol: string;
  side: Side; quantity: string; price: string; at: string };
type PaperSubmitResult = { filled: PaperOrder[]; open: PaperOrder[]; rejected: PaperOrder[] };
```
| Command | Args | Returns | Notes |
|---|---|---|---|
| `paper_get_account` | — | `PaperAccount \| null` | One practice account per app install. |
| `paper_create_account` | `startingCash: string` | `PaperAccount` | 1,000–1,000,000, whole dollars (`validation` `details.startingCash`). Fails if one exists. |
| `paper_reset_account` | `startingCash: string` | `PaperAccount` | Native confirm "Reset practice account?" (UI_SPEC §10.11); deletes paper orders/fills/positions (journal kept, marked practice), `resetCount + 1`. |
| `paper_get_positions` | — | `PaperPosition[]` | Valued from the quote poller cache (owner `"paper"`). |
| `paper_list_orders` | `filter: { status?: 'open' \| 'all' }` | `PaperOrder[]` | Newest first, 200 max. |
| `paper_list_fills` | `pageToken?: string` | `{ items: PaperFill[]; nextPageToken?: string }` | 50 per page. |
| `paper_preview` | `drafts: OrderDraft[], guidedPlanId?: string` | `PreviewResult` | Guided practice only. V-rules + N-rules (SAFETY.md §9.2) against paper state; entries computed locally (no ClearStreet preview call); stores a paper token (60 s, single use, own map, never usable by `submit_batch` and vice versa). |
| `paper_submit` | `token: string` | `PaperSubmitResult` | N-5 acknowledgment dialog first if needed, N-6 cool-off, then the native "Practice order" dialog (no live trading needed, N-9). Fills from a **fresh** snapshot: MARKET BUY at ask / SELL at bid; LIMIT fills at once if marketable (at ask/bid), else rests `open` and fills on a later quote poll that crosses; DAY expires at 16:00 ET. No snapshot → `rejected` "No live price right now." No partial fills, no fees. Emits `paper-update`. |
| `paper_cancel_order` | `orderId: string` | `void` | No dialog (no money). Only `open` orders. Emits `paper-update`. |

As built (N2-02): `src-tauri/src/commands/paper.rs` (thin wrappers and the dialogs) over
`src-tauri/src/paper/engine.rs` (fill engine); TS wrappers `paperGetAccount` …
`paperCancelOrder` in `src/lib/ipc.ts`, types `PaperAccount`, `PaperPosition`,
`PaperOrder`, `PaperFill`, `PaperSubmitResult`, `PaperFillsPage`, `PaperOrderFilter`,
`PaperUpdate` in `src/lib/types.ts`. Differences and decisions:
- **Every** `paper_*` command is `blocked` "You're using real money. Switch to practice
  money in Settings → Mode to use your practice account." while the money is real (the
  table only said "Guided practice only" for `paper_preview`). `paper_submit` checks again
  after its dialog.
- `paper_list_orders`: `filter.status` absent means all (an unknown value is
  `validation`, `details.status`). Open DAY orders past their close are expired before
  the list is read.
- `paper_list_fills`: newest first; `pageToken` is the opaque string from the previous
  page.
- `paper_preview`: the token starts `pt-` (real tokens start `pv-`); the entries' ids are
  the paper order ids (`pp-…`) the submit will use; figures are local estimates (MARKET at
  ask/bid from a fresh snapshot). Mode changes and resets drop paper tokens silently (no
  `preview-invalidated`). Shapes practice can't hold (short sells, options, stops,
  extended hours, IOC/FOK/other TIFs…) and sells beyond the paper holding (counting
  earlier drafts in the batch) **fail the whole preview** with `blocked` and the
  N-1/N-4 message or "You can't sell more than you own. You own {n} of {symbol}." (no
  token is stored), matching SAFETY.md §9.2; only a draft without a live price to
  estimate from is a rejected entry (`errorType` `NO_PRICE`). The N-rules are a no-op
  hook until N3. A quantity above 1,000,000,000 is `validation`
  (`details["<draftId>.quantity"]` "Enter 1,000,000,000 shares or fewer."); an estimate
  too large to compute is `validation` "That amount is too large.". If a reset or a
  mode/money change happens while the preview runs (the mode epoch and money are
  captured before its reads), nothing is stored and it is `blocked` "Your practice
  account or mode changed. Preview again."
- `paper_submit`: no partial fills; a resting BUY has **no cash reserved**: cash is
  re-checked when it fills and a fill that no longer fits is `rejected`. DAY expiry is the
  next 16:00 New York on a weekday (DST-safe; market holidays not skipped). Resting orders
  fill on any polled quote that crosses (quote owner `"paper"`, a reserved background
  owner like `"alerts"`), whatever the session, but only from a quote whose side's
  timestamp (`ask_timestamp` for a BUY, `bid_timestamp` for a SELL) is at or after the
  order's `createdAt`; a snapshot without that timestamp is skipped for resting fills. A
  60 s timer sweeps DAY expiry. A fill whose amount is too large to compute is
  `rejected` "That amount is too large.". If a submit or poll fails part-way, what
  already happened is still emitted (`paper-update`, plan health) before the error.
- `paper_reset_account`: audit row `paper_reset` on confirm, `dialog_declined` on the safe
  button. Emits `paper-update` and, when it changed, `plan-health`.

### `commands/journal.rs` (N3; as built N3-04)
```ts
type JournalEntry = {
  id: string;                 // uuid v7
  money: Money;
  kind: 'trade' | 'note';
  instrumentId?: string; symbol?: string; side?: Side;
  reason?: TradeReason; reasonNote?: string; note?: string;
  reasonTag?: TradeReason;    // the coach's reading of reasonNote when reason is 'other' (N5-06)
  facts: PretradeFact[];      // what the check showed at the time
  coachSummary?: string;      // the coach check's text at the time, if any (plain text)
  priceAtTime?: string; quantity?: string; estimatedAmount?: string;
  planVersion?: number;
  clientOrderIds: string[];   // real: ip-…; practice: paper order ids
  outcome: 'submitted' | 'not_sent' | 'cancelled' | 'filled' | 'unknown' | null;
  outcomeNote?: string;       // user's later reflection, ≤ 2,000 chars
  createdAt: string; updatedAt: string;
};
```
| Command | Args | Returns | Notes |
|---|---|---|---|
| `journal_list` | `filter: { money?: Money; instrumentId?: string; from?: string; to?: string; pageToken?: string }` | `{ items: JournalEntry[]; nextPageToken?: string }` | 50 per page, newest first. |
| `journal_add` | `entry: { money: Money; instrumentId?: string; note: string }` | `JournalEntry` | A free note (kind `note`), 1–2,000 chars. Trade entries are written by Rust at submit, never by this command. |
| `journal_update` | `id: string, patch: { outcomeNote?: string; note?: string }` | `JournalEntry` | Only the user's own text; reason, facts, prices and links are immutable. |

**As built (N3-04):** `src-tauri/src/commands/journal.rs` (thin wrappers, every mode) over
`src-tauri/src/guided/journal.rs`; TS `journalList(filter?)`, `journalAdd(entry)`,
`journalUpdate(id, patch)`, types `JournalEntry`, `JournalOutcome`, `JournalFilter`,
`JournalPage`, `JournalNewNote`, `JournalPatch` in `types.ts`.
- `journal_list`: `filter` optional; `from` / `to` are RFC 3339 (`to` exclusive) or a
  `YYYY-MM-DD` New York date (`to` through the end of that day); `instrumentId` must be a
  UUID; `pageToken` is the last id of the previous page (opaque; a bad one is
  `validation` `details.pageToken`). Optional fields are omitted when absent; `outcome` is
  `null` for notes.
- `journal_add`: the note is trimmed, 1–2,000 characters (`validation` `details.note`:
  "Write a note first." / "Use 2,000 characters or fewer."); `instrumentId` optional
  (UUID); no symbol is looked up.
- `journal_update`: the patch is read with unknown fields refused (so `reason`, `facts`,
  prices, `clientOrderIds`, `outcome`… can't even be sent); each text trimmed, ≤ 2,000
  characters; an empty string clears it, except a note entry's own `note`; unknown id →
  `blocked` "That journal entry doesn't exist.".
- Trade entries (Rust only): written after the native dialog(s) were confirmed and the
  token consumed, before the request (real: before the `submit_started` audit row; if the
  entry can't be written nothing is sent) / before any paper order is placed; a declined
  dialog writes nothing. Content from the plan: `reason`, `reasonNote`, `facts`, `price`
  (as `priceAtTime`), `quantity`, `estimatedAmount`, the accepted plan's version;
  `clientOrderIds` are the batch's client ids (`ip-…`) or paper order ids (`pp-…`). Real
  entries keep the account id. Outcomes: DB_SCHEMA.md `0005` as built. Pro submits and
  submits without a `guidedPlanId` (e.g. "Send again") write nothing.

### `commands/coach.rs` (N4, N5, N6)
```ts
type CoachModel = 'claude-opus-5-5' | 'claude-sonnet-5-5' | 'claude-haiku-5-5';
type CoachEffort = 'low' | 'medium' | 'high' | 'xhigh' | 'max';
type CoachRoute = 'explain_term' | 'ask' | 'company_summary' | 'pretrade_review'
  | 'daily_brief' | 'monthly_review' | 'nl_screener' | 'nl_alert' | 'rebalance'
  | 'plan_draft' | 'trade_reason_tag' | 'thesis_revisit';
type CoachStatus = {
  enabled: boolean;           // consented (current version) && key set && not opted out
  consentedVersion: number | null;
  currentConsentVersion: number;
  keySet: boolean;            // never any part of the key
  optedOut: boolean;
  month: string;              // "2026-12" (local calendar month)
  spent: string;              // USD, e.g. "3.42"
  cap: string;                // USD, default "10.00" (OQ-3)
  capReached: boolean;
  build: 'mock' | 'prod';     // mock → fake coach endpoint
};
type CoachConsent = {
  version: number;
  sent: { item: string; detail: string }[];     // UI_SPEC §10.10 lists the exact rows
  neverSent: string[];
  provider: string;           // "Anthropic (Claude)"
  retentionNote: string;
};
type CoachSettings = {
  monthlyCap: string;         // "1.00"–"100.00"
  routes: Record<CoachRoute, { model: CoachModel; effort: CoachEffort }>; // defaults below
};
type CoachScreenContext = {
  screen: 'today' | 'discover' | 'holdings' | 'instrument' | 'trade' | 'journal' | 'learn' | 'practice' | 'other';
  instrumentId?: string;
  guidedPlanId?: string;
  termId?: string;
  lessonId?: string;
};
type Figure = { value: string; format: 'money' | 'signedMoney' | 'price' | 'qty' | 'pct' | 'pctRaw' | 'date' | 'text';
  label: string; source: CitationSource; asOf: string };
type CitationSource = 'positions' | 'balances' | 'plan' | 'profile' | 'quote' | 'fundamentals'
  | 'news' | 'transcript' | 'analysts' | 'events' | 'journal' | 'lesson' | 'glossary' | 'portfolio_history' | 'paper';
type Citation = { id: string; source: CitationSource; label: string; asOf: string;
  instrumentId?: string; newsUrl?: string /* plain text only, never a link */;
  // News: `label` is the publisher; the article's own headline is only for the source details.
  headline?: string };
type CoachAnswer = {
  answerId: string;           // uuid v7
  route: CoachRoute;
  model: CoachModel;          // requested
  servedBy: string;           // `model`, or response.model after a fallback
  text: string;               // restricted markdown (UI_SPEC §10.12) with {{fig:id}} and [[c:id]] tokens
  figures: Record<string, Figure>;
  citations: Citation[];
  // Spans in `text` (C-5), in UTF-16 code units (JavaScript string indexes): Rust must
  // convert from byte offsets, or non-ASCII text is underlined in the wrong place.
  unverified: { start: number; end: number }[];
  removedSentences: number;   // C-8 replacements
  asOf: string;
  cached: boolean;
  costUsd: string;            // this answer's cost ("0.0000" when cached)
};
type CoachProposal =
  | { kind: 'order'; proposalId: string; lines: string[]; explanation: string }
  | { kind: 'rebalance'; proposalId: string; lines: string[]; explanation: string }
  | { kind: 'alert'; proposalId: string; rule: AlertRuleInput; name: string; explanation: string }  // name: ClearStreet's
  | { kind: 'screener'; proposalId: string; request: ScreenerSearchRequest; plainFilters: string[]; dropped: string[] }
  | { kind: 'plan_change'; proposalId: string; plan: PlanInput; changes: string[]; coachError?: AppError };
type ProposalDrafts = {
  drafts: OrderDraft[];
  notAdded: { symbol: string; message: string }[];
  facts: Record<string, PretradeFact[]>;   // by draftId: what the journal records as shown
  names: Record<string, string>;           // by draftId: ClearStreet's name of the instrument
};
type PretradeReview = { facts: PretradeFact[]; answer: CoachAnswer | null; coachError?: AppError };
```

Route defaults (user decision 2026-12-10, OQ-1): `claude-haiku-5-5` for the cheap routes `explain_term`, `nl_screener`, `nl_alert` and `trade_reason_tag`; `claude-opus-5-5` for every other route. The model per route stays configurable. Haiku routes send no `fallbacks` field and no `anthropic-beta` fallback header (server-side refusal fallback isn't available on Haiku 5.5); a `refusal` there shows the normal "Coach unavailable" state.

| Route | Effort | Output | Streamed | `max_tokens` | Tools |
|---|---|---|---|---|---|
| `explain_term` | low | text | no | 2,000 | glossary, lesson |
| `ask` | medium | text | yes | 16,000 | all read tools |
| `company_summary` | medium | JSON schema (sections) | no | 8,000 | instrument, fundamentals, news, events, analysts, transcript excerpt (no plan or holdings: the card is about the company only) |
| `pretrade_review` | medium | JSON schema (one note per fact + summary) | no | 4,000 | none (facts in the prompt) |
| `daily_brief` | medium | text | yes | 16,000 | holdings, news, events, plan health |
| `monthly_review` | high | text | yes | 32,000 | journal, holdings, portfolio history, plan |
| `nl_screener` | low | JSON schema (`ScreenerSearchRequest` subset) | no | 4,000 | screener catalog |
| `nl_alert` | low | JSON schema (`AlertRuleInput`) | no | 2,000 | instrument search |
| `rebalance` | high | JSON schema (orders) | no | 16,000 | holdings, balances, plan, quotes, broad funds |
| `plan_draft` | medium | JSON schema (`PlanInput`) | no | 8,000 | profile, broad funds |
| `trade_reason_tag` | low | JSON schema (tag) | no | 500 | none |
| `thesis_revisit` | medium | text | no | 4,000 | journal, holdings, news, events |

| Command | Args | Returns | Notes |
|---|---|---|---|
| `coach_status` | — | `CoachStatus` | No network. |
| `coach_consent_text` | — | `CoachConsent` | Static per version. |
| `coach_consent_accept` | `version: number` | `CoachStatus` | `version` must equal `currentConsentVersion` (else `validation` "The consent text changed. Please review it again."). Clears `optedOut`. |
| `coach_opt_out` | — | `CoachStatus` | Stops at once: cancels running requests, clears the in-memory conversation. Cache and usage rows stay (local only). |
| `coach_set_key` | `key: string, passphrase?: string` | `CoachStatus` | C-1: validates with `GET /v1/models?limit=1` (401 → `validation` "That Anthropic key was rejected."; a key scoped to the whole organization → `validation` "This key covers your whole Anthropic organization. Create one for a single workspace and paste that instead.", also from any later coach request), saves to the keychain (Linux fallback needs `passphrase`, OQ-7). Never echoes. |
| `coach_forget_key` | — | `CoachStatus` | Native confirm "Remove the coach key?" (safe → `cancelled_by_user`), then deletes it. |
| `coach_get_settings` | — | `CoachSettings` | |
| `coach_update_settings` | `patch: Partial<CoachSettings>` | `CoachSettings` | Models only from `CoachModel`; cap bounds `validation`. |
| `coach_usage` | `month?: string` | `{ month: string; spent: string; cap: string; requests: number; byRoute: { route: CoachRoute; requests: number; spent: string }[] }` | From `coach_usage` rows. |
| `coach_ask` | `req: { conversationId?: string; text: string; context: CoachScreenContext }` | `{ requestId: string; conversationId: string }` | Text 1–4,000 chars, sent as typed. Streams `coach-response`. Conversation kept in memory only (OQ-10), cleared on account switch, session change, mode change and opt-out. |
| `coach_cancel` | `requestId: string` | `void` | Drops the stream; the partial answer is not cached; tokens already used are still counted. |
| `coach_explain_term` | `termId: string, context?: CoachScreenContext` | `CoachAnswer` | Cached by (term, prompt version, model) for 30 days. The static glossary definition shows first; this is the "Ask the coach about this" follow-up. |
| `coach_company_summary` | `instrumentId: string, refresh?: boolean` | `CoachAnswer` | Cached per instrument per New York day, the same for every account and kind of money. Streamed inside Rust (a long answer may take over 60 s), but nothing partial reaches the UI. |
| `coach_pretrade_review` | `guidedPlanId: string` | `PretradeReview` | `facts` always (Rust); `answer` only when the coach is enabled; a coach failure fills `coachError` and never blocks the trade flow. |
| `coach_daily_brief` | `refresh?: boolean` | `{ cached: CoachAnswer } \| { requestId: string }` | Cached per New York day (OQ-9: on demand). |
| `coach_monthly_review` | `month: string, refresh?: boolean` | `{ cached: CoachAnswer } \| { requestId: string }` | `month` = "YYYY-MM", a finished month only. |
| `coach_thesis_revisit` | `instrumentId: string` | `CoachAnswer` | Uses the journal's buy reasons for it. |
| `coach_nl_screener` | `text: string` | `CoachProposal` (`screener`) | Filters checked with `run_screener` validation; never run until the user presses Run. |
| `coach_nl_alert` | `text: string` | `CoachProposal` (`alert`) | Rule checked with `save_alert` validation; saved only by the user. |
| `coach_rebalance` | — | `CoachProposal` (`rebalance`) | Needs an accepted plan. |
| `coach_plan_draft` | — | `CoachProposal` (`plan_change`) | From the saved profile; the user edits and saves it with `plan_save_draft`. Falls back to `plan_template` when the coach is off. |
| `coach_proposal_to_drafts` | `proposalId: string` | `ProposalDrafts` | N-10 / C-4. Proposals live in memory 30 min, dropped on mode/money/account/session change (then `validation` "This suggestion has expired. Ask the coach again."). |
| `coach_feedback` | `answerId: string, rating: 'up' \| 'down', comment?: string` | `void` | Stored locally only (`coach_cache.feedback`); never sent anywhere. |

**As built (N4-02):** `coach_status`, `coach_consent_text`, `coach_consent_accept`,
`coach_opt_out`, `coach_set_key`, `coach_forget_key`, `coach_get_settings`,
`coach_update_settings` and `coach_usage`. Details:
- `spent` is rounded up to a cent and leaves out requests still running; `capReached` is
  `spent >= cap`. A request whose worst case doesn't fit is refused before that (SAFETY §9.4).
- `coach_consent_text`: `detail` is `""` for a row without one.
- `coach_set_key`: before consent → `blocked` "Review what the coach sends and accept it
  first."; empty → `validation` `details.key` "Paste your Anthropic API key."; no connection →
  `network` "Couldn't reach Anthropic. Check your connection and try again."; Linux without
  `passphrase` → `validation` `details.passphrase`; a passphrase that doesn't open the
  ClearStreet key file → the errors of `unlock_key_file`; opt-out or key removal meanwhile →
  `cancelled_by_user`. The previous key stays on every error.
- `keySet` is `false` while the Linux key file is locked. `unlock_key_file` and
  `set_key_file_passphrase` also open or re-save the coach's file.
- `coach_update_settings`: `routes` may hold only some routes; the others don't change. A cap
  outside the bounds → `validation` `details.monthlyCap`.
- `coach_usage`: a bad `month` → `validation` `details.month` "Use a month like 2026-12.".
- `coach_opt_out` and `coach_forget_key` can fail to save or delete. The coach is then off for
  this run all the same, and the error is UI_SPEC §10.10's text: read `coach_status` again
  after an error.
- Any coach request while the coach is off → `blocked` "The coach is off. Turn it on in
  Settings."; over the cap → `blocked` with C-10's text.

**As built (N4-04, N4-05), Rust:** `coach_ask`, `coach_cancel`, `coach_explain_term`,
`coach_company_summary`, `coach_feedback` (`coach/{service,chat}.rs`, `coach/routes/`).
- The three answer commands check in this order: coach on (else `blocked`, also when the
  answer is stored; a stored answer is fine at the cap), input (`validation` with
  `details.text`, `details.termId` or `details.instrumentId`), ClearStreet connected (else
  `not_connected`: without the account names the app can't keep them out of a request).
- `coach_ask` returns those as command errors. Everything later, the cap included, is the
  final event. The request starts 200 ms after the command has its ids, so events don't
  arrive first; still, listen once for the whole app rather than after the reply.
- Events of one request: any number of `streaming` and `tool`, then exactly one of `done`
  (with `answer`), `refused` or `error` (with `error`), `cancelled` (neither). Nothing
  follows it. `answer` replaces the streamed text.
- A `conversationId` the app doesn't have (cleared, or pushed out: 10 are kept) starts a new
  conversation; the reply has its new id, so always take the id from the reply. The last 10
  turns are sent. Only a `done` answer becomes a turn. A second question while the first is
  running → `blocked` "The coach is still answering. Wait, or press Stop.".
- Account switch, any session state other than connected, a pasted key, any mode or money
  change, opt-out and removing the coach key drop all conversations and end running requests:
  `cancelled` for `coach_ask`, the error `cancelled_by_user` for the other two.
- `coach_cancel` with an unknown or finished id does nothing.
- An answer over the size limits (SAFETY §9.4) → `api` "The coach's answer was too long to show.
  Try a shorter question.".
- `coach_explain_term`: `context` is accepted but not sent, because the stored answer is
  shared by every screen.
- `coach_company_summary`: `text` has the five `### ` sections of UI_SPEC §10.5, with titles
  from Rust. Unusable JSON from the model → `internal` "Coach unavailable. Try again in a
  moment.", nothing stored. No tool gives data about similar companies, so the last section
  often says that it can't compare.
- `coach_feedback` works while the coach is off; rating again replaces. An answer the app no
  longer knows → `validation` `details.answerId`; a comment over 1,000 characters →
  `details.comment`. `ask` answers can be rated until the conversations are cleared.

**N5 decisions (contract for N5-01…N5-06):**
- **No order suggestions in chat.** `ask` has no proposal tool, so `coach-response` carries no
  `proposals` and Rust makes no `order` proposal. Each kind of proposal has its own command
  that the user starts: rebalance, search, alert, plan draft.
- `coach_pretrade_review` rejects only for an unknown or expired plan (`blocked`, the journal's
  text) or the wrong mode. Coach off → `answer: null`, no `coachError`. Coach failed, over the
  cap or cancelled → `coachError`. At most one answer per plan is paid for: asking again for
  the same `guidedPlanId` returns the kept one.
- `coach_daily_brief`: events have `route: 'daily_brief'` and no `conversationId`. It can be
  stopped with `coach_cancel`.
- `coach_nl_screener`, `coach_nl_alert`: text 1–500 characters (`details.text`). An alert's
  number must be one the user typed. No clear company → `validation` `details.text` "The coach
  couldn't tell which company or fund you mean. Try its ticker.".
- `coach_rebalance`: no accepted plan → `blocked` "Accept a plan first. The coach rebalances
  toward your own plan.". `lines: []` means no trade is needed, and `explanation` says why.
- `coach_proposal_to_drafts` works for `rebalance` only. The drafts go to `preview_batch` /
  `paper_preview` with the **proposal id as `guidedPlanId`**, which writes one journal entry
  per order, with the reason `rebalancing`. The preview must hold exactly those drafts (a
  subset is allowed).
- `JournalEntry.reasonTag?: TradeReason`: after a Guided trade with the reason `other` and a
  note was sent, `trade_reason_tag` runs in the background. It never delays or changes the
  submit, and a failure leaves the tag out. `journal_update` can't change it.
- Explanations describe, because C-8 removes orders ("This would sell 5 shares…", never "Sell
  5 shares…"). `lines` are written by Rust, not by the model.

**N6 decisions (contract for N6-01…N6-04):**
- `learn_lessons` / `learn_lesson` add `minutes`, `topic` (`'basics' | 'orders' | 'risk' |
  'taxes'`, UI_SPEC §10.15 groups) and `done` (TS `LessonSummary`, `Lesson`). Lessons are
  `src-tauri/resources/lessons/<id>.md` with front matter (title, minutes, topic, quiz), embedded
  with `include_str!`. Unknown id → `validation` "That lesson doesn't exist." (`details.id`).
- `learn_mark_done(id, quizAnswers?)`: every quiz question needs a right answer for `done`;
  `wrong` lists the wrong or missing question ids. Progress is kept (`0008_lessons.sql`) per
  lesson, not per account or kind of money.
- `learn_graduation`: `plan_accepted` (an accepted plan), `practice_trades` (at least 5 filled
  practice orders, UI_SPEC §10.7), `rebalance_done` (a practice rebalance: a filled practice order with the
  reason `rebalancing`), `basics_done` (every "basics" lesson done). `detail` is a short sentence
  ("2 of 5 practice trades"). A suggestion, never a gate.
- `coach_monthly_review(month, refresh?)`: like the brief (cached per month, prompt version and
  model; events `route: 'monthly_review'`, no `conversationId`; `coach_cancel` stops it). A month
  that isn't finished, or is before the first journal entry → `validation` `details.month`.
  Scope: the current kind of money.
- `coach_thesis_revisit(instrumentId)`: needs a journal buy for the instrument in the current kind
  of money, else `blocked` "There's no reason saved for this one yet.". Not streamed, not cached.
  The UI shows "Revisit why you bought it" on Guided Holdings rows with a journal buy when the
  day move is at least 5% either way, the gain or loss on the position is at least 20%, or
  earnings are within 7 days (when the screen already has the date).

**As built (N6-02), Rust:** `coach/routes/{monthly_review,thesis_revisit}.rs`, `coach/service.rs`.
- Both check in the N4 order: coach on (`blocked`), input, connected (`not_connected`), then the
  journal.
- `coach_monthly_review`: the result has the brief's shape. `month` errors are `validation`
  `details.month`: not "YYYY-MM" → "Use a month like 2026-12."; this New York month or later →
  "You can review a month once it has ended."; no journal entry of the current money (and, for
  real money, account) up to the month's end → "There's nothing in your journal from that
  month.". A finished month after the first entry may be empty: it is reviewed (the counts are
  zero). Errors after that (the cap included) are the final event, like the brief. A second call
  for the **same month** while its review runs (with or without `refresh`) returns that
  `requestId`; another month starts its own request. The stored review is kept 365 days, keyed by
  month, money, account, plan version, prompt version and model; it is served at the cap.
- Sent: the month's journal entries (up to 60, oldest first: date, symbol, buy/sell/note, reason
  label, outcome, the user's words in `<untrusted_data source="journal">`; never price, quantity
  or amount), "Habits the app counted" (figures `habit:<key>` and `habit:reason:<reason>`: trades,
  buys, sells, notes, not sent, sells on down days of sells with the day's move known, buys on up
  days of buys with it known, trades over a plan limit (`over_limit`/`core_over_target` in the
  stored checks), trades with any warning, trades without the user's own words, days with a
  trade, most trades on one day, trades per reason), and with real money the portfolio value at
  the start and end of the month (read when the request starts; left out if ClearStreet has no
  day of it). A day is down or up from the stored `panic_sell`/`chasing` check, else from
  `priceAtTime` against the last recorded close before that New York day; otherwise unknown.
  A close more than 5 calendar days before the day counts as unknown too (N6 review).
  Tools: `get_journal`, `get_holdings`, `get_portfolio_history`, `get_plan`.
- `coach_thesis_revisit`: a "journal buy" is any entry with `kind: 'trade'` and side BUY for the
  instrument in the current money (real money: this account or none), whatever its outcome. The
  newest 10 are sent ("Why you bought it": date, reason label, outcome, the user's words
  wrapped). A bad id → `validation` `details.instrumentId` "That isn't a valid instrument id.".
  Over the cap → `blocked` with C-10's text. Not stored: each call sends again.

**As built (N5-01, N5-02, N5-06 tagging), Rust:** `coach/routes/{pretrade,daily_brief,reason_tag}.rs`.
- `coach_pretrade_review` rejects with the journal's texts: plan gone or expired, plan for the
  other kind of money, or (real money) for another account; and "Guided trades are only
  available in Guided mode." in Pro. Not connected → the facts with a `coachError`. If the money
  or account changes while the coach answers → `coachError` `cancelled_by_user`.
- `answer.text`: one line per fact the coach wrote about, `- **{title}:** note`, in the order of
  the facts (titles: UI_SPEC §10.6), then a summary. Figures have ids like
  `over_limit:weightPct`.
- The kept answer comes back with `cached: true` and `costUsd: "0.0000"`. A failure isn't kept:
  asking again sends again. Calls that arrive while one is running get that one's result, also
  when it failed.
- `coachSummary` is what is there when the journal entry is written. The submit doesn't wait, so
  an answer that comes later isn't in the entry.
- `coach_daily_brief` returns errors only for coach off and not connected; the cap and everything
  later is the final event. A second call while a brief is running (with or without `refresh`)
  returns the running one's `requestId` and starts nothing.
- `reasonTag` is only one of the reasons the trade offers for that side. "Other", a failure or a
  coach that is off leaves it out. No event says that it was written: the next `journal_list`
  has it. Rejected orders aren't tagged.

**As built (N5-03, N5-04, N5-05, N5-06 plan draft), Rust:** `coach/proposals.rs`,
`coach/routes/{nl_screener,nl_alert,rebalance,plan_draft}.rs`, `commands/rebalance.rs`.
- `proposalId` starts with `cp-`. A `guidedPlanId` that starts so is a proposal: expired or
  unknown → `validation` "This suggestion has expired. Ask the coach again."; drafts that
  aren't the proposal's, unchanged and once each → `blocked` "These orders don't match the
  suggestion. Ask the coach again.". Calling `coach_proposal_to_drafts` again makes new drafts;
  the earlier ones stop working.
- `coach_proposal_to_drafts`: Guided mode only, and an accepted plan is needed here too. It also
  answers `blocked` "Couldn't check which of your holdings are broad funds. Try again." when
  the broad-fund list couldn't be read for a symbol it needs. Other messages in `notAdded`
  come from SAFETY.md §9.2 and the field checks, plus those in §9.4: an open order for the
  instrument ("You already have an open order for {SYM}. Wait until it fills, or cancel it
  first."), a buy of something neither held nor on the broad-fund list ("You don't own {SYM},
  and it isn't on the broad-fund list. A rebalance only buys those."), the plan's direction and
  its limit for one company. An open-order read that fails is an error, never "none"; an open
  order that can't be valued → `blocked` "Couldn't value your open order for {SYM}. Try
  again.", and one without an instrument or symbol → `blocked` "Couldn't tell which instrument
  one of your open orders is for. Try again.".
- `facts` and `names` have an entry per draft id. `facts` are computed like
  `guided_plan_order`'s (with the earnings date) and include the batch's earlier buys; they are
  what the journal records, so the review shows them with each order.
- `preview_batch` / `paper_preview` with a proposal id check the plan part again from fresh
  reads (holdings, open orders, broad funds): open orders, the not-held rule and the plan's
  direction. A wrong-way order there → `blocked` "{SYM}: This trade wouldn't bring you closer
  to your plan.".
- Once a submit of a proposal may have left the app (accepted, rejected by the broker, or
  unknown), neither `coach_proposal_to_drafts` nor a preview accepts it: `validation` "These
  orders may already have been sent. Check your holdings, then ask the coach again.". A
  declined dialog, a refusal before sending (`NOT_SENT`) or a journal/audit write failure
  doesn't count.
- `coach_nl_screener`: at most 10 filters; the rest go to `dropped`. Nothing usable → an empty
  `request.filters`, with the reasons in `dropped`. `request` has only `filters`.
- `coach_nl_alert`: an alert always has an instrument. No number in the text, or another one
  in the answer → `validation` `details.text` "Include the price or percent the alert should
  use, like $180 or 5%.". For the profit and loss alerts a loss may be typed without its
  minus sign, but the sign must agree with the words: a minus or plus typed before the number
  decides, else loss words ("lose", "down", …); otherwise → `validation` `details.text` "Say
  whether you mean a gain or a loss: write a loss with a minus sign, like -$500, and a gain like
  +$500.". `name` is ClearStreet's name of the instrument (its symbol when it has none).
- `coach_plan_draft` rejects only without a saved profile (as `plan_template`). Coach off, not
  connected, failed, over the cap, stopped or out of bounds → the template
  (`plan.source: 'template'`). With the coach on, the template comes with `coachError` (why the
  coach gave none); with the coach off it has none. `changes` compares with the accepted plan, one line per changed
  number, and is empty without one.

**Coach tools (C-3 allow-list, `coach/tools.rs` `TOOL_ALLOWLIST`), all read-only:**
`get_plan`, `get_profile_summary`, `get_holdings`, `get_balances_summary`, `get_quote`,
`get_instrument`, `search_instruments`, `get_fundamentals`, `get_news`, `get_events`,
`get_analyst_consensus`, `get_transcript_excerpt`, `get_screener_catalog`,
`run_screener`, `get_journal`, `get_portfolio_history`, `get_daily_closes`, `get_lesson`,
`get_glossary_term`, `get_broad_funds`. Each returns a citation id and an `as_of`.
In practice mode, `get_holdings`/`get_balances_summary` read the paper account.

As built (N4-03); a route gets only the tools in its row of the route table:

| Tool | Sent to Claude | `toolLabel` |
|---|---|---|
| `get_plan` | real or practice, version, accepted date, review period, won't-do list, target mix, limits, plan health with reasons and current mix, title and summary | your plan |
| `get_profile_summary` | goals, time frame, experience, reaction to a drop, emergency fund, debt, risk score | your About you answers |
| `get_holdings` | portfolio value; up to 60 holdings: symbol, instrument id, kind, shares, value, average cost, share of the portfolio, change since the last close, fund name | your holdings |
| `get_balances_summary` | portfolio value, cash, cash share | your cash |
| `get_quote` | symbol, name, price, previous close, day's high and low, change | the price |
| `get_instrument` | id, symbol, name, type, broad-fund flag, tradable, fractional, country | the company |
| `search_instruments` | up to 10: id, symbol, name, type, broad-fund flag | that name |
| `get_fundamentals` | sector, industry, list date, market value, EPS, P/E, beta, dividend yield, 52-week range, description | company facts |
| `get_news` | up to 8 articles: headline, publisher, text, date, symbol (not the link) | recent news |
| `get_events` | earnings, dividends, splits | company events |
| `get_analyst_consensus` | rating, counts, price targets | analyst ratings |
| `get_transcript_excerpt` | up to 8,000 characters of the latest call | the earnings call |
| `get_screener_catalog` | fields, periods, operators | the search fields |
| `run_screener` | up to 20 matches | matching companies |
| `get_journal` | up to 20 entries: date, symbol, bought/sold/note, reason, outcome, the user's notes | your journal |
| `get_portfolio_history` | real money only: up to 12 end-of-day values | your portfolio history |
| `get_daily_closes` | up to 12 closes and the change | past prices |
| `get_lesson` | the lesson's `title` and `text` (its body), never the quiz (N6-01) | the lesson |
| `get_glossary_term` | the app's definition | the glossary |
| `get_broad_funds` | the broad-fund list | broad funds |

Every request also has the New York date and weekday, real or practice (not for `explain_term`
and `company_summary`), the screen and its instrument, term or lesson id, the question as typed and up to 10 earlier turns.
Broad funds and screener results are cited with source `fundamentals`.

### `commands/learn.rs` (N1 glossary, N6 lessons)
| Command | Args | Returns | Notes |
|---|---|---|---|
| `learn_glossary` | — | `{ id: string; term: string; short: string; long: string; lessonId?: string }[]` | Static, shipped (N1). As built (N1-05): see below. |
| `learn_lessons` | — | `{ id: string; title: string; minutes: number; topic: string; done: boolean }[]` | Static content + `lesson_progress` (N6). |
| `learn_lesson` | `id: string` | `{ id: string; title: string; body: string; quiz: { id: string; text: string; options: { id: string; text: string }[] }[] }` | `body` is restricted markdown (UI_SPEC §10.12). |
| `learn_mark_done` | `id: string, quizAnswers?: Record<string, string>` | `{ done: boolean; wrong: string[] }` | |
| `learn_graduation` | — | `{ items: { id: 'plan_accepted' \| 'practice_trades' \| 'rebalance_done' \| 'basics_done'; done: boolean; detail: string }[] }` | The "graduate to real money" checklist (a suggestion, never a gate). |

**As built (N1-05):** `learn_glossary` (TS `learnGlossary()`, type `GlossaryTerm`) is a sync
command with no API call. Content: `src-tauri/resources/glossary.json` (the 25 first-set
terms of UI_SPEC §10.16), embedded at build time and parsed once by `learn::glossary()`.
`id` is kebab-case (`"pe-ratio"`, `"gain-loss"`); file order is kept; `lessonId` is omitted
while no lessons exist (N6 adds links). Unit tests check the 25 terms, unique ids, and the
§10.13 banned phrases. The other `learn_*` commands are still planned (N6).

**As built (N6-01, N6-03), Rust:** `learn.rs` (content, grading, checklist), `commands/learn.rs`
(thin async wrappers on a blocking thread), `db.rs` (`lessons_done`, `save_lesson_attempt`,
`graduation_facts`). Local only: no API call.
- Lessons: `src-tauri/resources/lessons/<id>.md`, embedded with `include_str!` in UI_SPEC §10.15
  order and parsed once by our own parser (no YAML library). Front matter is one `key: value` per
  line between `---` lines (split at the first `": "`, no quoting): `title`, `minutes` (3–5),
  `topic`, then per question `q1: text`, its options `q1.a: …`, `q1.b: …` (2–4) and
  `q1.answer: b`; 2–3 questions. A repeated key is an error, so each question has exactly one
  right answer. A broken file is a build mistake (unit tests parse every lesson): `internal`.
- Ids: `what-is-a-stock`, `index-funds`, `diversification` (basics), `limit-vs-market-orders`
  (orders), `earnings-day`, `price-drops` (risk), `short-vs-long-term-gains`, `wash-sale` (taxes).
  Topic order and the list order are the file order; the UI groups by `topic`.
- The right answers never leave Rust: `learn_lesson`'s quiz has `id`, `text` and `options` only.
- `learn_mark_done`: missing `quizAnswers` = every question missing; keys that aren't question ids
  are ignored; `wrong` is in quiz order. `done` in the result is this attempt's (`wrong` empty);
  a lesson once done stays done in `learn_lessons` / `learn_lesson` even after a later wrong try.
- `learn_graduation`: items always in the order `plan_accepted`, `practice_trades`,
  `rebalance_done`, `basics_done`. Details: "You've accepted a plan." / "No accepted plan yet.";
  "{n} of 5 practice trades" (`n` capped at 5); "You've done a practice rebalance." / "No
  practice rebalance yet."; "{n} of {m} Basics lessons". Filled practice orders also count from
  the journal after a practice reset (DB_SCHEMA `0008` note).
- Coach `get_lesson`: the lesson as app content (like `get_glossary_term`): source `lesson`,
  citation `label` = the lesson's title, `as_of` = the New York date; data `title` and `text`.
  An unknown id is a "Wrong input" result listing the lesson ids. The tool's description and
  schema didn't change, so `PROMPT_VERSION` stays.
- Glossary links (`lessonId`): stock; fund, index fund, ETF; diversification, rebalancing; limit
  order, market order, bid, ask, spread; earnings; volatility; unrealized; wash sale.

### `commands/history.rs` (N1): as built (N1-06)
| Command | Args | Returns | Notes |
|---|---|---|---|
| `get_daily_closes` | `instrumentId: string, days?: number` | `{ date: string; close: string; source: 'last_trade' \| 'previous_close' }[]` | From the local `daily_closes` recorder (NOVICE_REDESIGN §8); oldest first; `days` 1–400, default 30. |

`get_daily_closes` (as built, N1-06; service `src-tauri/src/history.rs`): local only, no
API call. Returns the rows dated from today − (`days` − 1) through today (New York
calendar days, today included), oldest first; `close` is the stored decimal string (scale
kept). `instrumentId` must be a UUID; a bad `instrumentId` or `days` outside 1–400 is
`validation` with `details` keyed `instrumentId` / `days`. TS wrapper `getDailyCloses`
(type `DailyCloseRow`). No event: the recorder runs in the background (DB_SCHEMA.md
§ 0003 recorder notes). A day's `source` can change from `last_trade` to
`previous_close` once the next trading day's run records the official close, which
replaces the last trade (previous_close replaces last_trade (user default 2026-12-10));
never the reverse.

### Events (planned)

| Event | Payload | Emitted by | UI reaction |
|---|---|---|---|
| `mode-changed` | `ModeState` | `mode.rs` after any change (as built N1-03; main window only) | Swap navigation (Guided/Pro), reset Guided stores, route to `/today` (Guided) or `/portfolio` (Pro). As built N1-07: `useModeSync` in `src/features/shell/modeStore.ts`. |
| `plan-health` | `PlanHealth` | portfolio poller (real) or paper engine (practice), only when `status` or `reasons` changed; also after `plan_accept`, and after every committed mode change (after `mode-changed`; payload `money` is the new money; as built N1 integration) | `setQueryData(['plan','health'])`. As built N1-09: `usePlanHealthUpdates` in `src/lib/events.ts` (mounted in the Shell; key `planHealthKey`), which drops a payload whose `money` isn't the mode store's current money (review fix L2; the poll path also re-checks money and account in Rust before it emits, and runs one at a time), which also invalidates `['plan','health']` on `mode-changed`; Today refetches `plan_health` once a minute for fresh figures. |
| `paper-update` | `{ at: string; account: PaperAccount; positions: PaperPosition[]; openOrders: PaperOrder[]; recentFills: PaperFill[] }` | paper engine (submit, fill on a quote poll, cancel, DAY expiry, reset) | Update `['paper', …]` queries; announce fills in the live region ("Practice order filled: …"). As built N2-02: main window only; `recentFills` newest first, up to 20; the paper engine also emits `plan-health` (practice) after a fill or reset that changed it. TS: `usePaperUpdates` in `src/lib/events.ts` (keys `paperKeys`), mounted in the Shell (N2-03): also invalidates `['plan','health']` (the mix moves with every fill even when `plan-health` is not emitted) and announces each fill it has not seen that is within 60 s of `at` ("Practice order filled: Bought 4 AAPL at 210.14."), only while the current money is `practice` (with real money the caches still refresh, and those fills count as seen so they are not announced later). |
| `coach-response` | `{ requestId: string; conversationId?: string; route: CoachRoute; status: 'streaming' \| 'tool' \| 'done' \| 'refused' \| 'error' \| 'cancelled'; textDelta?: string; toolLabel?: string; answer?: CoachAnswer; proposals?: CoachProposal[]; error?: AppError }` | coach engine, for streamed routes (`ask`, `daily_brief`, `monthly_review`) | Append `textDelta` (as built N4-03: whole sentences that passed the C-5/C-8 processing, with figures written out; shown as plain text while streaming; re-rendered from `answer` when `done`); `tool` shows "Looking up {toolLabel}…"; final statuses stop the indicator and invalidate `['coach','status']` (spend meter). |

---

## Window capabilities

`src-tauri/capabilities/main.json` (window label `main`): core defaults, `dialog` is
**not** granted to the webview (dialogs are raised from Rust only), `notification`
not granted to the webview either, nor `opener` (news links are opened from Rust by
`open_news_link`, P6-02, and the logs folder by `open_logs_folder`, P8-03), nor `updater` (prod build; used from Rust by
`check_for_update` / `install_update`, P7-01; there is no `process` plugin), plus `allow-<command>` for every command above.
As built (P5-04): "core defaults" is the list of `core:default`'s sets **minus
`core:tray:default`** (`core:path`, `event`, `window`, `webview`, `app`, `image`,
`resources`, `menu` defaults), because the `tray-icon` feature would otherwise let the
webview create or remove tray icons; the tray is built from Rust only.

`src-tauri/capabilities/chart.json` (window label `chart`): **no permissions at all**.

CSP (`tauri.conf.json` → `app.security.csp`):
- main: `default-src 'self'; img-src 'self' data:; style-src 'self' 'unsafe-inline'; font-src 'self'; script-src 'self'; connect-src ipc: http://ipc.localhost`
- chart window: Tauri v2's CSP setting is **app-wide**, so the main window's CSP must
  not be loosened for TradingView. **Decided in P2-01: option A, served from Rust**
  (details and evidence in `docs/notes/p2-01-chart-spike.md`):
  - Tauri config has no per-asset CSP, so the chart page is not a Vite/`tauri://`
    asset. `src-tauri/src/chart.rs` serves it from its own URI scheme, registered with
    `register_uri_scheme_protocol("chart", …)`: `chart://localhost/?symbol=NASDAQ:AAPL[&interval=D]`
    (Windows/Android: `http://chart.localhost/…`). Tauri's `app.security.csp` never
    applies to that scheme; the response carries its own header:
    `default-src 'none'; script-src https://s3.tradingview.com; frame-src https://www.tradingview-widget.com https://s.tradingview.com; style-src 'unsafe-inline'; img-src data:; base-uri 'none'; form-action 'none'`
  - The page has no script of its own. It contains TradingView's
    `embed-widget-advanced-chart.js` `<script src>` whose JSON body is the widget
    config (built in Rust from a validated `EXCHANGE:TICKER` symbol), which creates a
    cross-origin iframe on `www.tradingview-widget.com`. Invalid symbols render
    "No chart available for {SYMBOL}." Footer: "Chart data: TradingView. May differ
    from ClearStreet prices."
  - The window label is `chart` (capability with no permissions). The page counts as
    a *local* origin to Tauri, so `window.__TAURI_INTERNALS__` **is** defined in it,
    but every `invoke` (app commands, `core:*`, plugins, `event.listen`) is rejected by
    the ACL. The TradingView iframe gets no Tauri globals (init scripts are main-frame
    only) and is a remote origin besides.
  - The window may only navigate (top level or frames) to the chart page,
    `www.tradingview-widget.com` and `s.tradingview.com`; new-window requests are
    denied (`chart::build_window`).
  - Because the chart window can't `listen`, the main window can't push it events:
    change the symbol by navigating the window to a new `chart::page_url(…)`.
  - Rejected option B (TradingView's hosted page as an external URL) was not needed;
    it would lose our footer and "No chart available" page.
  Never add TradingView domains to the main window's CSP, and never grant the `chart`
  window a permission or add a capability whose `windows` matches it (e.g. `"*"`).
