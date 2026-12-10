# P7-05 accessibility audit

Task P7-05: "Accessibility pass: keyboard-only run through every screen; contrast check."

This was done by code review and tests (jsdom + Testing Library). An agent can't drive the
real window, so the checklist at the end is for you to run by hand. No dependencies were
added (no axe). Nothing about what orders send, or when, was changed: the ticket, Replace
order mode and the option instruction dialog only got focus handling.

## How it is checked

| Check | Where |
|---|---|
| WCAG AA contrast for every token pairing the components use | `src/styles/contrast.test.ts` (parses `tokens.css`; WCAG luminance maths written in the test) |
| Focus ring uses `--focus`; reduced-motion rule; no raw hex in `global.css` | `src/styles/global.test.ts` |
| Every button, link, input, tab, option, dialog and `tabindex=0` box has an accessible name | `src/test/a11y.ts` `unnamedControls()`, asserted on populated Orders, Option chain, Watchlists, Portfolio rail, Screener, Research, Alerts and Omni screens, and on the dev component gallery (`src/test/a11y.test.tsx`) |
| Icons inside controls are hidden from assistive tech | `exposedIcons()` on the component gallery |
| Shortcuts, focus trap, focus return, Esc | `src/lib/keyboard.test.ts`, `SideNav.test.tsx`, `InstrumentPage.test.tsx`, `InstructionDialog.test.tsx`, `OrderRowActions.test.tsx`, `OrdersPage.test.tsx`, `ScreenerPage.test.tsx`, `AlertsPage.test.tsx`, `SearchBox.test.tsx` |

## Contrast results

There is one theme (dark only in v1, UI_SPEC §1). The test lists the themes to check, so a
light theme only needs its selector added.

- **Text (4.5:1):** every pairing passes. `--text`, `--text-2` and `--muted` pass on every
  surface (`--bg`, `--bg-side`, `--s1`, `--s2`, `--s3`, `--row-alt`), and so do signal text,
  tinted badges, callouts and banners, the Omni bubble and card, and solid buttons. The lowest
  are white on `--accent` (primary button) at 4.76:1, `--muted` on `--s3` (selected row) at
  5.67:1 and `--muted` on `--live-soft` (fired alert row) at 5.77:1.
- **Non-text (3:1):** the focus ring (`--focus` = `--accent-text`) is at least 6.8:1 on
  every surface and tinted box. Status dots and callout icons pass.
- **Fails, not fixed:** input borders. `--line` on `--bg` is 1.50:1 and on `--s1` 1.41:1,
  below the 3:1 minimum for component edges (WCAG 1.4.11). Inputs also stand out by fill
  (`--bg` on `--s1` cards) and always have a visible label, but that fill difference is
  under 3:1 too. Fixing it would visibly change the look, so it is open question 1. The
  test keeps it on an explicit `DEFERRED` list and fails if it ever starts passing, so the
  list can't go stale.
- **Token changes:** none. UI_SPEC §1 "Colour rules" now points at the test and records the
  exception.

## Screen-by-screen

"OK" means it was reviewed and nothing needed changing.

### Shell (top bar, side nav, status bar, banners)
- Side nav: a `<nav aria-label="Primary">` of real links, active item `aria-current`. OK.
- **Missing ⌘1…⌘8 / Ctrl+1…8 (UI_SPEC §8)**: **fixed**. `useNavShortcuts` in `SideNav.tsx`
  (`aria-keyshortcuts` on the links). It doesn't fire while a modal dialog is open.
- **⌘K and ⌘J pulled focus out of an open modal dialog**: **fixed** (both check
  `modalOpen()`).
- Omni toggle: `aria-label`, `aria-expanded`, `aria-controls`. Focus moves into the dock on
  open and back to the toggle on close. OK.
- Account picker: native `<select>` with a visually hidden label. OK.
- Live trading toggle: a real button with `aria-pressed`, plus a status line for errors.
  Works. See question 2 about its label.
- Cancel all: `Button variant="danger"`. When there are no orders it is natively disabled,
  so its "No open orders" tooltip can't be reached by keyboard (question 4).
- Banners: the dismiss buttons have specific `aria-label`s. After Dismiss, focus falls to
  the page (deferred, question 7; P7-04 is changing these files).
- Status bar: decorative separators are `aria-hidden`. OK.

### Connect / Unlock / passphrase
- Real `<label for>` on every input, `aria-invalid`, errors in `role="alert"`. OK.

