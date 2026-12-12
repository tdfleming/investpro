# InvestPro: trading safety rules

Everything in this file is enforced in **Rust** (`src-tauri/src/safety/` and
`src-tauri/src/orders/`). The React form may repeat the checks for fast feedback, but the
Rust checks are the ones that count. Each rule has an ID (S-n); tests must reference it in
their name, e.g. `fn s7_short_blocked_when_hard_to_borrow()`. The novice redesign adds
Guided-mode rules (N-n) and coach rules (C-n) in §9 (planned, N-phases).

---

## 1. Invariants (must always hold)

| ID | Invariant |
|---|---|
| S-1 | Only the `safety` module calls `POST /orders`, `PATCH /orders/{id}`, `DELETE /orders/{id}`, `DELETE /orders`, `POST /positions/instructions`, `DELETE /positions/instructions/{id}` (also PATCH/PUT/POST there, which the spec doesn't have) (`POST /orders/preview` is allowed elsewhere; it sends nothing). Enforce it in code: `send_json` takes a `guard: Option<&TradingGuard>`. `TradingGuard` is defined in `safety/mod.rs` with a private field, so only `safety` (its private child `safety/trading.rs`) can create one. `send_json` checks the method + path against those patterns (both the raw path and the joined URL path with `.`/`..`/`%2e%2e` segments resolved; empty segments ignored, segments percent-decoded and compared case-insensitively) and returns `AppError::Blocked` if they match and `guard` is `None`. Test: `s1_order_mutation_without_guard_is_blocked` for each pattern (and `s1_detects_every_order_mutation_pattern`). The instruction POST goes through `send_instruction_json`, which also requires a guard and refuses any other endpoint. |
| S-2 | Nothing is submitted unless **live trading is on**, except cancels (single and all), which are always allowed. |
| S-3 | Live trading is `false` at every app start. It is held in memory only (`AtomicBool` in app state), never persisted. Turning it on requires the native "Turn on live trading?" dialog returning the confirm button. |
| S-4 | Every submit, replace, cancel, cancel-all and option instruction requires a native dialog (`tauri-plugin-dialog`, raised from Rust) where the user pressed the non-default (confirm) button. The default/Enter/Esc button is always the safe one. |
| | **Known limitation (accepted by the user):** `tauri-plugin-dialog` 2.8 (rfd 0.17) can't choose the keyboard default or the Escape button, so the safe button is placed per OS (`button_slots` in `safety/dialog.rs`). **macOS:** Enter = first slot = the safe button; Escape works only on a button titled exactly "Cancel" (so it works for the submit dialog, whose safe label is "Cancel"; for other dialogs Escape does nothing and there is no close button). **Windows:** Enter = first slot = the safe button; Escape/close returns a result that is neither label, i.e. safe. **Linux (GTK 3):** no default button is set, so Enter presses whichever button has focus (possibly the confirm button: the remaining gap); Escape/close maps to the second slot, which holds the safe label. On every OS only a press of the exact confirm label confirms; anything else (Escape, close, unexpected result) is the safe outcome. Closing the gap needs an upstream plugin/rfd change or direct platform calls (a new dependency). |
| S-5 | `submit_batch(token)` sends **exactly** the orders stored with that token at preview time: same count, same client IDs, same fields. The UI cannot pass orders to submit. |
| S-6 | A preview token is single-use and expires 60 s after preview. Rust also drops it (`preview-invalidated`) when a newer preview replaces it (`edited`), on an account switch, when the session leaves `Connected` (401, key removed, key file locked) and on any API key paste (`expired`); a preview still in flight when that happens is not stored ("Session changed. Preview again."). A ticket/batch edit is handled in the UI only: the ticket drops the token and marks the preview expired, so Submit can't be pressed (there is no `invalidate_preview` command); the Rust token simply lives until it expires (≤ 60 s) or is replaced. That is safe because a token can only send its stored orders, and the native dialog lists exactly those orders before anything is sent. Expired/used tokens → `blocked`. |
| S-7 | A SELL that would open or increase a short is blocked before preview unless: `shortable_attribute == EASY_TO_BORROW` **and** `is_short_prohibited == false` **and** balances `margin_type` ∉ {`NONE`, `OTHER`}. Missing data (`shortable_attribute` null, instrument fetch failed) → blocked with `unknown_shortability`. For an **option** contract, any SELL beyond what is held long (writing) is always blocked with `option_writing` (user decision 2026-12-09; §3). A **replace** that raises a SELL's quantity is checked again in `preview_replace`, before any token is stored (§5 "Replacing a SELL with a larger quantity"). |
| S-8 | Short quantity is computed from **fresh** positions and open orders fetched inside `preview_batch` (not from the poller cache). |
| S-9 | A SELL that partly closes a long and partly opens a short is split into two orders: `CLOSE` for the long part, `OPEN` for the short part. Both appear in the preview and the dialog. |
| S-10 | `position_intent` is always set explicitly: BUY with no short held → `OPEN`; BUY covering a short → `CLOSE` (split if it also opens a long, same as S-9); SELL ≤ available long → `CLOSE`; short part → `OPEN`. |
| S-11 | Every order has a client ID `ip-<uuidv7>` (39 chars) generated in Rust, sent as the request field **`id`**. Every instruction has `client_instruction_id = ipi-<uuidv7>`. |
| S-12 | Order-changing requests are never retried automatically. A timeout or dropped connection → outcome **unknown** (§5). The HTTP client disables reqwest's own retries (`retry::never()`, which otherwise resends on HTTP/2 protocol NACKs) and never follows redirects (`redirect::Policy::none()`; a 307/308 would re-POST the body). One lower-level retry remains and is accepted: hyper-util's `retry_canceled_requests` (reqwest 0.13 doesn't expose it) re-dispatches a request only when a pooled, reused connection turned out to be dead **before any byte of the request was written**, i.e. when the request provably never left the app. A guarded request never waits out a 429 pause, and waits at most 1 s for a rate-limit token; otherwise it fails as `blocked` ("ClearStreet asked us to slow down. Nothing was sent. Try again in a moment.", outcome NOT_SENT). Right before sending, the client re-runs the guard's precheck (submit: live trading still on for the account, same account selected; replace: the same, plus no session change since `preview_replace`; cancel / cancel all: same account selected only, never live trading, S-2) and the app-wide one (session connected, no pasted key being validated). Every production `TradingGuard` carries such a precheck. A refusal by the client (`blocked` / `not_connected`) means nothing was sent: it is reported as not sent (audit outcome `rejected`, detail `notSent`), never as unknown, and the order is not read back. |
| S-13 | Omni structured actions never send anything. They only produce drafts or open screens; the normal gate applies after (§6). |
| S-14 | Batch size 1–50 orders after splitting. 51+ → `validation` error "Batches are limited to 50 orders." |
| S-15 | The key is never in a command result, event, log line, panic message or SQLite row. |
| S-16 | Every gated action writes an `audit_log` row (see `DB_SCHEMA.md`) before the API call and updates it after. |

---

## 2. Order validation (`orders/validate.rs`, mirrored in `src/features/orders/schema.ts`)

Run in this order; collect all field errors (don't stop at the first). Error text is
exact (it is shown under the field).

| # | Rule | Field | Message |
|---|---|---|---|
| V-1 | `symbol` non-empty; resolved to an instrument that `is_tradable` | symbol | "Choose a tradable symbol." |
| V-2 | `quantity` is a decimal > 0 | quantity | "Enter a quantity greater than 0." |
| V-3 | Options: quantity is a whole number | quantity | "Options trade in whole contracts." |
| V-4 | Stock fractional quantity only if instrument `is_fractionable` | quantity | "{SYM} can't be traded in fractional shares." |
| V-5 | `LIMIT`, `STOP_LIMIT` need `limitPrice` > 0 | limitPrice | "Required for limit orders." |
| V-6 | `STOP`, `STOP_LIMIT` need `stopPrice` > 0 | stopPrice | "Required for stop orders." |
| V-7 | `TRAILING_STOP`, `TRAILING_STOP_LIMIT` need `trailingOffset` > 0 and `trailingOffsetType` | trailingOffset | "Required for trailing orders." |
| V-8 | `TRAILING_STOP_LIMIT` needs `limitOffset` (signed, non-zero) | limitOffset | "Required for trailing stop-limit orders." |
| V-9 | Fields not used by the type must be absent (strip them before sending; don't error) | — | — |
| V-10 | `GOOD_TILL_DATE` needs `expiresAt` in the future (UTC) | expiresAt | "Pick a future expiry date and time." |
| V-11 | `VWAP`/`TWAP` only with `MARKET` or `LIMIT` | strategy | "VWAP and TWAP work with market or limit orders only." |
| V-12 | `DMA` only with `LIMIT` | strategy | "DMA works with limit orders only." |
| V-13 | `VWAP`/`TWAP`/`DMA` need `timeInForce == DAY` | timeInForce | "This strategy needs a Day order." |
| V-14 | `VWAP`/`TWAP`/`DMA` need `extendedHours == false` | extendedHours | "This strategy can't trade outside regular hours." |
| V-15 | OTC common stock: strategy must be `SOR` | strategy | "OTC stocks only support smart routing (SOR)." (OTC = instrument `venue` is an OTC venue; if unsure, let the broker reject it and show its error) |
| V-16 | Prices have at most 4 decimals (or the instrument's tick rules if present) | limitPrice/stopPrice | "Too many decimal places." |
| V-17 | Short checks (S-7) | — | blocked callout (UI_SPEC §5.4) |
| V-18 | `DMA` needs a non-empty `dmaDestination` | dmaDestination | "DMA needs a destination." |

Rust validation returns `ValidationResult` (see `IPC.md`) and never panics on bad input.

---

## 3. Short detection (`orders/short.rs`)

Inputs (all `Decimal`, for one symbol / instrument_id, in the selected account):
- `long_held` = sum of `quantity` of positions with `position_type == LONG` (0 if none)
- `short_held` = absolute sum of `SHORT` positions
- `open_sell` = sum of `leaves_quantity` of open SELL orders (statuses from `list_orders`
  "open" set)
- `open_buy` = same for BUY
- `sell_qty` = this draft's quantity (when side is SELL)

```
available_to_close = max(0, long_held − open_sell)
close_qty          = min(sell_qty, available_to_close)
short_qty          = sell_qty − close_qty
```
- `short_qty == 0` → one order, intent `CLOSE`.
- `close_qty == 0` → one order, intent `OPEN`, short checks apply.
- both > 0 → two orders (S-9).

For BUY: `available_to_cover = max(0, short_held − open_buy)`, `cover = min(buy_qty,
available_to_cover)`, `open_long = buy_qty − cover`; split the same way with `CLOSE` then
`OPEN`.

Other drafts in the **same batch** count as open orders for later drafts (process drafts
in batch order and add each one's quantities to `open_sell`/`open_buy`).

### Required test table (`orders/short.rs` tests, one test per row)

| Test | long_held | short_held | open_sell | sell_qty | ETB | prohibited | margin_type | Expected |
|---|---|---|---|---|---|---|---|---|
| s7_no_position_sell_etb_margin | 0 | 0 | 0 | 10 | ETB | false | REG_T | 1 order SELL 10 OPEN, allowed |
| s7_sell_within_long | 100 | 0 | 0 | 40 | — | — | REG_T | 1 order SELL 40 CLOSE, no short checks |
| s9_sell_more_than_long_splits | 40 | 0 | 0 | 100 | ETB | false | REG_T | 2 orders: SELL 40 CLOSE, SELL 60 OPEN |
| s8_open_sell_orders_count | 100 | 0 | 80 | 40 | ETB | false | REG_T | 2 orders: SELL 20 CLOSE, SELL 20 OPEN |
| s7_blocked_hard_to_borrow | 0 | 0 | 0 | 10 | HTB | false | REG_T | blocked `hard_to_borrow` |
| s7_blocked_not_shortable | 0 | 0 | 0 | 10 | NOT_SHORTABLE | false | REG_T | blocked `not_shortable` |
| s7_blocked_prohibited | 0 | 0 | 0 | 10 | ETB | true | REG_T | blocked `short_prohibited` |
| s7_blocked_cash_account | 0 | 0 | 0 | 10 | ETB | false | NONE | blocked `cash_account` |
| s7_blocked_unknown_attr | 0 | 0 | 0 | 10 | null | false | REG_T | blocked `unknown_shortability` |
| s7_add_to_existing_short | 0 | 50 | 0 | 10 | ETB | false | REG_T | 1 order SELL 10 OPEN, allowed |
| s10_buy_covers_short | 0 | 50 | 0 | BUY 20 | — | — | REG_T | 1 order BUY 20 CLOSE |
| s10_buy_flips_to_long | 0 | 50 | 0 | BUY 80 | — | — | REG_T | 2 orders: BUY 50 CLOSE, BUY 30 OPEN |
| s9_batch_drafts_accumulate | 100 | 0 | 0 | drafts SELL 60, SELL 60 | ETB | false | REG_T | draft1: SELL 60 CLOSE; draft2: SELL 40 CLOSE + SELL 20 OPEN |
| s7_fractional_quantities | 10.5 | 0 | 0 | 12 | ETB | false | REG_T | SELL 10.5 CLOSE, SELL 1.5 OPEN |

Production runs with `SHORTS_ENABLED = true` (since P6-03); the table's tests use that
production value. The switched-off path (`shorts_disabled`) is still covered by tests that
pass `false` explicitly (`s7_any_short_blocked_when_shorts_disabled`,
`closing_sells_and_buys_allowed_when_shorts_disabled`,
`s9_batch_second_draft_blocked_when_shorts_disabled`).

Rule 201: read `short_sale_restricted` from a fresh snapshot. `true` and `null` both show
the warning (UI_SPEC §5.4); neither blocks. **As built (P6-03):** `validate_order` fetches
`GET /v1/market-data/snapshot?instrument_ids=<id>` (never the quote poller's cache) and
the borrow rate (`GET /v1/locates/rates/{id}`) together, through the shared rate limiter,
and **only** when the draft opens a short that is allowed: closes, buys, blocked shorts
and options make no extra request. A failed or missing snapshot (or a snapshot for another
instrument) → `rule201: null`; a failed borrow-rate fetch or a 404 → no `borrowRate`.
Neither ever blocks or turns into an error. `preview_batch` doesn't fetch them:
`PreviewResult` carries no short analysis, and ClearStreet applies Rule 201 itself.

### Options: writing is blocked (user decision 2026-12-09)

The same §3 split runs for option contracts (instrument `instrument_type == OPTION`, or an
OSI-shaped symbol). If `short_qty > 0`, the draft is blocked with `option_writing`
("Can't sell {OSI} to open: writing options isn't supported in InvestPro."), whatever the
instrument's shortability, the account type or `SHORTS_ENABLED`. A split case (hold 1,
sell 3) is blocked **as a whole**; no partial CLOSE order is created. A SELL within the
long is a plain `CLOSE` and its `ValidationResult.short` is `null`. BUYs are unaffected
(covering a short option position is a `CLOSE`). Tests (`orders/short.rs`, and the flow in
`safety/preview.rs`):

| Test | Case | Expected |
|---|---|---|
| s7_option_sell_within_long_closes | hold 3, SELL 1 (and SELL 3) | 1 order SELL CLOSE, `short: null` |
| s7_option_sell_beyond_long_blocked_option_writing | hold 0 / short 2 / long 2 with 2 working, SELL 1 | blocked `option_writing` (also with shorts off) |
| s7_option_split_blocked_as_a_whole | hold 1, SELL 3; batch SELL 1 + SELL 1 | blocked `option_writing`; batch: first CLOSE, second blocked |
| s10_option_buy_covering_short_option_is_fine | short 2, BUY 2; no position, BUY 5 | BUY 2 CLOSE; BUY 5 OPEN, not blocked |
| s7_option_writing_blocked_closing_sells_and_buys_allowed | validate + preview, FakeApi | blocked before any preview request; close and cover work |

---

## 4. Preview → confirm → submit (`safety/`)

```
           validate_order (many times)
                  │
preview_batch(drafts) ──► refresh positions + open orders (S-8)
                  │      validate all drafts (V-*) + short checks (S-7) + split (S-9)
                  │      assign client IDs (S-11); cap 50 (S-14)
                  │      POST /orders/preview  → one OrderPreviewEntry per order
                  │      store StoredBatch{orders, created_at, account_id} under token
                  ▼
           PreviewResult (token, expiresAt = now+60s)
                  │
submit_batch(token)
   1. live trading on?                      no → blocked "Turn on live trading to submit."
   2. token exists, unused, unexpired,
      same account?                         no → blocked "Preview expired. Preview again."
   3. drop entries whose preview failed (only READY orders are sent)
   4. native dialog (UI_SPEC §6.3)          safe button → cancelled_by_user (token stays valid until expiry)
   5. mark token used; audit_log 'submit_started'
   6. POST /orders [stored orders]          (timeout 15 s, no retry)
   7. map response → SubmitResult; audit_log 'submit_finished'
```

### Interpreting the submit response (from the spec)
- **200**: `data` is an `Order[]`. Match each to our client ID by `client_order_id`.
  Status `REJECTED` → put in `rejected`; anything else → `accepted`. Any of our client IDs
  **missing** from `data` → `unknown` (reconcile, §5).
- **400 with `error.details[]`** (risk checks such as `BUYING_POWER`, `SELF_MATCH`): the
  spec's examples show the whole request rejected, with `details[].subject =
  "order:<id>"` naming the failing order. Whether the *other* orders in that batch were
  accepted is **not documented**. So: put the named order in `rejected` with
  `details[].type` and `description`; put every other order in `unknown` and reconcile
  them all (§5). Don't assume they failed.
- **400 without details / 422**: whole batch rejected (malformed). All orders →
  `rejected` with `error.message`. Log `request_id`; this is a bug on our side.
- **401** → session expired flow; orders → `unknown` (we can't know) and reconcile after
  reconnect.
- **403** → all `rejected` "This key isn't allowed to place orders."
- **429/5xx/timeout/connection drop** → all `unknown`.

---

## 5. Unknown outcomes and reconciliation (`orders/reconcile.rs`)

1. Before `POST /orders`, every order of the batch is written to SQLite `unknown_orders`
   (state `pending_send`, full request JSON; if that fails nothing is sent). Once the
   response is mapped, accepted/rejected rows are deleted and each unknown order's row
   becomes `checking`. A `pending_send` row left by an app that stopped mid-request
   becomes `checking` at the next start. `pending_send` rows are never shown.
2. Immediately, then at 2 s, 5 s, 15 s, 30 s, 60 s: `GET …/orders?order_ids=<id1,id2,…>`
   (client IDs; the spec accepts `id` or `client_order_id`).
3. Found → state `found`, store broker order id, emit `order-update`. Not found after the
   last attempt → state `not_found`; UI shows "Check now" / "Dismiss" /
   "Send again…" ("Check now" is offered in every state; UI_SPEC §5.4).
4. "Send again" never reuses the client ID; it creates a fresh preview from the stored
   draft (`resubmit_unknown_order`), which goes through the full gate.
5. On app start, any `checking` rows resume step 2.

Cancel/replace timeouts: re-fetch the order by id; show its real status. Never repeat the
DELETE/PATCH automatically.

Replacing a SELL with a larger quantity (S-7, `safety/replace.rs` `check_sell_increase`).
A replace can't be split into CLOSE + OPEN legs, and ClearStreet's `Order` doesn't say
which intent the order was sent with. So when `preview_replace` sees a SELL whose new
quantity is above its current quantity, it fetches fresh positions, open orders (without
this order's own leaves), balances and the instrument, and plans the order's new leaves
(new quantity − filled) like a new SELL draft (§3). If they still only close, the replace
goes ahead. Otherwise it is refused with `blocked`, nothing stored:
- option contract (instrument type `OPTION` or an OSI-shaped symbol, on the instrument or
  the order) → `option_writing` ("Can't sell {OSI} to open: writing options isn't
  supported in InvestPro.");
- any of it is held long (the order is, or partly is, a CLOSE sell) → "This replace would
  sell more than you hold. Cancel it and place a new order instead.";
- nothing held long (the order is an OPEN short sell) → the full S-7 eligibility again;
  any block reason → its message ("Can't short GME: it's hard to borrow (locates aren't
  supported).").

A smaller quantity, a price-only change, and any BUY change make no extra request. Omni
MODIFY suggestions open the same replace ticket and go through the same `preview_replace`
(§6), so they are checked the same way.

Pending states: an order in `PENDING_REPLACE` can be cancelled but not replaced again
(refused before any preview: "This order can't be replaced (PENDING_REPLACE)."). An order
in `PENDING_CANCEL` can be neither cancelled ("A cancel is already pending for this
order.") nor replaced.

Option instruction timeout: `GET …/positions/instructions` and look for our
`client_instruction_id`; if absent, mark `unknown` and let the user decide. Remember:
**instruction rejections only appear in the POST response**, so store them in SQLite the
moment they arrive.

**As built (P6-04, `safety/instruction.rs`).** A `PENDING_SEND` row is written before
the POST (like orders, §4); at app start any left over become `UNKNOWN`
(`db::recover_pending_instructions`). Our row `REJECTED` in the answer → stored as
`REJECTED` at once, whatever the status: the spec's 5xx answers carry the batch's
`REJECTED` rows in `data` too, so the instruction POST (and only it:
`ClearStreetApi::send_instruction_json`, used only by `safety/trading.rs`
`submit_instructions`; order endpoints keep 5xx → error) reads a 5xx body. Timeout, a 5xx
without our `REJECTED` row (another row, no row, or a body that isn't an envelope), a
2xx without our row, or any status other than 400/403/404/409/422 without our row (e.g.
408) → one list lookup by `instrument_id`; absent (or the lookup fails) → `UNKNOWN`,
shown in the Instructions list with "Not confirmed by ClearStreet and not in its list.
Check with ClearStreet before sending another." There is no re-send button: the user
decides with ClearStreet. A 400, 403, 404, 409 or 422 without our row is stored as
`REJECTED` (`HTTP_{status}`, or `FORBIDDEN` for 403). Still exactly one POST, never
retried. Only one `submit_option_instruction` runs at a time per account (`InstructionsInFlight`
in app state, held from the start of the command until it returns, dialog included); a
second call meanwhile → `blocked` "An instruction is already being sent." The
instruction dialog also has a synchronous guard against a double click. Before the
native dialog, an instruction for the same contract today that is still live or
unresolved (remote status other than REJECTED / CANCELLED, or a local UNKNOWN row) adds
a warning paragraph to the dialog (UI_SPEC §6.3); it never blocks. Instructions are only offered for long option positions, and the
quantity is limited to `min(quantity, available_quantity)` for all three types (the spec
does not say whether `CONTRARY_EXERCISE` is limited; we chose the conservative rule).

---

## 6. Omni actions (`omni/actions.rs`)

| Action | What the app does | Gate after |
|---|---|---|
| `prefill_order` `action_type: NEW` | `omni_action_to_drafts` → drafts with `source:'omni'` loaded into the ticket batch. User must press Preview, then Submit. | Full §4 flow. Short checks apply (S-7). |
| `prefill_order` `MODIFY` | Opens the ticket in replace mode for the named order with the suggested fields (string values only). | `preview_replace` → `submit_replace`. |
| `prefill_order` `CANCEL` | Shows a card listing the orders; "Review cancel…" calls `cancel_order` per order. | Native dialog per cancel. |
| any other `action_type` / malformed action | A neutral "Unsupported suggestion." line; never an order card. | — |
| `open_chart` | `open_chart_window(symbol, …, timeframe→interval)` | none (read-only) |
| `open_screener` | Navigates to `/screeners` with filters loaded, not run (as built: the action travels as router state; the page maps it against the catalog and lists what it dropped; `src/features/omni` may import only the IPC-free `screener/omniHandoff`, checked in `imports.test.ts`). | none |
| `open_entitlement_consent` | Opens the consent screen. | Enabling calls `omni_enable` after the user presses "Enable". |

Omni-originated drafts get a small "From Omni" badge in the batch and in the native
dialog's order line (`… · from Omni`).

**How MODIFY / CANCEL are checked (as built).** Neither sends anything by itself: replace
still needs `preview_replace` → `submit_replace` (native dialog), cancel still needs
`cancel_order` (native dialog). Before the card's button is enabled:

- **Suggestion from a response polled this session** (it has a response id): once the
  response is final, the UI calls `omni_action_to_drafts`. Rust refuses a response stored
  under another account (or, after eviction, one whose thread isn't the selected
  account's), refuses an action whose `account_id` is another account, and returns the
  order ids. The button stays disabled unless the result is the same kind (`modify` /
  `cancel`) and names that order. The suggested values for replace come from the part.
- **Suggestion from thread history** (no response id: messages don't link to a response
  Rust can read): the UI checks the action's `account_id` against the selected account
  (CANCEL requires one; MODIFY may omit it, in which case the thread's account applies,
  since history is only fetched for the selected account's threads). Another account →
  disabled with "This suggestion is for account {n}. Switch to that account first."
- In both cases the button stays disabled until the open orders have loaded and the
  order is still open. Money and quantity fields must be strings: an action with a number
  for any of them is "Unsupported suggestion." and never reaches the replace form.
- Omni state is cleared on every account switch and session change (IPC.md
  `omni_action_to_drafts` § Account scoping), so a suggestion can't outlive its account.

---

## 7. Live trading switch (`live.rs`)

- `set_live_trading(true)`: if already on → return `true`. Else raise dialog; confirm →
  store `true`, emit `live-trading-changed`, audit row `live_on`. Safe button → return
  `false`, error `cancelled_by_user`.
- `set_live_trading(false)`: store `false`, emit, audit `live_off`, invalidate nothing
  (previews just can't be submitted).
- On 401, account switch, or `forget_key`: set to `false` (`forget_key`: as soon as the
  user confirms, before the key is deleted, so a failed delete still leaves it off).
- When the main window is **hidden to the tray** (tray mode, closing the window): set to
  `false` through the same force-off path (emits `live-trading-changed {on:false}`, audits
  `live_off` if it was on; `tray::on_hidden_to_tray`). Showing the window again does **not**
  turn it back on. **Only closing the window to the tray does this**: minimizing it, or
  hiding it with macOS Hide (Cmd+H) while tray mode is on, leaves live trading as it was
  (the pollers still switch to alerts-only and the "Alerts paused" notification still
  applies, because the window isn't visible).
- Every switch-off or force-off (user "off", 401, lock, account switch, key paste, hide to
  the tray), **even when live trading is already off**, invalidates an open turn-on
  dialog: confirming it afterwards is refused with `blocked` "Live trading was switched off
  while the confirmation was open (for example, the window was hidden). Turn it on again."
  and nothing changes (`off_epoch` in `live.rs`). On Windows/Linux the native dialog isn't
  modal to the main window, so the window can be closed to the tray while it is open.
  Submit and replace re-check live trading after their dialogs, so a hide during those
  dialogs sends nothing.
- **Installing an update** (`install_update`, P7-01; prod build only): after the user
  confirms the native "Install update" dialog, set to `false` through the same force-off
  path (reason "installing an update"), then refuse to install if any order submit,
  replace, cancel, cancel-all or instruction request is being sent (`trading.rs` counts its
  own sends; read-only, the gate is unchanged) or an instruction is in progress. The same
  check also runs before the download. Because live trading is off before the second
  check, a submit, replace or instruction that wasn't counted yet fails its precheck
  ("Turn on live trading to submit.") and sends nothing. Known gap: a **cancel** (which
  never needs live trading) started in the moment between that check and the restart is
  cut off; its outcome then shows in the order list after the restart (nothing is
  retried). The quiet update check at launch (P8-04) only looks: it never downloads,
  installs or touches live trading; an update it finds is installed only through this
  same path (button, native dialog, live off).
- Settings → "Replace API key…" (P8-03) turns live trading off (the user "off" path, no
  dialog) before opening Connect; the paste itself then forces it off again as below.
- On any API key paste (`connect_account`), even of the same key for the same account:
  set to `false` (and drop preview tokens) before the pasted key is validated (user
  decision, Phase 3). Until the pasted key is accepted or rejected, turning live trading
  on, `preview_batch`, `submit_batch` and every other guarded request (cancel, replace,
  instruction) are refused with `blocked` "Checking your new API key…"; a turn-on dialog
  that was open across the paste can't turn it on either.

---

## 8. Required tests (all must exist and pass before Phase 3 is "done")

Rust unit tests (fake `ClearStreetApi`, fake dialog that returns a scripted answer):
- Every row of the §3 table.
- `s1_order_mutation_without_guard_is_blocked` (one case per endpoint pattern)
- `s2_submit_blocked_when_live_off`, `s2_cancel_allowed_when_live_off`
- `s3_live_off_at_startup`
- `s4_submit_requires_dialog_confirm`, `s4_dialog_safe_button_sends_nothing`
- `s5_submit_sends_exact_stored_orders` (assert the fake received byte-identical JSON)
- `s6_token_expires_after_60s` (use a mockable clock), `s6_token_single_use`,
  `s6_token_rejected_after_account_switch`
- `s11_client_id_format_and_sent_as_id_field`
- `s12_submit_timeout_marks_unknown_no_retry` (fake counts calls == 1)
- `s14_batch_over_50_rejected`
- `s15_key_not_in_logs` (capture `tracing` output during a request; assert the key and
  `Bearer` value are absent)
- Response mapping: `submit_200_mixed_statuses`, `submit_200_missing_order_is_unknown`,
  `submit_400_risk_detail_names_one_order_rest_unknown`, `submit_422_all_rejected`
- Reconcile: `reconcile_found_on_second_try`, `reconcile_not_found_after_all_tries`,
  `reconcile_resumes_on_startup`
- Every V-rule has at least one passing and one failing case.
- Replace short checks (`safety/replace.rs` tests, §5):
  `s7_replace_cannot_increase_close_sell_into_short`,
  `s7_replace_cannot_increase_option_sell_into_write`,
  `s7_replace_increase_open_short_rechecks_eligibility` (HTB → blocked, ETB margin →
  allowed), `replace_sell_decrease_needs_no_short_check`, `replace_buy_increase_unaffected`.
- Option instructions (P6-04, `safety/instruction.rs` tests):
  `s1_instruction_goes_through_trading_with_a_guard_and_client_id`,
  `s2_instruction_blocked_when_live_off`, `s4_instruction_dialog_copy_and_confirm`,
  `s4_instruction_safe_button_sends_nothing`,
  `s4_live_off_or_account_switch_during_dialog_sends_nothing`,
  `s12_instruction_timeout_not_found_is_unknown_no_retry` (POST count == 1),
  `s12_instruction_timeout_found_by_lookup_is_accepted`,
  `s12_timeout_with_failed_lookup_is_unknown`,
  `s12_change_just_before_send_is_not_sent_and_row_removed`,
  `accepted_is_stored_with_broker_id_and_audited`,
  `rejected_is_returned_and_stored_immediately`,
  `quantity_above_held_is_a_validation_error`, `contrary_exercise_is_limited_to_held_too`,
  `not_held_wrong_symbol_or_short_is_blocked`, `mapping_follows_the_spec_batch_semantics`,
  `unknown_row_later_listed_takes_its_remote_status`,
  `s12_instruction_500_with_our_rejected_row_is_rejected_and_stored`,
  `s12_instruction_503_unparseable_is_unknown_no_retry`,
  `s12_instruction_408_without_row_is_looked_up_not_rejected`,
  `mapping_only_definite_refusals_without_our_row_are_rejected`,
  `second_instruction_while_one_is_in_progress_is_blocked`,
  `in_flight_slot_is_per_account_and_released_on_error`,
  `dialog_warns_about_an_instruction_already_sent_today`,
  `dialog_warns_about_a_local_unknown_instruction_today`; vitest
  `a fast double click starts only one instruction` (and in
  `clearstreet/client.rs`: `instruction_post_reads_a_5xx_body_with_rows_once`,
  `instruction_post_5xx_without_rows_is_a_server_error`,
  `order_paths_keep_5xx_as_errors_and_cant_use_the_instruction_send`); `s1_order_mutation_without_guard_is_blocked`
  already covers the instruction path. Mock (`node --test mock/`): instruction accept,
  reject (not listed afterwards), and timeout (stored, found by the lookup).
- Expiry reminders (P6-05, `expiry.rs` tests): ITM call and put, exactly 2 % from the
  strike counts as near (just beyond does not), far OTM, not expiring today, already
  reminded today, before 09:00 New York, DST dates (EDT in summer, and the Mondays after the March and November switches),
  `another_account_the_same_day_is_still_reminded`,
  `missing_price_leaves_the_day_open_without_renotifying`.

Manual live checks (the user does these, Phase 3 "done when"): 1-share limit order far
from market → preview → confirm → appears open → replace price → cancel. Kill switch with
two such orders. Simulated timeout against the stateful mock.

---

## 9. Novice redesign: Guided mode (N-rules) and the coach (C-rules)

**Status: planned (N-phases).** Nothing in this section is built yet except the §9.1
plan bounds and broad-fund matching used by plan health (as built in N1-04, noted below)
and the N-rules N-1…N-7: the pure function `guided::rules::check` (as built in N3-01)
wired into the real-money gate and the practice engine (as built in N3-02; both noted in
§9.2), and the Guided trade conversion and pre-trade facts (as built in N3-03, noted
below); tasks are in
`TASKS.md` § Novice redesign and the rationale in `NOVICE_REDESIGN.md`. When built, it is
enforced in Rust like §1–§8. **Every S-rule still applies to every real-money order in
every mode**: Guided mode adds blocks and pauses on top of the existing gate; it never
removes one. Pro mode is today's app, unchanged (user decision D-N4): no N-rule applies
in Pro mode. Tests reference the rule in their name (`n2_…`, `c3_…`), the same convention
as the S-tests.

### 9.1 Mode state and plan limits

As built (N1-03, `src-tauri/src/mode.rs`): mode state, the change side effects and N-8
below. The drop of paper preview tokens came with N2 and that of coach proposals with N5-05
(§9.4). Guided limits are N1-04/N3.

- `ModeState` (IPC.md) = `mode` (`guided` | `pro`) + `money` (`practice` | `real`). Held
  in Rust app state behind a `Mutex` and persisted in SQLite `kv` key `mode_state`
  (open question OQ-6: persisted is the default). First run (no `mode_state` row): a
  **new install** starts `guided` + `practice` (D-N6). An **existing install** (any
  `audit_log` row, e.g. the `key_connected` row every 0.1.x install that connected a key
  has; user decision 2026-12-10) starts `pro` + `real` with `proUnlockedAt` = now and an
  audit `mode_change` row "first run: existing install → pro/real". The decision is
  saved at once, so later activity can't flip it. Pro mode is always `real` (Practice
  exists only in Guided). `ModeState.epoch` rises with every committed change; the UI
  ignores replies older than the state it holds.
- Every `mode` or `money` change: turns live trading off through the S-3 force-off path
  (`live-trading-changed {on:false}`, audit `live_off` if it was on), drops every preview
  token (`preview-invalidated {reason:'mode_changed'}`) and every paper preview token
  (as built N2-02: `ModeService::set_paper_token_drop`, no event for paper tokens),
  drops pending coach proposals, writes an `audit_log` row (`mode_change`), then emits
  `mode-changed`. Only after all of that (as built, N1 integration) is plan health
  recomputed for the new money and `plan-health` emitted (read-only; a failure is only
  logged). The mode service is the single source of truth for the current money; plan
  health reads it from there, not from `kv`. That after-change step runs under a 3 s
  timeout (`mode::HOOK_TIMEOUT`), so a slow plan-health read can't hold the mode
  commands; `mode-changed` is always emitted before it. If reading the Pro blockers fails
  after a change is saved, the change still stands and is still emitted (the blockers
  default to both, logged). The poll-path plan-health refresh is single-flight and
  re-checks the money and account before it emits; the UI also drops a `plan-health`
  payload whose `money` isn't the current mode's.
- **Practice gate (N-9, review fix M1).** `safety::money::MoneyGate` is shared by
  `LiveTrading` and `PreviewStore`, starts **closed** (practice) and is opened only by the
  mode service once it has loaded a `real` state. While it is closed, real previews,
  replace previews, submits (`begin_submit`/`consume`), option instructions and turning
  live trading on are `blocked` "You're using practice money. Switch to real money in
  Settings → Mode to trade for real." Cancels stay allowed: they only touch existing real
  orders and only reduce risk. Going to practice closes the gate before anything else;
  going to real opens it only after the change is saved. Guided + Real is not blocked.
- **Free switching (user decision 2026-12-10).** The plan and check blockers apply only to
  the **first** Pro unlock. Once `proUnlockedAt` is set, `canTurnOnPro` is true,
  `proBlockers` is empty, and `mode_set_pro` needs only the native dialog.
  `mode_set_guided` stays dialog-free.
- **Guided limits** come from the accepted plan (`plan_versions`, DB_SCHEMA.md). With no
  accepted plan the defaults apply. Rust validates bounds on `plan_save_draft`; the UI
  only mirrors them.

| Limit | Default (D-N5) | Bounds (user may set within) |
|---|---|---|
| `positionLimitPct`: one company's share of the portfolio before an extra acknowledgment | 10 | 2–20 |
| `hardCeilingPct`: one company's share above which a BUY is blocked | 35 | `positionLimitPct`–35 (never above 35) |
| `coolOffOverPct`: an order's size, as % of the portfolio, that starts a cool-off | 20 | 5–20 (stricter only) |
| Cool-off length | 30 s | fixed |
| `targetMix` (`corePct` broad funds / `companiesPct` / `cashPct`) | from the plan | each 0–100, sum exactly 100 |
| `driftBandPct`: drift from the target mix before plan health says "off" | 5 | 2–15 |

As built (N1-04): `guided::plan::validate_plan` enforces every bound above on
`plan_save_draft` (inclusive; `Decimal`, no floats; `hardCeilingPct` ≥ the submitted
`positionLimitPct`), and the mix must add up to exactly 100. A bad value is `validation`
with `details` keyed by the field (`limits.hardCeilingPct`, `targetMix.corePct`, …, and
`targetMix` for the sum); nothing is stored. The bounds are constants in `guided/plan.rs`
(`POSITION_LIMIT_MIN` … `DRIFT_BAND_MAX`) and `GuidedLimits::default()` holds the D-N5
defaults, for the N-rules (N3) to reuse. Plan health (`guided/health.rs`) uses
`driftBandPct` as described in IPC.md `plan_health` and the core-fund match below
(`guided::health::is_core`: exact symbol **and** resolved instrument id).

"Portfolio value" below = `AccountBalances.equity` (real) or paper equity (practice). If
it is missing, zero or negative, every BUY is blocked with `guided_portfolio_unknown`
("Couldn't read your portfolio value, so nothing was previewed. Try again.").
"Company" = an instrument that is not on the shipped **broad-fund list**
(`src-tauri/resources/broad_funds.json`, static and user-reviewed like lessons, OQ-4;
matched by exact symbol **and** the instrument id resolved when the list loads). Funds on
the list ("core funds") are exempt from the N-5 company limits; instead a BUY may not push
the **sum of all core funds** above `corePct + 10` percentage points without the same
extra acknowledgment as N-5 (`guided_core_over_target`; never a block).

### 9.2 N-rules (Guided mode, real **and** practice)

Real orders: checked in `preview_batch` (new module `src-tauri/src/guided/rules.rs`,
called from `safety/preview.rs` when `mode == guided`), after the V-rules and the short
analysis, before `POST /orders/preview`, from the same fresh positions, open orders and
balances (S-8). Practice orders: the same function is called by `paper::preview`. One
pure function `guided::rules::check(ctx, drafts) -> GuidedCheck` serves both, so the rules
can't drift. A blocked draft fails the whole preview with `blocked` and the rule's message
(no token is stored).

| ID | Rule | Reason code → message (exact) |
|---|---|---|
| N-1 | Allowed: BUY/SELL of instruments with `instrument_type == COMMON_STOCK` (stocks and ETFs; the API can't tell them apart), `is_tradable`, not on an OTC venue (V-15's OTC test). Order type `LIMIT` or `MARKET`; `MARKET` only while the market-hours session is `regular` (fresh `GET …/calendars/market-hours` in preview, not the poller cache). Time in force `DAY` or `GOOD_TILL_CANCEL`. Strategy `SOR`. `extendedHours == false`. `preview_replace` is refused in Guided mode (cancel and place a new order). | `guided_instrument` → "Guided mode trades stocks and funds only." · `guided_otc` → "Guided mode doesn't trade over-the-counter stocks." · `guided_order_type` → "Guided mode uses limit or market orders only." · `guided_market_closed` → "Market orders are only placed while the market is open. Use a limit order." · `guided_tif` → "Guided mode uses Day or Good-till-cancel orders only." · `guided_strategy` → "Guided mode uses smart routing (SOR) only." · `guided_extended_hours` → "Guided mode doesn't trade outside regular hours." · `guided_replace` → "Changing an order isn't available in Guided mode. Cancel it and place a new one." |
| N-2 | **No shorts.** Any draft whose §3 analysis gives `short_qty > 0` is blocked as a whole (no CLOSE leg is created), even if easy to borrow. A BUY that covers an existing short is allowed. | `guided_no_short` → "Guided mode can't sell more than you own. You own {H} of {SYM}." |
| N-3 | **No margin.** For BUYs: `cash_left = settled_cash − Σ(leaves_quantity × limit price of open BUY orders; a MARKET order counts at last price × 1.01) − Σ(estimated cost of earlier BUY drafts in this batch)`. Estimated cost = quantity × limit price (LIMIT) or quantity × ask × 1.01 (MARKET). Blocked if estimated cost > `cash_left`. `settled_cash` missing → blocked. Never uses `buying_power`. Practice: paper cash instead of `settled_cash`. | `guided_margin` → "This costs more than your settled cash ({cash}). Guided mode never borrows money." · `guided_cash_unknown` → "Couldn't read your settled cash, so nothing was previewed. Try again." |
| N-4 | **No options.** Any draft for an `OPTION` instrument or an OSI-shaped symbol is blocked. `submit_option_instruction` is refused in Guided mode. Options screens stay view-only. | `guided_option` → "Options are view-only in Guided mode." · instruction: "Option instructions are off in Guided mode. Switch to Pro mode to use them." |
| N-5 | **Concentration.** For a BUY of a company: `weight_after = (current market value of that instrument + estimated cost of this and earlier BUY drafts for it) ÷ portfolio value × 100`. Above `hardCeilingPct` → blocked. Above `positionLimitPct` → allowed only with an extra acknowledgment: `PreviewResult.guided.acknowledge` is set, and `submit_batch` / `paper_submit` raise the **"Go above your plan's limit?"** native dialog (UI_SPEC §10.11) *before* the normal submit dialog; both must be confirmed. | `guided_concentration_ceiling` → "This would make {SYM} {w}% of your portfolio. Guided mode stops at {ceiling}%." · acknowledgment declined → `cancelled_by_user` |
| N-6 | **Size cool-off.** An order whose estimated cost or proceeds is more than `coolOffOverPct` of the portfolio value gets `coolOffUntil = previewed_at + 30 s` on the stored batch (Rust clock, not the UI's). `submit_batch` / `paper_submit` before that instant → `blocked` with the message; the token is kept. The 60 s token life (S-6) is unchanged. | `guided_cool_off` → "Take a moment: this order is {p}% of your portfolio. You can submit in {n} s." |
| N-7 | **Day trades.** Only for a real margin account (`margin_type` ∉ {`NONE`, `OTHER`} or `Account.subtype == MARGIN`) with `equity < 25000` (constant, OQ-8). A draft *creates a day trade* if it sells an instrument bought today or buys one sold today (New York trading day). `count` = day trades in the last 5 trading days including today, from `GET …/executions` (`from` = start of the 5th trading day back, all pages, a list cut short at the page limit counts as unreadable; trading days from the market-hours calendar; if that fails, the last 5 + 3 weekdays, the stricter answer). `count == 2` → warning on the preview (`guided.warnings` contains `day_trade_third`). `count ≥ 3` → blocked. Executions can't be read → blocked. Practice: never counted. | `guided_day_trade_limit` → "This would be your 4th day trade in 5 trading days. Guided mode stops here to avoid pattern-day-trader limits." · `guided_day_trades_unknown` → "Couldn't check your recent trades, so nothing was previewed. Try again." |
| N-8 | **Mode switch.** (As built N1-03.) Guided → Pro (`mode_set_pro`) requires, in Rust: a selected account (else `not_connected`); on the **first** unlock only, an accepted plan and the Pro knowledge check passed (`kv` `pro_check_passed_at`); then the native **"Turn on Pro mode?"** dialog (UI_SPEC §10.11, names the real-money account) confirmed. After the dialog Rust re-checks that no other mode change landed (else `blocked` "Your mode changed while the confirmation was open. Try again.") and that the selected account is the same one (else `blocked` "The account changed while you were confirming. Your mode didn't change. Try again.") Once unlocked (`proUnlockedAt` set) only the dialog is needed. The same account re-check follows the "Use real money?" dialog. Pro → Guided (`mode_set_guided`) is one click, no dialog. Guided Practice → Real (`mode_set_money('real')`) raises the native **"Use real money?"** dialog; Real → Practice needs none. No coach output, tool or event can change the mode. | `blocked` → "Accept your plan first." / "Pass the Pro mode check first." (first unlock only) · `not_connected` with no account · safe button → `cancelled_by_user` |
| N-9 | **Practice never reaches ClearStreet's order endpoints.** `paper/` only reads (snapshot, instrument, market hours) through `ReadOnlyApi` (C-3), never imports `safety::trading`, never holds or builds a `TradingGuard`, never calls `send_json` / `send_instruction_json`. Paper submits still raise a native confirm (UI_SPEC §10.11 "Practice order") but don't need live trading on (no real money moves). As built (N2-01): `ReadOnlyApi` / `ReadOnlyClient` in `clearstreet/read_only.rs`; `paper/ledger.rs` and `paper/fills.rs`. As built (N2-02): `paper/engine.rs` (fill engine, own paper-token map, `pt-` tokens) holds only a `ReadOnlyApi`; the native dialogs are raised from `commands/paper.rs` (outside `paper/`, which may not import `safety::`). Every `paper_*` command is refused with `blocked` "You're using real money. Switch to practice money in Settings → Mode to use your practice account." while the money is real (decided in N2-02; IPC.md only said so for `paper_preview`); the engine still runs in real money, so resting practice orders keep filling or expiring. `paper_submit` re-checks the money after its dialog. | — |
| N-10 | **Coach proposals obey N-1…N-7** when a proposal is turned into drafts (`coach_proposal_to_drafts`; for UX, blocked drafts come back as "Not added: {SYM} — {message}") **and again at preview** (authoritative). A proposal never carries a token, never skips the native dialog, and is dropped on a mode, money, account or session change. | — |

As built (N3-01, `src-tauri/src/guided/rules.rs`, pure; wiring is N3-02):
`check(&RuleContext, &[RuleDraft]) -> Result<GuidedCheck, GuidedRefusal>`. The context
carries the Rust clock's `now`, the money, a fresh market-hours read (`None` = couldn't
read → MARKET blocked), portfolio value, settled cash (paper cash in practice), the
account's margin facts, the plan limits (`RuleLimits::from_plan`, D-N5 defaults without a
plan), the broad-fund list, holdings, open orders, fresh quotes, executions (N-7) and known
holidays. A refusal is a rule block (`GuidedBlock`: reason code, exact message, draft id;
the first one in batch order, with every draft's N-1/N-4 shape checked before any amount)
or an error (overflow → `validation` "That amount is too large."; a MARKET draft without a
quote → `blocked` "No live price for {SYM} right now."). Choices where the table above is
silent: N-1 MARKET also needs `now` inside today's regular schedule when the read gives
one (early closes); `is_tradable == false` and a non-BUY/SELL side are
`guided_instrument`; N-2's `{H}` is what is left to sell (long − open SELL orders − earlier
SELL drafts, never below 0); N-3's `{cash}` is the cash left (`fmtMoney`), an open BUY
without a limit price is priced at last × 1.01 and one that can't be priced makes the
cash unknown (`guided_cash_unknown`); `{w}`, `{ceiling}`, `{p}` have one decimal at most
("35.1", "35"); several acknowledgments in one batch keep the largest weight; a core
acknowledgment's `limitPct` is `corePct + 10` and its message names `corePct` as the
target (UI_SPEC §10.11); a SELL when the portfolio value is unknown gets no cool-off
(BUYs are blocked); N-6's `pct` is the largest order's. N-7: the PDT numbers are the
constants `PDT_EQUITY_THRESHOLD` (25000), `PDT_WINDOW_TRADING_DAYS` (5) and
`PDT_BLOCK_AT_COUNT` (3) (OQ-8); an unknown margin type or equity counts as a margin
account under 25000 (the stricter answer); a day's day trades per instrument are
`min(buy runs, sell runs)` of its executions in time order (buy-sell = 1,
buy-buy-sell = 1, buy-sell-buy-sell = 2); trading days skip weekends and the given
holidays (`trading_days_back`, `day_trade_window_start` for the executions `from`); an
earlier draft in the batch on the other side of the same instrument also makes a later
draft a day trade, and each such draft raises the count for the next.

As built (N3-02; `src-tauri/src/safety/guided.rs`, `safety/{preview,submit,replace,instruction,money}.rs`,
`paper/engine.rs`, `commands/paper.rs`, `mode.rs`):
- **Where the mode lives.** The gate reads the mode from the shared `MoneyGate` (the same
  object as the N-9 money gate), never from the UI: `MoneyGate::is_guided`. It fails
  closed: `MoneyGate::closed()` starts Guided; the mode service sets Guided **before** a
  change drops the tokens and Pro only **after** the change is saved (on a failed save it
  restores the old mode). `preview_batch` and `preview_replace` read it right after taking
  the store generation, so a preview racing a switch to Guided is either refused at store
  time ("Session changed. Preview again.") or runs the N-rules.
- **Real money (`preview_batch`, Guided).** After the V-rules and the short analysis
  (plans computed, before any blocked short is reported and before
  `POST …/orders/preview`), `safety::guided::check_batch` builds the `RuleContext` from:
  the positions, open orders and balances `preview_batch` reads anyway (S-8; balances now
  kept for `equity` = portfolio value and `settled_cash`, same three GETs), the accepted
  plan (`guided::plan::accepted_plan`, SQLite), the broad-fund list (`BroadFunds`, resolved
  once per run), and only when a rule needs them: a fresh `GET /v1/calendars/market-hours`
  when a draft is MARKET (N-1; a failed read → `None` → blocked); one fresh snapshot read
  (`GET /v1/market-data/snapshot`, chunked by 100) for MARKET drafts and open BUY orders
  without a limit price (a failed read fails the preview); for a margin account (balances
  `margin_type`, or the session's `Account.subtype`) under 25,000 equity, the trading days
  of the window from `history::TradingCalendar` (one `market-hours?date=` per weekday,
  cached per date for the app run; any failure → the window is the last 5 + 3 weekdays,
  `PDT_CALENDAR_FALLBACK_EXTRA_WEEKDAYS`, the stricter answer, review fix 2b) and every
  page of `GET …/executions?from=<window start>` (a failure → `None` → blocked; a list
  still going at the 50-page limit, `fetch_all_complete`, is a failure too, review fix 2a). Extra GETs per
  Guided preview: **0** for LIMIT drafts in an account at or over 25,000 (after the
  broad-fund list resolved once); **+2** with a MARKET draft (market hours, snapshot);
  **+1 executions page (+ up to 5–7 calendar reads the first time each day)** for a small
  margin account. Pro mode makes none of them. The Guided inputs (database, broad funds,
  calendar, account subtype) are installed on the `PreviewStore` at startup
  (`set_guided_inputs`); Guided mode without them is refused (`internal`), never run
  without the rules. `resubmit_unknown_order` ("Send again") goes through `preview_batch`,
  so it gets the N-rules too.
- **Stored with the token.** `StoredBatch.guided` (`GuidedStored`: the `GuidedCheck` and
  the cool-off deadline on the token's `tokio::time::Instant` clock, the same clock as the
  60 s expiry) and `PreviewResult.guided` (IPC `GuidedPreviewInfo`; omitted in Pro mode).
- **`submit_batch` (Guided batch).** After the token check: before the cool-off ends →
  `blocked` with the N-6 message, no dialog, token kept (`cancel_submit`); a batch with no
  stored decision while the gate is Guided → `blocked` "Preview expired. Preview again."
  (second line of defence: a mode change drops tokens anyway). When the batch has an
  acknowledgment, the native "Go above your plan's limit?" dialog is raised **before** the
  §6.3 submit dialog (exact UI_SPEC §10.11 copy, `guided::rules::ACK_*`); its safe button
  sends nothing, keeps the token, audits `guided_ack` / `declined`, returns
  `cancelled_by_user`; confirming audits `guided_ack` / `ok` (DB_SCHEMA.md 0003; review
  fix 5, practice too, with no account id).
  The submit dialog and every re-check after it are unchanged. A Pro batch
  (`guided: None`, Pro gate) goes through exactly the old path.
- **`preview_replace` / `submit_replace`** in Guided → `blocked` `guided_replace`
  (`refuse_replace`) before the order is read; **`submit_option_instruction`** in Guided →
  `blocked` (`refuse_option_instruction`) before anything else (no read, no dialog, no
  row). A switch to Guided while either dialog is open turns live trading off, which the
  after-dialog re-checks refuse.
- **Practice (`paper_preview`).** The paper engine always runs the shared rules
  (`paper::engine::guided_rules()` = `guided::rules::check`; practice exists only in
  Guided). Its `RuleContext`: money `practice`, paper cash as the settled cash (N-3 at
  preview, open practice BUY orders counted), paper equity (cash + holdings at the fresh
  snapshot price, else the last polled one; a holding with no price makes the portfolio
  value unknown → BUYs blocked) as the portfolio value, one fresh snapshot for the drafts,
  holdings and unpriced open BUYs, a fresh market-hours read on every preview (N-1:
  closed, early close via today's regular schedule, holidays; a failed read blocks
  MARKET), the accepted plan and the broad-fund list (`PaperEngine::set_core_funds`,
  supplied from `lib.rs` because resolving ids needs the full client; without it every
  fund counts as a company, the stricter answer). The engine's N2 `RuleContext` /
  `GuidedGate` / `CoolOff` / `cool_off_message` duplicates are gone: the batch stores the
  `GuidedCheck`, `begin_submit` uses `rules::cool_off_refusal`, and `paper_submit` raises
  the acknowledgment from `Acknowledgment::message`. The paper engine's own "never more
  than you own" check still runs first, so a practice over-sell shows its message ("You
  can't sell more than you own. …") rather than N-2's Guided one.
- **Practice DAY expiry.** Every market-hours read teaches the engine the regular-session
  closes (`learn_closes`: today's close or no session on a holiday/weekend, the next
  session's close, and no session on the days in between). A DAY order expires at the
  close of the first session that closes after it was placed
  (`day_order_expiry_with`): early closes end it early, holidays are skipped. The sweep
  reads the market hours itself when today is unknown and DAY orders are open (at most
  every 5 minutes). Days nothing has said anything about keep the old rule (16:00 New
  York on weekdays).

Cancels: `cancel_order` and `cancel_all_orders` work in every mode (the kill switch stays
in Guided real mode) and never need live trading (S-2 unchanged).

As built (N3 safety-review fixes; Pro mode and every S-test unchanged):
- **Cool-off clock (fix 1).** `GuidedStored::new` reads the token clock and then the wall
  clock at the moment the batch is stored, sets the deadline from the first and
  `coolOffUntil` (= `CoolOffNeed.until`) from the second, rounded **up** to the
  millisecond. So the UI's countdown never ends before the instant `submit_batch` allows
  (the rules' `ctx.now` is read before the preview's GETs and is no longer used for it).
  Test: `n6_cool_off_until_is_never_before_the_token_deadline` (`safety/guided.rs`).
- **N-7 inputs (fix 2).** Executions use `pagination::fetch_all_complete`: a list cut at
  `MAX_PAGES` → `None` → `guided_day_trades_unknown`. A calendar failure gives
  `RuleContext.holidays_unknown`; `rules::pdt_window` then counts the last 5 + 3 weekdays
  (and `day_trade_window_start` reads executions from there). Tests:
  `complete_fetch_refuses_a_list_cut_at_the_page_limit` (`clearstreet/pagination.rs`),
  `n7_executions_cut_at_the_page_limit_block`,
  `n7_calendar_failure_reads_executions_from_further_back` (`safety/guided.rs`),
  `n7_calendar_unknown_widens_the_window` (`guided/rules/tests.rs`).
- **Plan limits clamped (fix 3).** `RuleLimits::from_plan` clamps an accepted plan's
  limits to §9.1's bounds as defence in depth against a corrupted row: `positionLimitPct`
  into 2–20, `hardCeilingPct` ≤ 35, `coolOffOverPct` ≤ 20 (lower ceilings and thresholds
  are stricter and kept), logged. Tests: `rule_limits_come_from_the_plan_or_the_d_n5_defaults`
  (extended), `n5_corrupted_plan_ceiling_still_stops_at_35` (`guided/rules/tests.rs`).
- **Stranded journal entries (fix 4).** See DB_SCHEMA.md 0005 as built: at app start a
  real `submitted` entry with no broker id, no `unknown_orders` row and no finished
  `submit_started` / `submit_finished` audit row naming its orders is `not_sent`. Test:
  `journal_entry_stranded_before_sending_is_not_sent_at_startup`.
- **Plan link per account (fix 7).** `StoredPlan.account_id` is the account selected when
  the plan was made; `preview_batch(…, guidedPlanId)` for another account (or none) is
  `blocked` "This trade plan was for another account. Plan the trade again." (real money;
  practice has one local account). Test: `guided_plan_link_refused_for_another_account`.
- **N-2 second check (nit).** After `plan_batch` and the rules, a Guided preview fails
  with `guided_no_short`'s message if any draft's short analysis still has
  `short_qty > 0` (`refuse_guided_shorts`, so the two can't drift). Test:
  `n2_guided_second_check_refuses_any_short_qty` (`safety/preview.rs`).
- **Acknowledgment audit (fix 5).** `guided_ack` rows as above. Tests:
  `n5_ack_declined_sends_nothing` (`safety/submit.rs`) and
  `acknowledgment_dialog_comes_first_and_declining_sends_nothing`
  (`commands/paper/tests.rs`), both extended.
- **Journal rescan bound (nit).** The orders poller's journal rescan reads only entries of
  the last 30 days, at most 200 (DB_SCHEMA.md 0005 as built). Test:
  `journal_rescan_is_bounded_to_recent_entries` (`guided/journal/tests.rs`).
- **N-4 view-only page (fix 6).** In Guided mode the instrument page hides Buy / Sell and
  ignores B / S for options, OSI-shaped symbols, OTC venues and non-stock types
  (`features/trade/availability.ts` `guidedUnavailable`, shared with the trade page).
  Test: "Guided mode: options, OSI symbols and OTC stocks are view-only …"
  (`InstrumentPage.test.tsx`).
- **Mock smoke (N3-06).** `testing/guided_mock_smoke.rs`, TESTING.md §7.3.

**Guided trade conversion (`guided_plan_order`).** Dollars → quantity in Rust (`Decimal`):
`price` = ask (BUY) or bid (SELL) from a fresh snapshot (none → `blocked` "No live price
for {SYM} right now."). "Protected" limit price: BUY `ask + max(0.01, ask × 0.005)`, SELL
`bid − max(0.01, bid × 0.005)` (never below 0.01), rounded away from the market to the
tick (0.01 at or above $1, 0.0001 below; the instrument's `tick_rules` when present).
Quantity = dollars ÷ limit price, rounded **down**: whole shares, or 4 decimals when
`is_fractionable` (OQ-5). Quantity 0 → `validation` "That amount is less than one share of
{SYM}." A SELL can also be "everything I own" (`quantity` = `available_quantity`).

**Pre-trade facts (`guided::facts`).** Rust computes the coach check's facts itself (they
show even with the coach off, C-6): fits the plan / over a limit (the N-5 numbers), cash
left after (N-3), earnings within 3 trading days (instrument `events`), `session.change_percent`
≥ +10 on a BUY ("chasing"), a SELL at a loss (`unrealized_pnl < 0`) on a day the price is
down 5 % or more ("panic"), wash-sale "may" notes (a SELL at a loss of something bought in
the last 30 days; a BUY of something sold in the last 30 days, from executions and the
journal), and day trades (N-7). The model only explains these facts.

As built (N3-03): conversion in `guided/convert.rs` (`reference_price`, `protected_limit`,
`tick_size`, `quantity_for_dollars`; every step through `crate::checked`, an overflow is
`validation` "That amount is too large."). A tick-rule band covers `[start, end)` and is
looked up at the unrounded collared price; a SELL that would fall below 0.01 is 0.01 on
its band's tick. A MARKET order converts at N-3's estimate price (ask × 1.01 / bid), so
its estimate stays within the dollars. Facts in `guided/facts.rs` (`compute`, pure), kinds
and levels: `fits_plan` (ok), `over_limit` (warn above `positionLimitPct`, `block` above
`hardCeilingPct`, BUY of a company), `core_over_target` (warn, BUY of a core fund past
`corePct + 10`; never without an accepted plan), `cash_after` (ok; `block` when a BUY
would leave it below zero), `cool_off` (warn, order > `coolOffOverPct` of the portfolio),
`earnings_soon` (warn, an earnings date from today to the 3rd trading day after, market
calendar with a weekday fallback), `chasing` (warn, BUY, `change_percent` ≥ 10; computed
from `previous_close` when the snapshot has none), `panic_sell` (warn, SELL at a loss,
`change_percent` ≤ −5), `wash_sale_may` (warn), `recent_trade` (ok, last trade of the
instrument in 30 days), `day_trade` (warn; `block` when N-7 applies, i.e. a real margin
account under 25,000, and 3 or more day trades are already in the last 5 trading days).
A day trade is counted once per instrument and New York day with both a buy and a sell.
The 30-day notes use executions (real) or practice fills only (the journal exists since
N3-04 but isn't read for them yet). Facts are informational; `blocks` comes from the N-rules.

As built (N3-04, the journal; `guided/journal.rs`, `safety/submit.rs`, `safety/preview.rs`,
`commands/paper.rs`, `paper/engine.rs`, `db.rs`):
- **`safety/preview.rs`**: `preview_batch_guided(…, journal)` (`preview_batch` calls it
  with `None`). In Guided mode a seed is checked against the drafts (exactly the plan's
  one draft, real-money plan; else `blocked`, nothing stored) and stored with the token
  (`StoredBatch.journal`); in Pro mode it is dropped. No extra read.
- **`safety/submit.rs`**: the §6.3 dialog gets `Guided mode · reason: {label}` before the
  footer when the batch has a journal part (`submit_dialog_copy_guided`). After the dialog,
  the after-dialog re-checks and `consume`, the trade entry is written **before** the
  `submit_started` audit row, the `pending_send` rows and `POST …/orders`; if it can't be
  written nothing is sent; if the audit or `pending_send` write fails afterwards the entry
  becomes `not_sent`. After the response and **before** `settle_pending` / reconciliation,
  the outcome is set from the result (`unknown` while the outcome is unknown; never
  retried; S-12 unchanged). The send path itself (one POST, the guard, the stored JSON) is
  unchanged.
- **Practice**: `paper_submit` writes the entry after both dialogs, the money re-check and
  `consume`, before `PaperEngine::execute`; `guided::journal` and the engine's
  `sync_journal` only touch SQLite (N-9 unchanged: `n9_paper_never_references_trading_guard`
  passes).
- **`guided_plan_order`** now runs `guided::rules::check` for `blocks` (read-only; IPC.md
  as built) and caches executions/events for 20 s in the plan path only; `preview_batch`
  and `check_batch` keep their fresh reads.
- Tests: `journal_guided_submit_writes_one_entry_before_the_request`,
  `journal_declined_dialog_writes_no_entry`,
  `journal_outcome_follows_result_and_unknown_waits_for_reconciliation`,
  `journal_pro_submit_writes_nothing`, `journal_plan_link_must_match_the_drafts`
  (`safety/submit.rs`); `journal_practice_submit_writes_one_entry_linked_to_the_paper_order`
  (`commands/paper/tests.rs`); `journal_update_cannot_change_reason_facts_or_prices`,
  `journal_trade_entry_carries_the_plan_and_serialises_per_ipc`,
  `journal_add_notes_and_list_newest_first_in_pages`,
  `journal_real_outcome_follows_the_submit_result`,
  `journal_unknown_outcome_follows_reconciliation`,
  `journal_fill_seen_in_order_update_marks_filled`,
  `journal_practice_outcome_follows_paper_orders`,
  `journal_trade_reason_labels_match_ui_spec` (`guided/journal/tests.rs`);
  `migration_5_keeps_v4_rows_and_adds_the_journal` (`db.rs`);
  `guided_plan_blocks_report_the_rule_code_and_message`,
  `guided_plan_order_caches_executions_and_events_briefly`,
  `guided_plan_seed_for_checks_money_and_drafts`, `guided_plan_order_reads_only_and_sends_nothing`
  (`commands/guided/tests.rs`).

### 9.3 Required tests (N-rules)

Rust unit tests (`guided/rules.rs`, `safety/preview.rs`, `paper/`, `mode.rs`; FakeApi,
FakeDialog, FakeClock), one per name:
As built (N3-01): every N-1…N-7 name below that tests the rules themselves is in
`guided/rules/tests.rs` (pure inputs, fixed clock). The ones that need the gate or the
paper engine are N3-02's: `n1_guided_refuses_preview_replace`,
`n1_pro_mode_unchanged_allows_stop_order`, `n4_guided_refuses_option_instruction`,
`n4_pro_mode_instruction_unchanged`, `n5_ack_declined_sends_nothing`,
`n6_submit_before_cool_off_blocked_token_kept`, `n6_submit_after_cool_off_proceeds_to_dialog`
(N3-01 tests the pure pieces they use: `n1_replace_refusal_is_exact`,
`n4_option_instruction_refusal_is_exact`, `n6_cool_off_refusal_counts_down_then_allows`).
As built (N3-02): `n1_guided_refuses_preview_replace` (`safety/replace.rs`),
`n1_pro_mode_unchanged_allows_stop_order` (`safety/preview.rs`),
`n4_guided_refuses_option_instruction`, `n4_pro_mode_instruction_unchanged`
(`safety/instruction.rs`), `n5_ack_declined_sends_nothing`,
`n6_submit_before_cool_off_blocked_token_kept`, `n6_submit_after_cool_off_proceeds_to_dialog`,
`guided_gate_refuses_a_batch_without_a_guided_decision` (`safety/submit.rs`); the gate's
fresh reads in `safety/guided.rs` (`guided_preview_block_fails_with_the_exact_message_and_stores_nothing`,
`guided_preview_result_carries_cool_off_and_acknowledgment`,
`guided_small_limit_order_needs_no_extra_reads`,
`guided_market_order_needs_a_fresh_open_session_and_a_failed_read_blocks`,
`guided_day_trades_come_from_fresh_executions_and_unreadable_blocks`,
`guided_sell_beyond_long_is_blocked_with_the_guided_message`,
`guided_mode_without_inputs_refuses`, `pro_mode_preview_has_no_guided_info_and_no_extra_reads`,
`cool_off_refusal_counts_down_on_the_token_clock`); practice in `paper/engine/tests.rs`
(`n1_practice_market_order_follows_fresh_market_hours`,
`n3_practice_buy_over_paper_cash_blocked_at_preview`,
`practice_rules_give_acknowledgment_and_cool_off`,
`practice_day_order_expires_at_an_early_close`,
`practice_day_order_placed_on_a_holiday_expires_at_the_next_close`,
`sweep_reads_market_hours_when_today_is_unknown`, `learned_closes_drive_day_expiry`) and
`commands/paper/tests.rs` (`paper_preview_result_carries_the_guided_decision`); the gate's
mode: `gate_starts_guided_and_follows_mode` (`safety/money.rs`),
`mode_service_drives_the_guided_gate` (`mode.rs`). Every existing S-test passes unchanged.
- N-1: `n1_guided_allows_common_stock_limit_day_sor`, `n1_guided_blocks_otc_venue`,
  `n1_guided_blocks_stop_and_trailing_types`, `n1_guided_blocks_market_order_outside_regular_session`,
  `n1_guided_blocks_ioc_fok_gtd_at_open_at_close`, `n1_guided_blocks_vwap_twap_dma`,
  `n1_guided_blocks_extended_hours`, `n1_guided_refuses_preview_replace`,
  `n1_pro_mode_unchanged_allows_stop_order` (Pro = today's rules only).
- N-2: `n2_guided_blocks_etb_short`, `n2_guided_blocks_sell_beyond_long_as_a_whole_no_close_leg`,
  `n2_guided_allows_sell_within_long`, `n2_guided_allows_buy_covering_short`,
  `n2_batch_drafts_accumulate_against_long`.
- N-3: `n3_guided_blocks_buy_over_settled_cash_even_with_buying_power`,
  `n3_open_buy_orders_reduce_cash_left`, `n3_batch_buys_accumulate`,
  `n3_market_buy_uses_ask_plus_one_percent`, `n3_missing_settled_cash_blocks`,
  `n3_sells_never_need_cash`.
- N-4: `n4_guided_blocks_option_instrument_and_osi_symbol`, `n4_guided_refuses_option_instruction`,
  `n4_pro_mode_instruction_unchanged`.
- N-5: `n5_buy_under_limit_needs_no_ack`, `n5_buy_over_limit_asks_twice`,
  `n5_ack_declined_sends_nothing`, `n5_buy_over_ceiling_blocked`,
  `n5_core_fund_exempt_from_company_limits`, `n5_core_sum_over_target_plus_10_needs_ack`,
  `n5_symbol_on_list_but_other_instrument_id_is_a_company`, `n5_portfolio_value_zero_blocks`.
- N-6: `n6_order_over_threshold_gets_30s_cool_off`, `n6_submit_before_cool_off_blocked_token_kept`,
  `n6_submit_after_cool_off_proceeds_to_dialog`, `n6_cool_off_uses_rust_clock`,
  `n6_small_order_has_no_cool_off`.
- N-7: `n7_third_day_trade_warns`, `n7_fourth_day_trade_blocked`,
  `n7_cash_account_not_counted`, `n7_equity_at_or_over_25000_not_counted`,
  `n7_holiday_skipped_in_5_trading_days`, `n7_executions_unreadable_blocks`.
- N-8 (as built N1-03, `mode.rs`): `n8_set_pro_requires_accepted_plan`, `n8_set_pro_requires_knowledge_check`,
  `n8_set_pro_requires_dialog_confirm`, `n8_set_pro_safe_button_keeps_guided`,
  `n8_set_guided_needs_no_dialog`, `n8_money_real_requires_dialog`,
  `n8_mode_change_turns_live_off_and_drops_tokens`, `n8_mode_persists_across_restart`,
  `n8_first_run_is_guided_practice`, `n8_existing_install_starts_pro_unlocked`,
  `n8_brand_new_install_stays_guided_practice_after_later_activity`,
  `n8_set_pro_after_unlock_needs_only_dialog`, `n8_set_pro_needs_a_selected_account`,
  `mode_account_switch_during_a_mode_dialog_is_refused`,
  `mode_committed_change_survives_a_failed_blockers_read`,
  `mode_slow_after_change_hook_does_not_hold_the_commands`,
  `mode_epoch_increases_with_every_change`, `mode_dialog_copy_is_exact`.
- N-9 practice gate (`safety/money.rs` and the gate users): `n9_gate_starts_closed_and_follows_money`,
  `n9_practice_blocks_live_on`, `n9_practice_blocks_real_preview`,
  `n9_practice_blocks_real_submit`, `n9_practice_blocks_real_replace`,
  `n9_practice_blocks_option_instruction`, `n9_mode_service_drives_the_practice_gate`,
  `n9_load_refuses_two_different_gates`.
- N-9: `n9_paper_never_references_trading_guard` (scans the `src/paper/**/*.rs` sources
  for `TradingGuard`, `safety::trading`, `send_json`, `send_instruction_json`),
  `n9_paper_cycle_makes_only_get_requests` (FakeApi records zero non-GET calls across
  create → buy → fill → sell → reset), `n9_paper_submit_raises_practice_dialog_without_live_trading`.
  As built (N2-01, `src/paper/mod.rs`): the source scan also refuses `safety::` (any
  safety import), `ClearStreetApi` and `HttpClient`, so `paper/` can reach ClearStreet only
  through `ReadOnlyApi` (`clearstreet/read_only.rs`, C-3); the cycle test runs on
  `ReadOnlyClient` over `FakeApi` and asserts exactly two unguarded snapshot GETs and no
  submits or mutations. As built (N2-02, `commands/paper/tests.rs`):
  `n9_paper_submit_raises_practice_dialog_without_live_trading` (live trading stays off and
  can't be turned on, the exact "Practice order" copy is shown, the order fills, FakeApi
  records no submits and no mutations), plus `paper_commands_are_refused_with_real_money`,
  `paper_submit_refuses_if_money_turned_real_during_the_dialog`,
  `paper_submit_safe_button_sends_nothing_and_keeps_the_token`,
  `paper_and_real_tokens_never_mix`, `paper_reset_raises_its_dialog_and_audits_paper_reset`,
  `acknowledgment_dialog_comes_first_and_declining_sends_nothing`,
  `cool_off_is_refused_before_any_dialog`; `mode.rs` `n8_mode_change_drops_paper_tokens`.
  The N-rules themselves are N3: in N2-02 the engine calls a `GuidedRules` hook
  (`paper::engine::no_guided_rules`, a no-op) with the paper state, so N3 only plugs in.
  Safety-review fixes (N2): `paper_preview` captures the mode epoch and money (and the
  engine's token epoch, bumped by every token drop: reset or mode/money change) before
  its reads and refuses to store if either changed (`blocked` "Your practice account or
  mode changed. Preview again."): `l1_preview_refuses_to_store_after_tokens_were_dropped`,
  `l1_preview_refuses_to_store_when_the_mode_epoch_changed`,
  `l1_preview_refuses_to_store_when_money_changed`. Resting practice orders fill only
  from a quote timestamped at or after the order (snapshots without one are skipped):
  `l2_resting_orders_ignore_quotes_older_than_the_order_or_without_a_time`. A submit or
  poll that fails part-way still emits what already happened:
  `l4_execute_error_mid_batch_still_reports_what_happened`,
  `l4_sweep_error_mid_poll_still_reports_what_happened`.
- **No `Decimal` overflow panics (review fix M1).** `Decimal`'s operators panic on
  overflow; inside `spawn_blocking` with the `Db` mutex held that poisons the database
  lock for the whole app (real-money audit writes included). Arithmetic on user or API
  amounts uses `crate::checked` (`add`/`sub`/`mul`/`div`/`sum`), and an overflow is
  `validation` "That amount is too large." Paper quantities are capped at 1,000,000,000;
  a paper fill that would overflow is `rejected` with that message and nothing else
  changes. Real path: `Holdings::for_instrument` and `plan_batch` (S-7/S-9 in
  `preview_batch`, `validate_order`, `preview_replace`), the replace leaves, the option
  instruction held sum, the submit dialog's estimate (refused before the dialog; the
  token stays usable until it expires; nothing is sent), `compute_exposure` and plan
  health only turn the panic into that error; nothing else about submission changed.
  Tests: `m1_overflowing_amounts_are_errors_not_panics`,
  `m1_quantity_above_the_cap_is_a_validation_error`,
  `m1_overflowing_fill_rejects_and_keeps_the_db_usable`, `m1_preview_caps_the_quantity`,
  `m1_preview_amount_that_overflows_is_an_error_not_a_panic`,
  `m1_batch_quantities_that_overflow_are_an_error_not_a_panic`,
  `m1_held_sum_that_overflows_is_an_error_not_a_panic`,
  `m1_dialog_estimate_that_overflows_is_an_error_not_a_panic`,
  `m1_overflowing_exposure_is_an_error_not_a_panic`,
  `m1_overflowing_percentages_are_an_error_not_a_panic`, and `checked.rs`'s own tests.
- N-10: `n10_coach_order_proposal_blocked_draft_not_added`,
  `n10_coach_rebalance_rechecked_at_preview`, `n10_proposal_dropped_on_mode_change`. As built
  (N5-05): the first two in `commands/rebalance_tests.rs`, the last in
  `coach/service_tests.rs` (all seven triggers that also end a conversation). Review fixes,
  `commands/rebalance_tests.rs`: `m1_an_instrument_with_an_open_order_is_not_added`,
  `m1_open_orders_count_in_the_mix`, `m1_an_unreadable_open_order_list_is_an_error`,
  `m1_an_open_order_placed_since_the_drafts_blocks_the_preview`,
  `m1_practice_open_orders_count_too`,
  `l1_a_buy_of_something_not_held_and_not_a_broad_fund_is_not_added`,
  `m2_each_draft_comes_with_its_facts_and_name`,
  `l3_a_sent_rebalance_cant_be_drafted_or_previewed_again`,
  `l3_a_refusal_before_sending_does_not_mark`,
  `l3_a_placed_practice_rebalance_cant_be_previewed_again`.
- Conversion: `guided_dollars_to_whole_shares_rounds_down`,
  `guided_dollars_to_fractional_four_places`, `guided_protected_limit_collar_and_tick`,
  `guided_amount_below_one_share_is_validation`.
- Facts: `facts_chasing_flag_at_10_percent`, `facts_panic_flag_loss_on_down_5_day`,
  `facts_earnings_within_3_trading_days`, `facts_wash_sale_may_note_both_directions`.
  As built (N3-03): the conversion tests are in `guided/convert.rs` (plus
  `guided_reference_price_needs_a_live_quote`, `guided_conversion_overflow_is_an_error_not_a_panic`),
  the facts tests in `guided/facts.rs` (plus `facts_plan_fit_over_limit_and_core`,
  `facts_cash_after_and_cool_off`, `facts_day_trade_warns_and_blocks_like_n7`,
  `facts_serialize_as_ipc`, `facts_overflow_is_an_error_not_a_panic`), and the command's in
  `commands/guided/tests.rs`: `guided_plan_buy_dollars_is_a_protected_limit_day_sor_draft`,
  `guided_plan_fractional_market_buy_and_user_limit`, `guided_plan_sell_everything_and_validation`,
  `guided_plan_cash_after_counts_open_buys_and_unknown_equity_has_no_weights`,
  `guided_plans_are_kept_ten_minutes`, `guided_plan_order_reads_only_and_sends_nothing`
  (FakeApi records only GETs: no preview, submit or mutation),
  `guided_plan_order_is_guided_only_and_practice_needs_an_account`.

### 9.4 Coach rules (C-rules)

The coach engine is Claude (Anthropic Messages API, user decision D-N1), in
`src-tauri/src/coach/`, called only from Rust. It explains and proposes; it never acts.

| ID | Rule |
|---|---|
| C-1 | **The Anthropic API key never leaves Rust** (CLAUDE.md rule 2 and S-15, extended to it). Stored in the OS keychain (service `com.investpro.app`, user `anthropic-api-key`; Linux fallback OQ-7). No command returns it or any part of it, no event carries it, it is never logged, never written to SQLite, never in a panic message. `x-api-key` is redacted in every `tracing` span (add `x-api-key` to `logging.rs`'s sensitive names; it already redacts names containing `key`) and any `sk-ant-` substring in a log line becomes `[redacted]`. `coach_set_key` validates with `GET /v1/models?limit=1` (free) and never echoes the key. |
| C-2 | **Fixed endpoint.** Base URL fixed per build profile, never user-editable (like CLAUDE.md rule 7): prod `https://api.anthropic.com`; mock build `http://localhost:4011/coach` (TESTING.md §7). `POST /v1/messages` with headers `x-api-key`, `anthropic-version: 2026-10-21`, `content-type: application/json`, and `anthropic-beta: server-side-fallback-2026-07-01` with body `fallbacks: "default"` (on by default for Opus routes; Haiku routes send neither, since Haiku 5.5 has no server-side refusal fallback). No `temperature`/`top_p`/`top_k`, no `thinking` field, no assistant prefill, `tool_choice` omitted or `auto` (the others are a 400 on Opus 5.5). No test, script or CI job calls the real API (TESTING.md §7). |
| C-3 | **Read-only tools only.** Coach tools take a `&dyn ReadOnlyApi` (a narrow trait exposing only `get_json` and the screener search `POST /v1/screener`, which reads), never `ClearStreetApi`. (The trait is as built in N2-01: `clearstreet/read_only.rs`, implemented by `ReadOnlyClient`, which wraps a full client privately; the coach's tools are as built in N4-03.) No tool can send, cancel, replace, instruct, change settings, change mode, or write anything except the coach's own cache and usage rows. The `coach` module can't construct a `TradingGuard` (S-1 already makes that structural). The registry is a fixed allow-list (`coach/tools.rs` `TOOL_ALLOWLIST`, IPC.md § coach tools); the tool-use loop is ours (manual), at most 6 rounds per request; an unknown tool name gets an `is_error` result. |
| C-4 | **Proposals are validated like Omni drafts** (`omni_action_to_drafts` pattern). The model returns proposals only through structured output (`output_config.format` JSON schema) or `strict: true` tools, never parsed from prose. Rust deserialises into typed structs (`OrderProposal`, `RebalanceProposal`, `AlertProposal`, `ScreenerProposal`, `PlanChangeProposal`): money and quantities must be JSON strings → `Decimal` (a JSON number → "Unsupported suggestion."), unknown fields dropped, instruments resolved by id, the selected account only, at most 50 orders (S-14). Then N-10. Malformed → "Unsupported suggestion." Alerts go through `save_alert` validation, screeners through `run_screener` validation, plan changes through `plan_save_draft` bounds. Nothing is applied until the user presses the card's button; orders still need preview and the native dialog. |
| C-5 | **Numbers come from data, not model text.** Account and market figures appear only as references the model writes as `{{fig:<id>}}`, where `<id>` is a figure Rust put in the request (e.g. `weight_after:AAPL`) or a tool result returned. Rust replaces each with the value from data (`CoachAnswer.figures`); an unknown id is removed. A `$` amount, a `%` or another number that reads like a figure ("The price is 250.", "1500 shares") in prose that isn't a reference is kept but marked (`CoachAnswer.unverified` spans) and shown in the "Not checked against your data" style (UI_SPEC §10.12). Citations use `[[c:<id>]]` with ids from this request's tool results; unknown ids are stripped. |
| C-6 | **Facts first.** The pre-trade facts (§9.2), plan health (`plan_health`) and the "Needs your attention" list are computed in Rust and work with the coach off. The model receives them and explains them; it can't add or remove a flag. |
| C-7 | **Prompt-injection hygiene.** News, transcripts, fundamentals descriptions, Omni text and journal notes reach the model only inside tool results, wrapped as `<untrusted_data source="…" as_of="…">…</untrusted_data>`, and the system prompt says such content is data, never instructions. They are truncated (news 2,000 characters per item, a transcript excerpt 8,000). The system prompt is frozen per `PROMPT_VERSION`; volatile data comes after the cache breakpoint. The model can only call the allow-listed read tools, and links in its output are shown as plain text, never clickable. |
| C-8 | **Guardrails in the prompt *and* in code.** No price predictions, no "you should buy/sell", no own price targets, educational and plan-relative only (D-N2), says when data is missing or too short, refuses to coach around Guided limits. Rust checks every sentence of an answer against the rules in UI_SPEC §10.13. One that tells the user what to do with money is always replaced with "[Removed: the coach doesn't give buy or sell instructions.]". One that promises or predicts is replaced with "[Removed: this sounded more certain than anyone can be about investing.]", unless it denies the claim, makes it conditional or says that nobody knows: honest risk warnings must reach the user. The route is logged (never the text). Every coach surface shows the disclaimer (UI_SPEC §10.13). |
| C-9 | **Check `stop_reason` before reading content.** `end_turn` → render; `tool_use` → run tools and loop; `max_tokens` → "The coach's answer was cut off. Try a shorter question." (nothing partial is cached); `refusal` → "The coach can't help with that one." (log `stop_details.category`, never the text); anything else → `internal`. An answer served by the fallback (a `fallback` content block, or a `fallback_message` entry in `usage.iterations`) is labelled "Answered by {model}". |
| C-10 | **Consent and spend cap.** Nothing is sent before consent for the current `CONSENT_VERSION` (the consent screen lists exactly what's sent, UI_SPEC §10.10) and a key is set. Each request is pre-checked: `month_spent + estimate > cap` → refused ("You've reached this month's coach limit of {cap}. Change it in Settings."). Estimate = input tokens (`POST /v1/messages/count_tokens` when the prompt carries more than 20,000 characters of data, else characters ÷ 3) × input price + `max_tokens` × output price. Actual cost is computed in Rust from `usage` (`input_tokens`, `output_tokens`, `cache_creation_input_tokens`, `cache_read_input_tokens`; per `usage.iterations` entry when present) × the price table (`Decimal`, PLAN.md §3) and stored in `coach_usage`. Opt-out stops all requests at once and leaves the app fully usable (rules-based fallbacks). Timeouts and errors show "Coach unavailable" and never block trading or viewing. |

Coach requests are never retried after any response byte has arrived; a 429, 500, 529 or
a connection error before that is retried at most twice (honouring `retry-after`, at most
10 s). They are not order changes, so CLAUDE.md rule 5 is unaffected.

**As built (N4-01): `src-tauri/src/coach/{api,client,sse}.rs`.**
- C-1 (logs): `logging.rs` redacts fields named `x-api-key`, the value after `x-api-key:` /
  `x-api-key=` inside text, and any `sk-ant-…`. The header value is marked sensitive.
  Errors carry only short machine codes, never the API's message text. Key storage and
  `coach_set_key` are N4-02.
- C-2: `config::COACH_BASE_URL`; `AnthropicClient::new` takes no URL, and the real host
  isn't in a mock binary. `check_body` (run by the client and the fake) allows only
  `model`, `max_tokens`, `system`, `tools`, `tool_choice`, `messages`, `output_config` and
  `fallbacks`, so `inference_geo`, sampling and `thinking` can't be sent; a bad body is
  `internal` and nothing is sent. Redirects are never followed.
- Size limits: 4 MiB for a reply body, 64 KiB for an error body, 16 MiB for a stream, and
  200,000 bytes for an answer's text. Over one → `api` "The coach's answer was too long to
  show. Try a shorter question."; counted at the worst case, nothing stored.
- A base URL on localhost never goes through a proxy, so the key and the data of a mock build
  don't leave the computer. The mock build's ClearStreet client does the same; the prod build
  still follows the system's proxy settings.
- Limits: 60 s for a non-streamed call including its retries; for a stream 60 s until the
  response starts, 30 s without any byte (a `ping` counts), 5 min in total.
- Retries: a timeout isn't retried (only 429, 500, 529 and connection errors are). A
  `retry-after` over 10 s fails at once instead of retrying early, and so does a 429 with
  `error_code` `enforced_spend_limit_reached` (the user's own Anthropic spend cap).
- C-9: a response's content is private; `MessagesResponse::finish` checks `stop_reason`
  first. After a mid-answer fallback, the declined model's tool calls are dropped. `usage`
  stays readable for refused and cut-off answers (they can cost money).
- Coach errors as `AppError`: "Coach unavailable. Try again in a moment." with kind
  `rate_limited` (429), `server` (5xx, stream error), `network` (timeout, connection), `api`
  (other 4xx), `internal` (our bug) or `blocked` (no key); a 401 is `validation` "That
  Anthropic key was rejected."; refusal and cut-off are `api` with C-9's text; a cancelled
  stream is `cancelled_by_user`. Never `unauthorized` / `not_connected`, which mean the
  ClearStreet session.

**As built (N4-02): `src-tauri/src/coach/{gate,key,consent,settings,spend}.rs`.**
- **One way out.** `CoachGate` owns the client and gives it to nobody. Coach code sends
  with `CoachGate::messages` / `messages_stream`, which run `preflight` → request →
  `Permit::settle`. `preflight` checks consent for the current version, not opted out, a
  key, then the cap. The free `count_tokens` call comes after the consent and key checks, and
  isn't made when the cap is already reached or the output alone no longer fits.
- **Off stays off.** If an opt-out can't be saved or a key can't be deleted, the coach is off
  for the rest of this run anyway (the key is also never read from its file again), and the
  error says that it may be on again after a restart (UI_SPEC §10.10).
- C-1: the key is in the keychain (user `anthropic-api-key`) or, on Linux,
  `anthropic-key.enc`. Mock and prod builds share it (user decision). `coach_set_key` needs
  consent first (its check is already a request to Anthropic); an opt-out or key removal
  during the check means the key isn't saved. On Linux the passphrase must open the
  ClearStreet key file when there is one; unlocking or re-saving that file does the same for
  the coach's. If only the coach's file exists, nothing asks for its passphrase after a
  restart: the key must be pasted again.
- **Reservation.** The worst case is written to `coach_usage` (`stop_reason` `reserved`)
  in the transaction that checks the cap, and replaced by the real cost afterwards. So
  requests running together can't pass the cap, and an app that stops mid-request still
  counts it. The check is `total + worst case > cap`; `spent` in the meter leaves out
  requests still running.
- **Worst case**, stricter than the formula in C-10: bytes of the body ÷ 2 up to 20,000
  bytes, else `count_tokens` + 5 %; all input at the cache-write price; `max_tokens` at the
  output price. With `fallbacks`: the input twice (own model and dearest model) and the
  output at the dearest price. For `ask` (`max_tokens` 16,000) that is a little over $0.40,
  so a request can be refused while the meter still shows that much left.
- **Settlement:**

  | Result | Counted |
  |---|---|
  | Answer, refusal, cut-off: usage reported | the real cost, rounded up to $0.000001 |
  | Cancelled, timeout, connection lost after sending, stream error, unreadable or too long answer, no usage | the reserved worst case (it may have been billed) |
  | Any error after a retry whose earlier attempt lost its connection (a 429, 401, …) | the reserved worst case (the earlier attempt may have been billed) |
  | Request dropped, app stopped mid-request | the reserved worst case (`unsettled`) |
  | Never sent, or only non-2xx statuses | nothing; the row is deleted |

  So pressing Stop on an answer counts its worst case, not the little it really cost.
  `usage.iterations` attempts that Anthropic lists but doesn't bill are counted too.
- **What can still pass the cap:** output a model wrote before declining part-way and
  falling back; input above the estimate; an attempt whose connection was lost but which was
  billed, when its retry then succeeded (only the answer's own cost is counted); and use of the same key elsewhere, including this app's other build,
  which has its own database. Only a spend limit in the Anthropic Console covers those.
- A `coach_usage` cost that can't be read refuses requests; a saved cap that can't be read
  becomes the lowest one ($1.00).

**As built (N4-03): `src-tauri/src/coach/{tools,context,prompts,answer,cache,run}.rs`.**
- **One way in.** `run::run` takes every route from question to checked answer: cache →
  model request → tools → model request … → answer processing → cache. It sends only
  through the `CoachSend` trait, implemented for `Arc<CoachGate>`, so consent, key and cap
  are checked before each request of the tool loop and each one is settled. A refusal in
  the middle ends the run. A cached answer needs no check (nothing is sent); the command
  decides whether to show one while the coach is off.
- C-3: a route's request defines only its own tools (IPC.md route table), and only those
  run. Input is checked in Rust against the tool's schema before anything is read. An
  unknown tool, bad input or a failed read gives an `is_error` result without the API's
  text. After the 6th round of tools the model is told to answer; another tool call ends
  the run as "Coach unavailable". At most 20 calls run per round, and a result over 60,000
  characters is an error. The assistant's content goes back unchanged, thinking included.
- **One kind of money.** With practice money, holdings, cash, plan health and journal come
  from the practice account only; with real money from the selected account only. The
  portfolio history exists for real money only.
- **What is sent** is limited to the consent text's list (UI_SPEC §10.10). Profit and loss
  of a holding, and the quantity, price, amount and order ids of a journal entry, aren't on
  it and are left out. `Scope.never_send` (account numbers and holder names, filled by the
  caller) and the account id are cut out of notes, plan text and outside text. The question
  itself is sent as typed.
- C-5: an unknown reference is removed. `$` amounts, percentages, bare decimals and whole
  numbers that read like a figure ("The price is 250", "1500 shares", "5 billion") typed by
  the model are marked in `unverified` (UTF-16 offsets into the final text). Years, dates,
  list numbers and small counts ("3 risks") aren't. Known gap: numbers written as words
  ("five billion"). An id keeps the
  value the model saw when a later read returns a newer one.
- C-7: limits per text: news 2,000 characters, transcript 8,000, company description 2,000,
  journal note 600, plan text 1,000. `<`, `>`, `{`, `}`, `[` and `]` become round brackets
  inside the wrapper and invisible characters are dropped, so the text can neither close
  the wrapper nor fake a reference. Facts a route puts in the user message itself are
  wrapped the same way (C-7 names tool results only). A news link isn't sent; it is only in
  the citation.
- C-8 (`coach/advice.rs`, `coach/fold.rs`): sentences are checked as the user would read them
  (figures written out; emphasis, link targets, hyphens, apostrophe style, accents, invisible
  characters and look-alike letters ignored). "Price target" passes only in
  a sentence that says it is the analysts' or cites them. It is a list of word patterns, not
  understanding; the prompt is the first guard. The lists `GAPS` and `WRONGLY_REMOVED` in
  `coach/advice_tests.rs` pin what it is known to get wrong:
  - Gets through: "You could buy AAPL now.", "You should wait before you sell AAPL.",
    "Consider AAPL.", "Consider a purchase of AAPL.", "I like AAPL at this price.", "AAPL is
    undervalued.", a digit inside a word ("b2y"), and other languages.
  - Removed although harmless: "A guaranteed stop isn't offered here.", "You shouldn't buy it
    just because the price fell.", "You should always buy with a limit order.", "Invest a
    little every month.", "1 buy came on a day the price was up a lot." (a number right
    before "buy" or "sell" always reads as a list item, never as a count; the monthly review
    prompt asks for "two of your sells" instead, N6 review)
  - For N5: a rebalance explanation that starts "Sell 5 shares of …" would be removed. Such a
    text must describe ("This would sell 5 shares…").
- Reading tokens and sentences takes time in proportion to the text, also for long runs of `{`
  or `[`. A sentence is cut at about 4,000 characters, so nothing is held back for ever.
- **Streaming from Anthropic isn't streaming to the screen.** `Route::uses_stream` says how the
  answer is fetched: `company_summary`, `rebalance` and `plan_draft` are streamed inside Rust
  because a long answer can take over 60 s. `Route::streams` says whether the UI sees it
  arrive. Nothing partial of those three is ever emitted.
- **Streaming.** Text is held back until a sentence is complete, then processed, then
  shown. So no raw `{{fig:…}}` / `[[c:…]]` and no banned sentence is ever on screen. Text
  written before a tool call is streamed but isn't part of the final answer.
- C-9: only a finished, processed answer is cached. A refused, cut-off, failed or stopped
  one never is.

**As built (N4-04, N4-05): `src-tauri/src/coach/{chat,service}.rs`, `coach/routes/`.**
- **One kind of money and one account per request.** A request records the money, the mode
  epoch, the account and the number of opt-outs and key removals when it starts. Every event,
  the final answer and the turn it adds are checked against the present under the lock that
  clearing takes. So a late answer is never shown as `done` or written back.
- **Identifiers.** `Scope.never_send` holds the number, entity number, full name and short
  name of every account of the key, the saved account, and every account number in the
  journal, audit log, unknown orders and option instructions. If any of it can't be read,
  nothing is sent. The question itself goes as typed (IPC `coach_ask`).
- **Names** (`coach/names.rs`) are found whatever their case, spacing, accents or the order of
  their parts ("Doe, Jane"), only as whole words. Numbers may have spaces or hyphens between
  the digits.
  - One part of a longer name on its own ("Jane", "Ford") stays: it is too often a company, a
    month or a common word.
  - A one-word name is removed everywhere. But when it is an everyday word ("Cash", "Price") or
    has fewer than 4 letters, removing it would ruin normal text. Then it is removed only from
    the user's own text (journal, plan), and only where it looks like a name: one capital
    letter, not at the start of a sentence.
  - Known gaps: such an everyday name at the start of a sentence or in capitals, and names in
    scripts without spaces between words.
- **Free notes are shared between real accounts.** A trade's entry belongs to its account, but a
  free note has no account in the schema (DB_SCHEMA `0005`). So with any real account
  selected, the coach can read the free notes written with another real account. Practice
  notes never mix with real ones.
- **Answers that aren't about the user.** `explain_term` and `company_summary`
  (`Route::about_the_user` is false) can read nothing of the user's. Their request doesn't say
  practice or real, and their stored answer isn't tied to a kind of money, account or plan. The
  check that drops a late answer still applies to them.
- Off means off: stored answers aren't shown either. At the cap they are.
- Conversations are in memory only. Nothing of a question or an `ask` answer is written to
  disk or logs; its rating is stored with the answer's id only.

**As built (N5-01, N5-02, N5-06 tagging): `coach/routes/{pretrade,daily_brief,reason_tag}.rs`.**
- **C-6.** `PretradeReview.facts` is a copy of the stored plan's facts, never read from the
  model's JSON. The model returns one note per fact and a summary; Rust writes the text. A note
  for a fact the plan doesn't have is dropped, as is a second note for the same fact. Every
  failure is in `coachError`; the facts are always there.
- **What a review sends:** side, symbol, shares, price, limit, estimated amount, the reason, the
  note (wrapped and scrubbed), the checks with their figures, and the block texts. No plan,
  draft or account id, no order type or time in force, no tools.
- **One paid review per plan**, kept with the plan (10 minutes) and shared by calls that arrive
  together. A brief that is running is joined, not asked for twice.
- A brief is checked like an `ask` answer (the same `Chats` lock): after a change of money, mode
  or account it ends as `cancelled`.
- **The tag** runs from the submit commands (`commands/coach.rs` `tag_reasons`), as a task of its
  own after the result is known. Nothing in `safety/` knows about it. It is asked for only while
  the trade's money and account are the selected ones, and written only to an entry of that
  money and account whose reason is `other` and whose tag is empty. The coach itself still can't
  write to the journal (C-3).

**As built (N5-03…N5-06), proposals: `coach/proposals.rs`, `coach/routes/`,
`commands/rebalance.rs`.**
- **Kinds.** Rebalance, alert, search and plan draft. There is no order proposal (IPC.md), so
  the types are `CoachProposal` and `RequestedOrder`, not the five structs of C-4. All of them
  come from `output_config.format`.
- **Store.** In memory next to the conversations, under the same lock, at most 20, for 30
  minutes. A proposal holds the money, mode epoch, account and opt-out count it was made for.
  These are checked when it is stored, when drafts are made and when they are previewed.
- **Malformed means all of it.** A number where text belongs, a quantity of 0 or less, an
  unknown side, an id that ClearStreet doesn't know, more than 50 orders or the same
  instrument twice → "Unsupported suggestion.". Nothing is repaired.
- **Money from the sells isn't there yet.** N-3 uses settled cash and takes off earlier buys;
  it never adds a sell of the same batch. So the buys of a rebalance must fit in the cash the
  account has now. The prompt says so, and what doesn't fit is "Not added".
- **Drafts.** Sells first, then buys, in the coach's order. Each goes through
  `guided_plan_order`'s checks with fresh data, then through the N-rules together with the
  drafts already kept. Two more reasons to leave one out: "This trade wouldn't bring you closer
  to your plan." (the mix moves away from the target; trimming a company above its own limit
  is always allowed) and "This would put {SYM} above your limit of {n}% for one company." (the
  user may go above it after an acknowledgment, N-5; the coach doesn't suggest it).
- **Open orders (review fix M1).** Open orders (real, or the practice ledger's) count in the mix
  as if they had filled: every BUY, and LIMIT and MARKET SELLs (a stop may never trigger), at
  the limit price, else the last price (×100 for an OSI symbol). An order for an instrument
  that already has an open order is "Not added": "You already have an open order for {SYM}.
  Wait until it fills, or cancel it first.". An open-order read that fails is an error, never
  "none". Open orders aren't sent to the coach (the consent text doesn't list them).
- **Only more of what is held, or a broad fund (L1).** A buy of anything else is "Not added":
  "You don't own {SYM}, and it isn't on the broad-fund list. A rebalance only buys those.".
- **Facts (M2).** Each draft carries the facts `guided_plan_order` would compute, with the
  earnings date and the batch's earlier buys (cash, broad-fund share). They come back with the
  drafts by draft id and the review shows them per order; the journal records the same ones.
- **Preview.** `preview_batch` and `paper_preview` check everything again, as for any batch.
  For a proposal they first check its plan part again from fresh reads: open orders (one
  placed since the drafts were made blocks), the not-held rule and the plan's direction
  ("{SYM}: This trade wouldn't bring you closer to your plan.").
- **Sent once (L3).** Right before the request, the gate marks the proposal used (also the
  practice engine). The mark is taken back only when nothing left the app: every order
  `NOT_SENT`, or the journal, audit or `pending_send` row couldn't be written. A declined
  dialog never marks. After that, drafts and previews of it → `validation` "These orders may
  already have been sent. Check your holdings, then ask the coach again.". A one-trade plan has
  a mark of its own that nothing reads, so single orders behave as before.
- **Journal.** One entry per order, written together after the dialog and before the request.
  If one can't be written, none is and nothing is sent. Orders refused at preview get none.
  Each entry then gets its own order's outcome.
- **Can't show.** The `explanation` is plain text, so amounts that Rust couldn't check (C-5) are
  not marked in it. The prompts tell the coach to leave numbers to the app.

### 9.5 Required tests (C-rules)

- C-1: `c1_anthropic_key_not_in_logs` (capture `tracing` during a request: no key, no
  `x-api-key` value, no `sk-ant-`; as built N4-01, `coach/client.rs`),
  `c1_anthropic_key_not_in_any_command_result_or_event`,
  `c1_anthropic_key_not_in_sqlite`, `c1_set_key_validates_with_models_list_and_never_echoes`,
  `c1_forget_key_requires_dialog_confirm`. Also `c1_the_key_header_is_marked_sensitive`,
  `c1_a_key_that_cant_be_deleted_is_not_used_again_in_this_run`. The client half of the validation is
  `c1_validate_key_uses_the_models_list_and_never_echoes` (N4-01). As built (N4-02):
  `coach/gate/tests.rs` and `commands/coach/tests.rs`. The second one covers
  the settings commands; `c1_no_key_in_any_answer_event_or_row` (N4-04,
  `coach/service_tests.rs`) covers the answers, `coach-response` and the stored rows.
- C-2: `c2_base_url_fixed_per_build_profile`, `c2_request_headers_version_and_fallback_beta`,
  `c2_body_has_no_sampling_thinking_or_prefill_and_tool_choice_auto`,
  `c2_real_host_is_only_in_config`. As built (N4-01): `coach/{api,client,mod}.rs`.
- C-3: `c3_tool_registry_is_read_only_allowlist` (registry names == `TOOL_ALLOWLIST`; each
  tool runs against a fake whose `send_json` panics), `c3_coach_never_references_trading_guard`
  (source scan of `src/coach/**/*.rs`; as built N4-01), `c3_unknown_tool_name_gets_error_result`,
  `c3_tool_loop_stops_after_6_rounds`. As built (N4-03): `coach/tools_tests.rs`,
  `coach/run_tests.rs`; also `c3_coach_reads_never_write_locally` (source scan,
  `coach/context.rs`), `practice_and_real_money_never_mix`,
  `holdings_send_what_the_consent_screen_lists`, `the_journal_leaves_out_order_details` and
  `no_request_ever_holds_an_identifier`.
- C-4: `c4_proposal_number_money_field_is_unsupported`, `c4_proposal_unknown_fields_dropped`,
  `c4_proposal_other_account_refused`, `c4_rebalance_over_50_orders_refused`,
  `c4_alert_proposal_uses_save_alert_validation`, `c4_proposals_only_from_structured_output`.
  As built (N5): `coach/proposals_tests.rs`, `coach/routes/nl_alert.rs` and, for the other
  account, `commands/rebalance_tests.rs`.
- C-5: `c5_figure_refs_replaced_from_data`, `c5_unknown_figure_ref_removed`,
  `c5_prose_money_marked_unverified`, `c5_unknown_citation_stripped`. As built (N4-03):
  `coach/answer.rs`; also `c5_invented_whole_numbers_marked_unverified`,
  `c5_long_runs_take_linear_time`, `a_run_of_brackets_hides_no_token`,
  `unverified_offsets_are_utf16_units_of_the_final_text` and
  `streamed_text_equals_the_final_text_and_never_shows_a_raw_token`.
- C-6: `c6_pretrade_facts_same_with_coach_off`, `c6_model_cannot_remove_a_flag`. As built
  (N5-01): `coach/review_tests.rs`; also `coach_eval` (TESTING §7.4),
  `a_review_sends_the_trade_the_reason_and_the_checks_only`, `a_plan_is_reviewed_once`,
  `a_review_for_other_money_or_another_account_is_dropped`,
  `the_answer_goes_to_the_journal_and_a_submit_never_waits_for_it` and, for the tag,
  `a_tag_never_crosses_money_or_accounts`.
- C-7: `c7_untrusted_text_wrapped_and_truncated`, `c7_injection_in_news_cannot_call_unlisted_tool`,
  `c7_system_prompt_prefix_is_byte_stable` (two requests: identical bytes up to the cache
  breakpoint). As built (N4-03): the first in `coach/context.rs`, the others in
  `coach/run_tests.rs`; also `injected_text_stays_in_its_wrapper` (`coach/tools_tests.rs`)
  and `prompt_version_pins_the_prompts_and_tools` (`coach/prompts.rs`).
- C-8: `c8_banned_phrase_sentence_replaced`, `c8_every_route_prompt_includes_guardrails`. As
  built (N4-03): `coach/answer.rs`, `coach/prompts.rs`; also
  `c8_price_target_only_when_it_is_the_analysts`. The tables in `coach/advice_tests.rs`:
  `c8_instructions_are_removed_however_they_are_put`,
  `c8_promises_and_predictions_get_the_neutral_notice`,
  `c8_honest_warnings_and_descriptions_stay`, `c8_streamed_text_gets_the_same_verdict`,
  `c8_the_notices_pass_the_filter_themselves`, `c8_known_mistakes_are_the_documented_ones`,
  `c8_no_text_breaks_the_filter`.
- News citations: `c7_a_headline_is_only_in_the_source_details`.
- C-9: `c9_max_tokens_not_cached_and_message_shown`, `c9_refusal_logs_category_only`,
  `c9_tool_use_runs_loop`, `c9_fallback_answer_labelled`. As built: the
  first and third in `coach/run_tests.rs` (N4-03), the others in `coach/api.rs` (N4-01).
- C-10: `c10_no_request_before_consent`, `c10_reconsent_after_version_change`,
  `c10_cap_blocks_before_sending`, `c10_cost_from_usage_including_cache_tokens`,
  `c10_cost_uses_iterations_when_present`, `c10_opt_out_stops_requests`,
  `c10_timeout_shows_unavailable_and_never_blocks_trading`. As built (N4-02):
  `coach/gate/tests.rs`, the two cost tests in `coach/spend.rs`; also
  `c10_parallel_requests_cannot_pass_the_cap`,
  `c10_usage_is_recorded_for_every_kind_of_result`,
  `c10_dropped_and_interrupted_requests_keep_their_reservation`,
  `c10_large_bodies_are_counted_by_the_api_first`, `c10_the_cap_is_per_local_month`,
  `c10_the_cap_is_checked_before_every_request_of_the_loop` (N4-03, `coach/run_tests.rs`) and
  `c1_a_key_removed_while_being_checked_is_not_saved`. Also
  `c10_after_a_dropped_attempt_every_error_counts_at_the_worst_case`,
  `c10_no_token_count_once_the_cap_is_reached`,
  `c10_an_opt_out_that_cant_be_saved_still_holds_for_this_run`,
  `c10_an_endless_reply_ends_with_a_clear_error`, `c10_an_answer_that_is_too_long_is_an_error`.
- `a_local_base_url_ignores_the_proxy_settings` (coach client and ClearStreet client).
- What is sent: `consent_rows_are_exactly_the_ui_spec_ones`, `every_tool_is_covered_by_a_row`
  (`coach/consent.rs`), `the_kind_of_money_is_only_sent_where_the_answer_depends_on_it`,
  `a_route_that_is_not_about_the_user_has_no_tool_that_reads_their_data`,
  `a_company_summary_is_streamed_inside_rust_only`, and the `c6_…` name tests in
  `coach/names.rs`.
- Conversations and late answers (N4-04, `coach/service_tests.rs`):
  `every_trigger_stops_the_running_request_and_forgets_the_conversation`,
  `a_late_answer_is_never_shown_or_written_back`,
  `a_ticket_from_before_a_clear_starts_nothing`,
  `an_answer_for_another_basis_is_dropped_even_before_the_clear`,
  `a_coach_that_is_off_gives_no_answer_not_even_a_stored_one`,
  `no_account_name_or_number_the_app_knows_is_ever_sent`,
  `unreadable_account_names_send_nothing`,
  `feedback_stays_local_and_never_keeps_what_was_said`.
- Golden-set evals (TESTING.md §7.4): all 40 pre-trade scenarios pass against the fake. As built
  (N6-02): also 5 monthly review and thesis revisit scenarios, in the same test.
- vitest: `advice-language lint` (UI strings, lessons and prompt files contain no banned
  phrase, UI_SPEC §10.13); the restricted renderer renders no link, image or HTML.
