# Phase 1 real API check (task P1-06)

You run this by hand with your own ClearStreet key. It is **read-only**: Phase 1 has no
code that can submit, cancel or change orders. Never run it in CI.

Goal: confirm the dashboard shows your real account and keeps refreshing, and catch any
place where the real API's responses don't match `docs/clearstreet-openapi.yaml` (and
so may not match our Rust models).

There are two passes:

- **Pass A** runs the app through a Prism proxy, which logs every mismatch with the spec.
- **Pass B** runs the real `prod` build.

## Before you start

- Check out the branch with P1-01…P1-05 and run `pnpm install`.
- `docs/clearstreet-openapi.yaml` must be present (it's gitignored, so it should already
  be on disk).
- Have your API key (JWT) ready. Paste it only into the app's Connect screen, never into a
  terminal, file or chat.
- Both builds store the key in the same keychain entry (`com.investpro.app` /
  `clearstreet-api-key`). Once you paste it, it stays saved until you disconnect.

## Pass A: contract check through Prism

The `mock` build always talks to `http://localhost:4011`, and that address can't be
changed (CLAUDE.md rule 7). So instead of starting the local mock on 4011, we start a
Prism **proxy** there that forwards to production and checks each response against the
spec. No code or config changes are needed.

1. Make sure nothing else is using port 4011 or 4010 (stop `pnpm mock` if it's running).
2. Terminal 1: start the proxy and keep a log:
   ```bash
   pnpm exec prism proxy docs/clearstreet-openapi.yaml https://api.clearstreet.com \
     -p 4011 2>&1 | tee /tmp/investpro-prism.log
   ```
   (No `--errors`: Prism then **logs** mismatches but still passes the real response
   through, so the app keeps working and we see every mismatch, not just the first.)
3. Terminal 2: `pnpm tauri dev` (the mock build). The top bar will still say MOCK. That's
   expected; the data will be real.
4. Paste your key on the Connect screen.
5. Use the app read-only for about 2 minutes:
   - Dashboard: tiles, positions table, right rail.
   - History chart: switch through every range (1D, 1W, 1M, YTD).
   - If you have more than one account, switch accounts in the top bar.
   - Watch the market status pill and the status bar's "last updated".
6. Stop both terminals, then extract the problems:
   ```bash
   grep -iE "violation|error|warn" /tmp/investpro-prism.log > /tmp/investpro-prism-issues.txt
   ```
7. Also look at the app's terminal (terminal 2) for any `tracing` warnings or errors
   (e.g. "couldn't decode", "unexpected field", `request_id=`). Copy those lines. They
   never contain the key: the `Authorization` header is redacted.

## Pass B: the real prod build

1. Terminal: `pnpm tauri dev --features prod`. The top bar should **not** say MOCK.
2. The key saved in Pass A should be picked up automatically. If you see the Connect
   screen, paste it again.
3. Check each of these and note pass/fail:
   - [ ] The account picker / top bar shows your real account (and is hidden if you have
         only one).
   - [ ] The balance tiles match what ClearStreet shows for the account.
   - [ ] The positions table matches your real positions (symbols, quantities, P/L
         signs). Option symbols keep their spaces.
   - [ ] Values refresh on their own: about every 10 s with the market open, about every
         5 min with it closed (status bar "last updated").
   - [ ] The market status pill matches the real market state.
   - [ ] The history chart loads for each range.
   - [ ] No error banner or error state appears.
4. Optional: remove the key from the keychain when you're done. The app has no
   Disconnect button on macOS yet (it comes with the Settings screen), so on macOS run
   `security delete-generic-password -s com.investpro.app -a clearstreet-api-key`, or
   delete the `com.investpro.app` item in Keychain Access. If you keep it, a later mock
   run of `pnpm tauri dev` will send the saved real key to the local mock. That's
   harmless (the mock is local and ignores auth), but you may prefer to remove it.

## What to send back

Paste these into the chat:

- `/tmp/investpro-prism-issues.txt` (or "empty"). Remove any account numbers you don't
  want shared. Prism doesn't log headers, so the key won't be in it.
- Any warning/error lines from the app terminals.
- The Pass B checklist results.

Next, mismatches are recorded below, the models in `src-tauri/src/clearstreet/models/`
are fixed (spec wins for shapes; where the live API disagrees with the spec, we follow
the live API and note it), and P1-06 is done once you confirm the dashboard shows your
real account and refreshes.

## Findings

Run on 2026-12-05 (Saturday, market closed) against a new, unfunded account with no
trades.

**Pass A (Prism proxy):** every call returned 200 from production, and Prism logged no
spec violations. Covered: `GET /v1/accounts`, `/balances`, `/positions`, `/executions`,
`/portfolio-history` (all four ranges: 1D, 1W, 1M, YTD) and
`/v1/calendars/market-hours`. The app logged no decode errors or warnings.

**Pass B (prod build):** connected to `api.clearstreet.com`, and the user confirmed the
account number is correct. The app logged no errors or warnings.

**No model changes needed.**

**Not yet covered**, because the account has no money, positions or fills:

- How real non-empty `positions` and `executions` items decode (including OSI symbols).
- Non-zero balance fields.
- History values.
- Seeing the open-market 10 s refresh.

Re-run Pass A once the account is funded and has a position. That's a 2-minute check,
and the Phase 3 manual testing will exercise it anyway.

| Endpoint | Field | Spec says | Live API returns | Fix |
|---|---|---|---|---|
| (none found) | | | | |