### Portfolio
- Tiles, history range control (`Segmented`: `role="group"` + `aria-pressed`), positions
  table (real `<table>`, `<th scope>`, hidden "Positions" caption), right rail. OK.
- The chart SVG is `role="img"` with a text summary. OK.
- Clickable position rows are focusable `<tr>` elements with Enter/Space and an `aria-label`,
  but they contain buttons ("Instruction…"). See question 6.

### Orders (ticket, batch preview, lists, Replace order mode)
- Every ticket field is in `Field` (label, hint and error wired up). Side and trailing type
  use `Segmented`. ⌘Enter previews; plain Enter does nothing. Now tested. OK.
- **A prefill from another screen (instrument B/S, chain price) left focus on the page**:
  **fixed**. Focus moves to Quantity, but only when focus had been lost. It never takes focus
  from somewhere you put it.
- **Replace order mode: focus stayed on the row and was lost on Close**: **fixed**. Focus
  moves to Quantity on open and back to that row's Replace button on close
  (`useReturnFocus`).
- Order list tabs: `tablist`/`tab`/`tabpanel` with roving tabindex, arrows, Home and End. OK.
- Row actions have specific `aria-label`s ("Cancel BUY 200 XLE…"). OK.

### Instrument page
- **Missing B / S shortcuts (UI_SPEC §8)**: **fixed**. They open the ticket as Buy / Sell,
  exactly like clicking the buttons (open only; nothing is sent). They are ignored in text
  fields, selects, comboboxes and contenteditable, with any modifier, on key repeat and while
  a modal is open. `aria-keyshortcuts="B"`/`"S"` are on the buttons.
- Research tabs: a roving-tabindex tablist. OK.

### Option chain and option instruction dialog
- Price cells are real buttons with full names ("Buy TSLA  250117C00190000 at ask 1.25").
  Expiries use `Segmented`. The strike column is `<th scope="row">`. OK.
- With many strikes, every bid and ask is a Tab stop, which makes for a long Tab path
  (question 5).
- **Instruction dialog focus trap leaked**: **fixed**. With a radio other than the first one
  checked, Shift+Tab left the dialog. The trap also ignored `select`, `textarea` and links.
  It now uses the shared `trapTab`, which treats a radio group as one stop. Focus goes to the
  checked radio on open and back to the opener on close. Esc closes it (not while sending).
  All of this is tested.

### Watchlists
- Create form in `Field`; links for the lists; table with named remove buttons. OK.

### Screeners
- **No `aria-sort` on sortable result headers**: **fixed**. `DataTable` columns take an
  optional `sort` value. Sort buttons already had descriptive names.
- **Name form (Save / Rename): no Esc, and focus was lost on close**: **fixed**. Esc cancels
  and focus returns to the Save / Rename button. The input still autofocuses on open.
- **Send to watchlist: no Esc, and focus was lost on Close**: **fixed** (Esc doesn't work
  while adding).
- Filter rows: every select and input is labelled per row ("Field (filter 1)"). OK.

### Research
- Tablist (arrows, Home, End). Transcripts are `<details>`/`<summary>` with a focusable,
  labelled scroll box. News headlines are real buttons (Rust opens the link). OK.

### Alerts
- **Form (New alert / Edit): no Esc, focus not moved in, focus lost on close**: **fixed**.
  Focus moves to "Type" on open and back to the opener on close. Esc cancels, unless the
  symbol search inside it uses Esc first to close its popover or clear its text.
- Fired-row highlight is announced through the live region. OK.

### Omni dock
- `<aside>` labelled by its heading. Esc closes it, the composer is labelled, the send icon
  button has a name, and the resize handle is a focusable `separator` with arrows, Home and
  End. OK.
- Action card Dismiss drops focus to the page (deferred, question 7).

### Settings
- Checkboxes have their own labels and `aria-describedby` hints. OK.

### Shared components (`src/components`)
- `IconButton` requires `label` (so `aria-label` is always set). `Field` wires id, hint,
  error and `aria-invalid`. `Checkbox` has its own label. `Segmented` and `DataTable` are
  covered above. Icons default to `aria-hidden`. No `outline-none` anywhere; the global
  `:focus-visible` ring uses `--focus`. OK.

### Motion (UI_SPEC §9)
- **Only the skeleton pulse and the Omni typing dots respected reduced motion; hover, press
  and dock transitions didn't**: **fixed**. With `prefers-reduced-motion: reduce`, a global
  rule in `global.css` turns all transitions and animations off.

