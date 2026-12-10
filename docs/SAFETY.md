# InvestPro: trading safety rules

Everything in this file is enforced in **Rust** (`src-tauri/src/safety/` and
`src-tauri/src/orders/`). The React form may repeat the checks for fast feedback, but the
Rust checks are the ones that count. Each rule has an ID (S-n); tests must reference it in
their name, e.g. `fn s7_short_blocked_when_hard_to_borrow()`.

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
