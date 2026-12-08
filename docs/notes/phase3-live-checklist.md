# Phase 3 live checklist (task P3-11)

You run this by hand on **production** with the `prod` build and your own ClearStreet
key. Nobody else runs it: no agent, no script, no CI (CLAUDE.md rule 8). Some steps in
Parts B and C send real requests to ClearStreet. They are kept small: 1 share of a cheap,
liquid stock, as a limit **buy** priced far below the market, so it rests and can be
cancelled.

It covers the "Manual live checks" in `docs/SAFETY.md` §8, plus the safety behaviour that
only shows up in the real app (native dialogs, the live trading switch, key handling), and
a few API behaviours the spec doesn't document.

There are four parts. Do them in order, and stop at the first failure:

- **Part A: no funds needed, nothing is sent.** The live toggle, dialogs, preview,
  validation, blocked shorts, the key paste. Safe on an unfunded account at any time.
- **Part B: one real request, expected to be rejected.** Only while the account has
  **no money**. It checks how a buying-power rejection comes back.
- **Part C: real orders (needs funds).** Place, replace and cancel 1-share orders, then
  the kill switch.
- **Part D: visual checks against the mock.** Things agents couldn't see. No real API.

At the end, fill in "Undocumented API behaviour" and "What to send back".

## Before you start

- Check out the branch to test and run `pnpm install`.
- **What's built:** P3-01…P3-10 and the safety audit fixes are merged on `p3-phase3`.
  Open orders have **Replace** and **Cancel** buttons, the top bar has **Cancel all (n)**,
  and UNKNOWN rows have **Check now** (and, once not found, **Dismiss** / **Send
  again…**).
- Port 1420 is used by another project on this machine, so every `tauri dev` command
  below moves the dev server to 1440. The prod build:
  ```bash
  pnpm tauri dev --features prod --config '{"build":{"devUrl":"http://localhost:1440","beforeDevCommand":"pnpm dev --port 1440"}}'
  ```
  The top bar must **not** say MOCK, and there must be no "Mock build: no real orders,
  sample data." banner. If either one shows, you are on the mock build: stop and restart
  with the command above.
- Have your API key (JWT) ready. Paste it only into the app's Connect screen, never into a
  terminal, file or chat. The key from Phase 1 is probably still in the keychain
  (`com.investpro.app` / `clearstreet-api-key`), so the app may connect without asking.
- Keep the app's terminal visible. Note any `WARN`/`ERROR` lines and their `request_id`.
  They never contain the key (the `Authorization` header is redacted). The same log is in
  `~/Library/Logs/com.investpro.app/investpro.log`.
- **How the native dialogs behave on macOS (known limitation S-4, accepted):** Enter
  always presses the **safe** button (it sits in the first slot). Escape only works when
  the safe button is labelled exactly "Cancel", which is only the submit dialog. In every
  other dialog Escape does nothing and there is no close button, so click the safe button.
  Only a click on the exact confirm label confirms.
- Pick a stock for Part C now. Use a cheap, very liquid common stock (for example `F`,
  around $10–12). "Far price" below means about **30% under the last price**, rounded to
  cents (for example last $11.00 → limit `7.70`). If ClearStreet rejects a price as too far
  from the market, note the error and try 20% under, then 10% under. Always **buy**, never
  sell: there's no position, so a sell would be a short, and Phase 3 blocks shorts anyway.
- For Parts B and C, run during regular market hours (9:30–16:00 New York time) on a
  trading day, so DAY orders behave normally. Part A works at any time.

---

## Part A: no funds needed, nothing is sent

Nothing in Part A reaches an order endpoint. `POST /orders/preview` is called, but it
only prices the orders and sends nothing.

### A1. Live trading is off at startup (S-3)

1. Start the prod build and let it connect.
   - [ ] The top-bar toggle reads **LIVE TRADING OFF**: grey background, hollow dot.
   - [ ] On the Orders page, the batch card's Submit button is disabled once there is a
         preview (see A4), with the tooltip "Turn on live trading to submit".
2. Quit the app completely (⌘Q, not just close the window) while live trading is **on**
   (turn it on as in A2 first), then start it again.
   - [ ] It starts with **LIVE TRADING OFF**. The setting is never saved.