## Open questions (default chosen)

1. **Input borders below 3:1.** Should inputs get a stronger edge, for example a new
   `--input-line` around `#5A6578` (about 3.1:1 on `--bg`) used only by `INPUT_BASE`?
   *Default: unchanged (design change).*
2. **Live trading toggle label.** It changes text ("LIVE TRADING ON/OFF") and also sets
   `aria-pressed`, so screen readers say "Live trading on, toggle button, pressed". The
   usual pattern is a fixed name ("Live trading") plus `aria-pressed`, with the visible text
   left as it is. *Default: unchanged. It is a safety control and P7-03's tour points at
   it.*
3. **"Skip to content" link** before the top bar. *Default: not added (one more Tab stop;
   the side nav is only 9 links).*
4. **Cancel all when there are no orders:** keep native `disabled`, which removes it from
   the Tab order, or switch to `aria-disabled` only, so it stays focusable with its tooltip?
   *Default: unchanged (a native disabled button can't be activated at all).*
5. **Option chain Tab path:** add grid-style arrow-key navigation between price cells?
   *Default: deferred (a larger change).*
6. **Clickable rows that contain buttons** (positions with "Instruction…"): nested
   interactive elements, and a clickable row's `aria-label` replaces the cell contents for
   some screen readers. *Default: unchanged. Enter/Space work, and the inner
   buttons stop propagation.*
7. **Focus after Dismiss** (banners, the Cancel all error, Omni action cards) falls to the
   page. *Default: deferred, to avoid conflicts with P7-04's error-copy work.*
8. **Background behind the instruction dialog is not `inert`.** Tab is trapped and
   `aria-modal` is set, but a screen reader's virtual cursor can still reach the page
   behind it. *Default: unchanged.*

## Could not verify (needs the real window)

- How the focus ring looks in WKWebView / WebView2, and screen reader output (VoiceOver,
  NVDA).
- That ⌘1…⌘8 / Ctrl+1…8 and B / S don't clash with OS or webview defaults. The app has no
  native menu accelerators, so there is no in-app conflict.
- Reduced motion with the OS setting really on.

## Manual keyboard checklist (about 10 minutes, mock build)

Run `pnpm mock` and `pnpm tauri dev`. Put the mouse away.

1. **Top bar:** Tab from the start of the window. The focus ring is visible on each stop, in
   order: account picker (if shown), search, live toggle, Cancel all (skipped when 0),
   Omni. Then the side nav, then the page.
2. **⌘K / Ctrl+K:** search takes focus. Type `AAPL`, use ↓/↑, press Enter: the instrument
   page opens. Esc closes the popover; a second Esc clears the text.
3. **⌘1…⌘8:** each opens the matching side nav item (1 Portfolio … 8 Alerts).
4. **Instrument page:** press **B**: Orders opens with the ticket set to Buy and focus in
   Quantity. Go back and press **S**: Sell. Click into any text field and type `b` / `s`:
   nothing happens.
5. **Ticket:** fill Quantity and Limit price with the keyboard only. Plain Enter does
   nothing. ⌘Enter / Ctrl+Enter runs Preview batch. Nothing is submitted from the keyboard.
6. **Replace:** Tab to an open order's Replace and press Enter: focus is in Quantity. Press
   Close: focus is back on that Replace button.
7. **Option chain:** pick an expiry with Tab plus Space/Enter. Tab to a bid/ask and press
   Enter: the ticket opens prefilled. On Portfolio, open "Instruction…" on a long option:
   focus is in the dialog. Tab and Shift+Tab can't leave it. Esc closes it and focus
   returns to "Instruction…". ⌘K and ⌘1 do nothing while it is open.
8. **Screeners:** Save screener, then Esc: focus returns to "Save screener". Run, then
   "Send to watchlist…", then Esc: focus returns to that button. Sorted headers announce
   their sort order (VoiceOver: "sorted descending").
9. **Alerts:** New alert: focus is on Type. Esc closes it and focus returns to New alert.
10. **Omni:** ⌘J opens the dock with focus in the composer. Esc closes it and focus returns
    to the ✦ button. Focus the resize handle and press ←/→: the width changes.
11. **Tabs:** on Research and on the Orders lists, ←/→/Home/End move between tabs.
12. **Reduced motion:** turn on "Reduce motion" in the OS. Hover effects, skeleton pulses
    and dock opening no longer animate.
