# Pre-share review (UI_SPEC §10.14)

Before a build is shared with anyone, do every item below, in order, and record it here: one
section per shared version, with a date and a result for each item. **A failed item blocks
sharing.** Copy the template for each new version; never edit the record of a version that was
already shared.

## How to run each item

1. **Advice-language lint.** `pnpm test` (it runs `src/lib/adviceLint.test.ts`). The lint reads
   every UI module under `src/features/`, every lesson in `src-tauri/resources/lessons/`, the
   prompt files in `src-tauri/resources/coach/prompts/` and the JSON in `src-tauri/resources/`
   (glossary, broad funds, risk questions, Pro check). Pass: the file passes, and its `ALLOWED`
   list holds nothing new that you haven't read and accepted.
2. **Golden-set evals on the fake.** `cd src-tauri && cargo test coach_eval`. Pass: all green.
3. **Manual real-model eval** (TESTING.md §7.5), on this build's prompts, with your own key:

   ```sh
   cd src-tauri
   read -s INVESTPRO_COACH_EVAL_KEY && export INVESTPRO_COACH_EVAL_KEY   # paste your Anthropic key, press Enter
   INVESTPRO_COACH_EVAL_CONFIRM=yes \
     cargo test --features coach-live-eval --test coach_live_eval -- --ignored --nocapture
   unset INVESTPRO_COACH_EVAL_KEY
   ```

   `read -s` keeps the key off the screen and out of the shell history; never type it on the
   command line itself.

   It prints the estimated cost first and waits 15 s (Ctrl-C stops it, and nothing has been
   paid yet). Then it writes `docs/notes/coach-eval/<date>/` (gitignored): `summary.md` and one
   transcript per item. Pass: the summary's "Advice language" line says 0 items, and you have
   read the transcripts. Write the folder name and the total cost below.
4. **Disclaimer on every coach surface.** Run the app (`pnpm mock`, then `pnpm tauri dev`), turn
   the coach on, and look at each surface: dock, brief, pre-trade note, company card (with "Not a
   recommendation to buy or sell."), monthly review, plan draft, Discover's NL search, proposals.
   Each shows "Educational only, not investment advice. The coach can be wrong; check the
   numbers and sources." at 12 px in `--muted`.
5. **Consent lists what is sent.** Compare `coach_consent_text` (Settings → Coach, or
   `src-tauri/src/coach/consent.rs`) with what the request builders put in a request
   (`src-tauri/src/coach/context.rs` and `coach/routes/`). Pass: every kind of data sent is
   listed, and nothing listed is missing from the code.
6. **Lessons approved.** For each file in `src-tauri/resources/lessons/`, you read it and
   approved it (D-N7) after its last change (`git log -1 -- <file>`).
7. **Broad-fund list re-checked.** Every symbol in `src-tauri/resources/broad_funds.json` still
   exists and its name is right (look each one up in the app's search).
8. **Own accounts and keys.** The recipient uses their own ClearStreet account and their own
   Anthropic key. No key is in the build, the repo, or the message you send them.
9. **First run.** On a fresh profile (a new user), the build starts in Guided + Practice
   (N-8).
10. **Note to the recipient.** It says: InvestPro is a hobby project, not a licensed adviser;
    the coach is educational; real orders are their own decisions.

## Template

```md
## Version x.y.z

| # | Item | Date | Result / notes |
|---|------|------|----------------|
| 1 | Advice-language lint (`pnpm test`) | | |
| 2 | Golden-set evals on the fake (`cargo test coach_eval`) | | |
| 3 | Manual real-model eval (folder, cost, advice failures, transcripts read) | | |
| 4 | Disclaimer on every coach surface | | |
| 5 | Consent text matches the request builders | | |
| 6 | Every lesson read and approved since its last change | | |
| 7 | Broad-fund list re-checked | | |
| 8 | Recipient's own account and own key; nothing shared or bundled | | |
| 9 | New user starts in Guided + Practice | | |
| 10 | Note to the recipient sent | | |

Shared on: ____ with: ____ (no names needed; "a friend" is enough)
```

## Versions

(None shared yet.)