### A2. Turning live trading on needs the native dialog (S-3, S-4)

1. Click **LIVE TRADING OFF**.
   - [ ] A native macOS warning dialog (not an in-page modal) appears, titled
         **"Turn on live trading?"**
   - [ ] The message reads: "Orders and option instructions will go to ClearStreet and use
         real money. Account Margin ••••NNNN. Every order still needs its own
         confirmation. You can turn this off at any time from the top bar." (`Cash` instead
         of `Margin` for a cash account; only the last 4 digits are shown.)
   - [ ] The buttons are **Keep off** (default, highlighted) and **Turn on**.
2. Press **Enter**.
   - [ ] The dialog closes and the toggle still reads LIVE TRADING OFF.
3. Click the toggle again and press **Escape**.
   - [ ] Nothing happens and the dialog stays open (expected on macOS: no button is
         labelled "Cancel"). Click **Keep off**. The toggle still reads OFF, with no error
         tooltip.
4. Click the toggle again and click **Turn on**.
   - [ ] The toggle reads **LIVE TRADING ON**: amber background, border and text, filled
         dot.
5. Click **LIVE TRADING ON**.
   - [ ] It turns off right away, with **no** dialog.

### A3. Order ticket validation (V-rules)

On the Orders page, use the ticket. Nothing here calls ClearStreet except the symbol
search, quote and `validate_order`.

1. Type your Part C stock in Symbol and pick it.
   - [ ] The quote strip shows bid × size, ask × size, and "ClearStreet · Ns".
2. Quantity `0`.
   - [ ] "Enter a quantity greater than 0."
3. Quantity `1`, type Limit, empty limit price.
   - [ ] "Required for limit orders."
4. Limit price `7.12345`.
   - [ ] "Too many decimal places."
5. Type Stop limit.
   - [ ] Limit price **and** Stop price fields both show; with Stop price empty:
         "Required for stop orders."
6. Type Trailing stop limit.
   - [ ] Trailing offset, its PRICE/BPS type and Limit offset show, and limit/stop are
         gone.
7. TIF Good till date with a date in the past.
   - [ ] "Pick a future expiry date and time."
8. Strategy: with type Stop, VWAP/TWAP/DMA are **disabled with a tooltip**, not hidden.
   With type Limit and DMA, an empty Destination gives "DMA needs a destination." and
   Extended hours is disabled.
9. Fractional quantity `0.5` on a stock that isn't fractionable (if yours is, skip this).
   - [ ] "{SYM} can't be traded in fractional shares."
10. Set it back to: **Buy, 1, Limit, far price, Day, SOR**, Extended hours off.
    - [ ] No field errors. The estimate block shows "Estimated cost" ≈ the price,
          "Buying power after", and "Assumes a full fill at the limit price. Not a
          guarantee of fill or final cost."

### A4. Preview sends nothing, expires after 60 s (S-5, S-6)

1. With the A3 step 10 order, click **Add to batch**, then **Preview batch** (or ⌘Enter).
   - [ ] The batch card's header reads "Batch preview · 1 ready, 0 rejected" (or
         "0 ready, 1 rejected" if ClearStreet's preview flags buying power on an unfunded
         account: **note which**, and the exact `{type}: {description}` text).
   - [ ] A READY row shows the order in mono (e.g. `BUY 1 F LMT 7.70 DAY · OPEN`) and
         "Cost $… · BP after $…".
   - [ ] The Orders list shows **no** new order. Nothing was sent.
2. Wait 60 seconds without touching anything.
   - [ ] "Preview expired. Preview again." appears, and **Submit 1 order…** is disabled
         even if live trading is on.
3. Preview again, then change the ticket (e.g. the price).
   - [ ] The preview is invalidated (expired message, Submit disabled).

### A5. Live off blocks submit, and the safe button sends nothing (S-2, S-4)

1. Live trading **off**. Preview the 1-share order.
   - [ ] **Submit 1 order…** is disabled, with the tooltip "Turn on live trading to
         submit".
2. Turn live trading **on** (A2), preview again, click **Submit 1 order…**.
   - [ ] A native dialog titled **"Send 1 live order?"** appears.
   - [ ] The message has: `Account Margin ••••NNNN`, a blank line, the order line
         (`BUY 1 {SYM} LMT {price} DAY OPEN`), a blank line, `Est. cost  $…` and
         `BP after  $…`, a blank line, then "Assumes a full fill at the limit price. Not a
         guarantee of fill or final cost. Real money."
   - [ ] The buttons are **Cancel** (default) and **Send 1 order**.
3. Press **Escape** (this dialog's safe label is "Cancel", so Escape works here).
   - [ ] The dialog closes, nothing is sent (no new order in the lists, no "Sent …"
         callout), and the batch is still there.
4. Submit again and press **Enter**.
   - [ ] Same as step 3: nothing sent.
5. Submit again and click **Cancel**.
   - [ ] Same: nothing sent.
6. Turn live trading off. Leave the batch for now (Part B uses it, or click Remove).

### A6. Shorts are blocked in Phase 3 (S-7, P3-03)

1. With no position in the stock: **Sell, 1, Limit**, any price.
   - [ ] A red callout reads "Can't short {SYM}: short selling arrives in Phase 6."
   - [ ] **Preview batch** is disabled. You can't get to a preview, so nothing can be sent.
2. Optional: try a hard-to-borrow name, for example a heavily shorted meme stock.
   - [ ] Still blocked, with the same Phase 6 message (the flag blocks every short before
         the borrow checks).

### A7. A key paste turns live trading off (SAFETY.md §7)

1. Turn live trading **on**.
2. Open the Connect screen. There is no menu item for it yet, so open the dev tools
   (right-click → Inspect Element, or ⌥⌘I), go to the Console, and run
   `location.assign('/connect')`. The page reloads on the Connect screen. (Reloading the
   page doesn't change live trading: the flag lives in Rust.)
3. Paste the **same** key and click **Connect**.
   - [ ] You land on the Portfolio page with **LIVE TRADING OFF**. Any preview from before
         can't be submitted ("Preview expired. Preview again." or no preview at all).
4. Optional, if you have more than one account: turn live trading on, then switch accounts
   in the top bar.
   - [ ] Live trading goes off.

### A8. Cancel all with nothing open does nothing

With **no** open orders (live trading on or off, it doesn't matter):

1. Look at the top-bar **Cancel all (0)** button.
   - [ ] It is disabled, with the tooltip "No open orders". Clicking it does nothing.
2. If the count is ever stale (it shows a number but the Open tab is empty), click it.
   - [ ] **No** native dialog appears and nothing is sent: Rust reads the open orders
         first, finds none and returns `requested: 0` without a `DELETE`. The screen
         reader announces "No open orders to cancel."
   - [ ] No red error, no crash, no `cancelling all open orders` line in the terminal.

---

## Part B: one real request, expected to be rejected (unfunded account only)

**Skip Part B if the account has any money in it.** With no buying power, ClearStreet's
risk check should reject the order, so nothing rests. This is the only way to see a real
risk rejection without funding the account, and it tells us which ID ClearStreet puts in
`details[].subject` (see "Undocumented API behaviour").

### B1. Submit 1 share with no buying power

1. Ticket: **Buy, 1, Limit, far price, Day, SOR**. Add to batch, preview.
2. Turn live trading on and click **Submit 1 order…**. In the dialog, click
   **Send 1 order**.
   - [ ] The dialog closes and you see **one** of these. Note which, with the exact text:
     - **"1 order(s) rejected."** with `ip-…  BUYING_POWER: {description}` (or another
       type). This means the rejection named our client ID.
     - **"Outcome unknown for 1 order(s)."** The response didn't name our client ID
       (probably the broker's order ID instead), or it was a status we don't map. The Open
       tab then shows an "UNKNOWN · CHECKING" row that turns into "UNKNOWN · NOT FOUND"
       after about 60 s. You may click **Check now** (one lookup by client ID, read-only;
       it says "Found at ClearStreet. It now appears with the open orders." or "Not found
       at ClearStreet yet."). Once it reads NOT FOUND, click **Dismiss** to clear it. Do
       **not** use **Send again…** here.
     - **"Sent 1 order(s) to ClearStreet."** ClearStreet accepted it despite there being
       no funds. Go to the Open tab: it should be there as NEW (or PENDING_NEW). **Cancel
       it right away** as in C3 (allowed with live trading off). A far-from-market 1-share
       buy won't fill in the meantime.
   - [ ] The terminal shows a `submitting orders` line and a result line with a
         `request_id`. Copy the `request_id`.
3. Turn live trading off.

---

## Part C: real orders (needs funds)

This needs a funded account with at least about $20 of buying power and regular market
hours. Every order here is **1 share, limit buy, far below the market, Day**.
After each step, check that nothing has filled. If anything ever **fills**, stop: you now
own 1 share. Tell me, and sell it later by hand if you want.

### C1. Place one order (SAFETY.md §8: "preview → confirm → appears open")

1. Ticket: **Buy, 1, Limit, far price, Day, SOR**. Add to batch → Preview batch.
   - [ ] READY, "Cost $… · BP after $…" looks right.
2. Live trading on → **Submit 1 order…** → check the dialog text (as in A5) → **Send 1
   order**.
   - [ ] "Sent 1 order(s) to ClearStreet. Track them in the order list."
   - [ ] Within about 2 s the **Open · 1** tab shows it: badge NEW (or PENDING_NEW/QUEUED
         first), order text, FILLED `0 / 1`, `DAY · SOR`, a client ID starting `ip-`.
   - [ ] The top bar shows **Cancel all (1)**.
   - [ ] The batch is cleared, so the same preview can't be sent twice.
3. Turn live trading **off**. (Cancels must still work with it off. Replace needs it on.)

### C2. Replace the price

1. With live trading **off**, on the open order click **Replace**.
   - [ ] The order ticket is swapped for a **Replace order** card: the order line in mono,
         its client ID, and only the fields this order type uses (for a limit order:
         **Quantity** and **Limit price**), pre-filled. A **Close** button returns to the
         normal ticket.
   - [ ] Under the buttons: "Preview never sends. Replacing opens a system confirmation
         dialog."
2. Change the limit price by +$0.10 (still far below the market) → **Preview replace**.
   - [ ] A box shows **Before** `BUY 1 {SYM} LMT {old} DAY` and **After**
         `BUY 1 {SYM} LMT {new} DAY`. Nothing was sent (the order is unchanged).
   - [ ] **Replace order…** is disabled, with "Turn on live trading to submit" (live
         trading is off). **Preview again** is next to it.
   - [ ] Optional: wait 60 s. "Preview expired. Preview again." and **Replace order…**
         stays disabled.
3. Turn live trading **on** (preview again if it expired), click **Replace order…**.
   - [ ] A native dialog titled **"Replace this order?"** appears, the message is
         `Before: BUY 1 {SYM} LMT {old} DAY` / `After: BUY 1 {SYM} LMT {new} DAY`, and the
         buttons are **Keep current** (default) / **Replace**.
   - [ ] First click **Keep current** (or press Enter). Nothing changes; the card and its
         preview stay.
   - [ ] Click **Replace order…** again and click **Replace**. The card closes and the
         order shows the new price.
   - [ ] **Note the statuses you see**, especially whether **PENDING_REPLACE** shows
         briefly, and whether the order keeps its broker ID or a new order appears (with
         the old one going to REPLACED).
   - [ ] If you catch it in **PENDING_REPLACE**: **Replace** is disabled ("A replace is
         already pending for this order") but **Cancel** is still enabled.
4. Turn live trading off.

### C3. Cancel it (allowed with live trading off, S-2)

1. With live trading **off**, click **Cancel** on the order.
   - [ ] A native dialog titled **"Cancel this order?"** appears, its message is the order
         line (`BUY 1 {SYM} LMT {price} DAY`), and the buttons are **Keep order**
         (default) / **Cancel order**.
   - [ ] Press Enter first. The order stays open, with no error.
   - [ ] Then click **Cancel** again and click **Cancel order**. The order leaves the Open
         tab and shows as CANCELED under **All orders**.
   - [ ] **Note** whether **PENDING_CANCEL** shows first. While it does, both **Replace**
         and **Cancel** are disabled ("A cancel is pending for this order").
   - [ ] **Cancel all (0)**, disabled.

### C4. Kill switch with two orders (SAFETY.md §8)

1. Place **one** order as in C1 (button **Submit 1 order…**, dialog **"Send 1 live
   order?"**, confirm **Send 1 order**).
   - [ ] **Open · 1**, **Cancel all (1)**.
2. Turn live trading **off**. Click **Cancel all (1)**.
   - [ ] The native dialog is titled **"Cancel 1 open order?"** (singular), with the
         order line, a blank line, "Filled shares are not reversed.", and the buttons
         **Keep orders** (default) / **Cancel all**.
   - [ ] Click **Keep orders**. The order stays open.
3. Place a **second** order (live trading on; afterwards off again), at a different far
   price. (In one batch of 2 the button reads **Submit 2 orders…**, the dialog title
   **"Send 2 live orders?"** and the confirm button **Send 2 orders**.)
   - [ ] **Open · 2**, **Cancel all (2)**.
4. With live trading **off**, click **Cancel all (2)**.
   - [ ] A native dialog titled **"Cancel all 2 open orders?"** appears, with one line per
         order, then "Filled shares are not reversed.", and the buttons **Keep orders**
         (default) / **Cancel all**. (With more than 20 open orders only the first 20 are
         listed, then "…and N more".)
   - [ ] Press Enter first. Both orders stay open.
   - [ ] Then click **Cancel all** in a new dialog. Both go to CANCELED, **Open · 0**,
         **Cancel all (0)**. The screen reader announces "Cancel requested for 2 order(s).
         Watch the order list for the final status."

### C5. Cancel an order that's already closed (optional)

This checks the status code ClearStreet returns. Do it right after C3 or C4, using the ID
of an order that is now CANCELED:

1. In the dev tools Console:
   `window.__TAURI_INTERNALS__.invoke('cancel_order', { orderId: '<broker order id>' })`.
   The gate is in Rust, so this doesn't skip anything: Rust reads the order first.
   - [ ] The call is refused **before** any dialog with "This order is no longer open
         (CANCELED). Nothing was sent." No native dialog, no `cancelling order` line in the
         terminal. (So the HTTP status of a `DELETE` on a closed order can't be seen from
         the app; leave that table row as "not reachable".)

### C6. The orders `from` filter (optional, spans two days)

The app only uses `from` on orders for `list_orders` with status `today`, which no tab uses
yet, so this is a dev tools check:

1. Day 1: place one order as in C1 but with TIF **Good till cancel**, at a far price. Leave
   it open overnight.
2. Day 2, before touching it, in the Console:
   `window.__TAURI_INTERNALS__.invoke('list_orders', { filter: { status: 'today' } })`.
   It should **not** be listed.
3. Replace its price (C2), then run the same call again.
   - [ ] **Listed now** → `from` filters on `updated_at`. **Still not listed** →
         `created_at`.
4. Cancel it (C3).

---

## Part D: visual checks against the mock

These check things agents couldn't see on screen. No real API, no real money.

```bash
pnpm mock    # terminal 1 (Prism :4010 + stateful mock :4011)
pnpm tauri dev --config '{"build":{"devUrl":"http://localhost:1440","beforeDevCommand":"pnpm dev --port 1440"}}'    # terminal 2
```

The top bar should say MOCK, with the "Mock build: no real orders, sample data." banner.
The mock accepts any key (paste any text). Reset the mock between checks with
`curl -s -X POST http://localhost:4011/__mock/reset`. More curl examples are in
`mock/README.md`.

### D1. Live toggle look (UI_SPEC §6.1)

- [ ] OFF: dark grey `--s2` background, `--line` border, hollow dot, "LIVE TRADING OFF" in
      small caps, semibold, secondary text colour.
- [ ] ON: amber-tinted background, amber border and text, filled amber dot, "LIVE TRADING
      ON" in bold.
- [ ] Keyboard: Tab reaches it, the focus ring is visible, and Space/Enter toggles it.
- [ ] Before connecting (Connect screen), the toggle can't be turned on.

### D2. Native dialogs (UI_SPEC §6.3, S-4)

For each dialog, check the title, message and button labels against UI_SPEC §6.3, and that
Enter picks the safe button. Escape works **only** in the submit dialog (safe label
"Cancel"); elsewhere Escape does nothing and there is no close button (the known S-4
limitation, accepted).

- [ ] Turn on live trading: "Keep off" / "Turn on".
- [ ] Submit: "Cancel" / "Send {n} order(s)". Check the singular and plural ("Send 1 live
      order?" vs "Send 2 live orders?"), and the account line, order lines, estimate and
      "Real money." line.
- [ ] Cancel one: "Cancel this order?", the order line, "Keep order" / "Cancel order".
- [ ] Replace: "Replace this order?", `Before: …` / `After: …`, "Keep current" /
      "Replace".
- [ ] Cancel all: "Cancel 1 open order?" with one open order, "Cancel all {n} open
      orders?" with more; the order lines, "Filled shares are not reversed.", "Keep
      orders" / "Cancel all".

### D3. Order ticket conditional fields (UI_SPEC §5.4)

- [ ] Each order type shows exactly its fields: Limit → Limit price; Stop → Stop price;
      Stop limit → both; Trailing stop → Trailing offset + PRICE/BPS; Trailing stop limit
      → those + Limit offset. Market → no price fields, and the estimate note says "…at
      the current price."
- [ ] Good till date shows the date/time picker with "Your local time; sent to ClearStreet
      in UTC."
- [ ] DMA shows a required Destination field; VWAP/TWAP show optional start/end times.
- [ ] Invalid strategy/TIF choices are disabled with a tooltip, not hidden. Extended hours
      is disabled for VWAP/TWAP/DMA.
- [ ] Side colours: Buy selected = green tint, Sell selected = red tint.
- [ ] The header reads "Batch: n of 50", and the note under the buttons reads "Preview
      never sends. Submitting opens a system confirmation dialog."
- [ ] Option symbol (`TSLA  270115C00250000`): quantity hint "Whole contracts.", and the
      symbol keeps both spaces in a monospace font.
- [ ] Short callouts (seeded instruments, account 19816, SELL more than held): the
      callouts render, and every short shows the Phase 6 block. `GME`, `NOSH`, `PROH`
      should all be blocked.

### D4. Batch preview and expiry

- [ ] Add 2–3 orders (include an unknown symbol to get a REJECTED row). The header reads
      "Batch preview · r ready, x rejected", READY rows are green and REJECTED rows red with
      `{type}: {description}`, and "Remove rejected" removes them.
- [ ] After 60 s: "Preview expired. Preview again." and the Submit button disabled.
- [ ] A submit with live off is disabled, with the tooltip.

### D5. Order lists, badges, Cancel all count

- [ ] Submit a couple of orders, then fill one partly and one fully with
      `curl -s -X POST http://localhost:4011/__mock/fill -d '{"client_order_id":"ip-…","quantity":"1"}'`
      (copy the client ID from the list).
- [ ] The tabs read "Open · n", "Fills today · n", "All orders". The arrow keys move
      between tabs.
- [ ] Badge colours: NEW/PARTIALLY_FILLED blue (accent), FILLED green, REJECTED red,
      CANCELED grey, UNKNOWN amber. The badge text keeps the `_`.
- [ ] FILLED shows `x / y`. The client ID is mono.
- [ ] The top-bar **Cancel all (n)** count matches the Open tab.
- [ ] Status changes are announced (VoiceOver, or check the live region in dev tools).

### D6. Unknown-order rows (S-12, §5 reconciliation)

```bash
curl -s -X POST http://localhost:4011/__mock/scenario -d '{"submit":"timeout"}'   # or "drop"
```

- [ ] Submit one order. With `drop`, the result is "Outcome unknown for 1 order(s)." right
      away. With `timeout` it appears after about 15 s (the app's submit timeout).
- [ ] The Open tab shows an amber **UNKNOWN · CHECKING** row reading "Submit outcome
      unknown", with the footnote "UNKNOWN means the submit timed out. The app looks the
      order up by its client ID and never resubmits on its own; if it isn't found, you
      choose whether to send it again."
- [ ] Within a few seconds the row is replaced by the real order with status NEW (the
      mock stored it).
- [ ] The terminal shows **one** POST for that submit, never a retry.
- [ ] While it is CHECKING, the row's only action is **Check now**. Clicking it shows
      "Found at ClearStreet. It now appears with the open orders." (or "Not found at
      ClearStreet yet.").
- [ ] NOT FOUND: set `{"submit":"timeout"}` again, submit one order, and within 15 s run
      `curl -s -X POST http://localhost:4011/__mock/reset` (the mock forgets the order).
      After about 60 s the row reads **UNKNOWN · NOT FOUND** and shows **Check now**,
      **Dismiss** and **Send again…**. (If it is found anyway, the reset came too late.)
- [ ] **Send again…** loads a new preview (new `ip-…` client ID) into Batch preview and
      says "A new preview with a new client ID is in Batch preview. Nothing was sent:
      submit it to send." Nothing is sent until you press **Submit 1 order…** and confirm
      the native dialog. **Dismiss** removes the row.
- [ ] Restart the app during CHECKING (quit within a few seconds of the timeout). On
      start, checking resumes and the row resolves.
- [ ] `{"submit":"risk_reject_first"}` with a 2-order batch: the first is rejected with
      `BUYING_POWER`, and the second is UNKNOWN, then found.
- [ ] Set it back: `curl -s -X POST http://localhost:4011/__mock/scenario -d '{"submit":"ok"}'`

### D7. Phase 2 follow-ups

These are on branch `p2-followups` (commit `26d49a6`). Check them once it's merged.

- [ ] **Exchange names**: the instrument page header and the dashboard "Recent fills" meta
      line show NASDAQ / NYSE / AMEX / NYSE Arca / Cboe BZX, not raw MICs. An unknown MIC
      shows as-is.
- [ ] **Borrow rate line**: the instrument page for a shortable stock shows "Easy to
      borrow · borrow rate {r}%" (or "Hard to borrow · …"). With no rate, the rate part is
      left out, not shown as "null".
- [ ] **Rail watchlist picker**: with two or more watchlists, the dashboard right rail
      shows a "Choose watchlist" select. The choice is still there after a restart, and if
      that watchlist is deleted the rail falls back to the first one.
- [ ] **Option chain quotes**: on `/options` for TSLA, quotes fill in for rows on screen.
      Scrolling loads quotes for new rows within about ¼ s of stopping, and rows far off
      screen stop updating. The underlying's quote always updates.

---

## Undocumented API behaviour to record

Fill this in from Parts B and C. Each one decides a follow-up change.

| Question | How to see it | Result |
|---|---|---|
| Does a cancel return or show **PENDING_CANCEL** before CANCELED? | C3, C4: watch the badge; the terminal/order list | |
| Does a replace show **PENDING_REPLACE**, and does it keep the same broker order ID or create a new order (old one → REPLACED)? | C2 | |
| HTTP status for **cancelling an already-closed order** (the mock uses 400) | Not reachable from the app: it refuses closed orders before sending (C5) | |
| Does a risk rejection's `details[].subject = "order:<id>"` use **our client ID** (`ip-…`) or the **broker order ID**? | B1: "rejected" with our `ip-…` ID = client ID; "Outcome unknown" = not our client ID (probably the broker ID) | |
| Does the orders **`from`** filter use `created_at` or `updated_at`? | C6 | |
| Does `POST /orders/preview` flag buying power on an unfunded account (READY with a warning, or a REJECTED entry)? | A4 step 1 | |
| What's the "too far from market" limit, if any? | C1 (if a far price was rejected) | |
| `DELETE /orders` with nothing open: 404 as in the spec? | Not normally reachable: with nothing open the app sends no `DELETE` (A8). Only if every order closed between the dialog and the send (C4) | |

## What to send back

Paste these into the chat:

- Each part's checklist with pass/fail (or "skipped" and why).
- The "Undocumented API behaviour" table.
- Any `WARN`/`ERROR` lines from the app terminal, with `request_id`s. Remove account
  numbers you don't want shared. The key is never in them.
- Anything on screen that didn't match the text above (exact wording helps).

Next, mismatches are fixed (the spec wins for shapes; where the live API differs, we follow
it and note it in `docs/SAFETY.md`), and P3-11 is done once you confirm each step.

## Findings

(Filled in after the run.)
