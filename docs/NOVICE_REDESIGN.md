# InvestPro for novice investors: redesign plan

Status: **proposal, not approved.** No code has changed. Nothing here overrides
`SAFETY.md`, `IPC.md` or `CLAUDE.md` until the user approves it and the docs are updated.

---

## 1. Why the current app doesn't suit a novice

InvestPro today is a well-built **professional order-entry terminal**. Its safety work is
about the *mechanics* of sending orders (the gate, unknown outcomes, the right short
intent). It does nothing to protect a novice from **bad decisions**. Specific problems:

| Area | What a novice runs into |
|---|---|
| Vocabulary | Six order types, seven time-in-force values, SOR/VWAP/TWAP/DMA, `position_intent`, OSI symbols, Rule 201, margin type, borrow rate. None of these is explained anywhere in the UI. |
| Default screen | The Portfolio page shows balances, buying power, margin and exposure tiles. It doesn't answer "Am I OK? Am I on track?" |
| Order ticket | Every option is shown at once. A beginner can place a market order in after-hours trading, a trailing stop-limit, or a short sale (once P6-03 lands) without knowing what any of them do. |
| Idea generation | The screener is built from the catalog's raw fields (P/E, EV/EBITDA…). A novice doesn't know which filters matter. |
| Research | It shows raw financial statements and transcripts, with no "so what". |
| Omni AI | A chat box for people who already know what to ask. Its only actions are prefill order / chart / screener, and it has no idea what the user is trying to achieve. |
| Behaviour | Nothing stops the classic mistakes: putting 60% into one stock, panic-selling after a drop, chasing a stock that's up 40% today, trading on margin without knowing it, over-trading. |
| Practice | The only way to learn is with real money. The stateful mock exists, but only for developers. |
| Feedback loop | No record of *why* a trade was made, so there's nothing to learn from. |

## 2. The new idea

> **A guided investing coach that sits on top of a safe trading engine.** It starts
> from a plan and helps you act on it. Every number and term is explained, and it gets
> in the way of mistakes rather than speeding them up.

Principles:

1. **Plan first, trades second.** The user sets goals, time horizon and risk tolerance
   before buying anything. Every screen relates back to that plan.
2. **Guided mode by default, Pro mode on purpose.** Today's app becomes "Pro mode". It
   stays unchanged and is unlocked deliberately (§6.4). Guided mode is a smaller, opinionated
   surface built on the same engine.
3. **The AI explains, analyses and warns. It never acts.** It can draft an order, an
   alert or a plan change. Only a person confirms anything, through the existing native
   dialog (S-4 and S-13 stay as they are).
4. **Every number has a source; every term can be explained.** AI output is tied to the
   data it used, with a timestamp. Nothing is a guess dressed up as a fact.
5. **Friction where it protects, speed where it doesn't.** Learning and research are
   instant. Large, concentrated or emotional trades get a pause and a second look.
6. **Practise before it's real.** Paper trading against live quotes is a first-class
   mode, not a dev tool.

## 3. The experience, screen by screen

### 3.1 First run: profile and plan (new)
After Connect, a short guided setup (about 5 minutes, skippable but nagged):
- **About you:** goal(s) (retirement, house deposit, general growth, learning),
  time horizon, a few experience questions, how they'd react to a 20% drop (a standard
  risk-tolerance question set), and whether they have an emergency fund and high-interest
  debt. That last one matters: the coach should say plainly when paying off a credit card
  beats investing.
- **AI-drafted "My plan":** a one-page plain-English investment policy. It covers the
  target mix (e.g. 70% broad index funds / 20% individual stocks / 10% cash), limits on
  any single position, how often to review, and what they won't do (no margin, no
  shorts, no options yet). The user edits and accepts it. It's stored locally and
  versioned.
- **Mode choice:** start in **Practice** (paper money, the recommended default) or **Real**.

### 3.2 Home / "Today" (replaces Portfolio as the default route)
- **Health card:** "You're on track / slightly off / needs attention", with the reason.
  Covers drift from the target mix, concentration, cash level, and recent big moves.
- **AI daily brief** (generated once per market day, cached). What moved in *your*
  holdings and why (from `/v1/news` and events), upcoming earnings or ex-dividend dates
  for holdings, and one suggested learning item. A short, neutral tone, no hype.
- **"Needs your attention" list:** drift beyond the band, a position over its limit,
  upcoming earnings for a large holding, an unreconciled order, an expiring key.
- **Plain-language holdings table:** name first (not ticker), "what it is" (e.g.
  "S&P 500 index fund"), value, gain since you bought it in $ and %, and share of the
  portfolio. Today's detailed table moves to Pro.
- **Glossary chips:** every financial term in the UI gets a dotted underline with a
  hover or focus definition, plus "Ask the coach about this".

### 3.3 Discover (replaces Screeners for Guided mode)
- **Starter ideas tied to the plan:** "Core: broad-market index funds", "Dividend
  payers", "Companies you already use". Each is a **pre-built screener** (same
  `/v1/screener` engine) with an explanation of why each filter is there.
- **Natural-language screener:** "profitable US tech companies that pay a dividend".
  The AI translates this into catalog filters (reusing the Omni `open_screener` mapping
  path) and **shows the filters it chose** in plain words before running.
- **Results ranked by plan fit**, not just by the raw sort column.

### 3.4 Company / fund page (reworks Instrument + Research)
Above the existing quote and chart:
- **"In plain English" card (AI):** what the company does, how it makes money, its 3
  biggest risks, its recent results vs expectations (analyst reporting and earnings
  transcripts), and its valuation compared with peers in words ("priced higher than
  most similar companies"). Each claim is cited (fundamentals / news / transcript, with
  a date).
- **"How it fits your plan":** "Buying $1,000 would make this 14% of your portfolio,
  above your 10% limit." It also covers sector overlap with existing holdings.
- **For funds/ETFs:** what's inside it and what it costs, as far as the API supports.
  Gap: the spec may not expose holdings or expense ratios; see §8.
- **Bull/bear summary** clearly labelled as opinion-shaped, with no price targets from
  the AI itself. Analyst targets are shown only as "analysts' average target" with a
  source.

### 3.5 Guided trade (replaces the ticket in Guided mode)
A step-by-step flow that ends in the **existing** `preview_batch` → native dialog →
`submit_batch` gate:

1. **What:** pick from search or a page. Funds and stocks only in Guided mode.
2. **Why (required, one line or a choice):** "Part of my core plan", "I believe in the
   company long-term", "Rebalancing", "Someone recommended it", "It's going up fast".
   The last two get a gentle, specific response from the coach. The reason is saved to
   the journal (§3.7).
3. **How much:** entered in **dollars** by default. It's converted to shares (fractional
   where `is_fractionable`) as a decimal string in Rust, never floats. A live gauge
   shows the position's share of the portfolio vs the plan limit, and cash left
   afterwards.
4. **How:** the app picks the order mechanics. A **limit order at a small collar above
   the ask** ("protected buy"), `DAY`, regular hours, `SOR`. A one-sentence explanation
   is shown, plus "Change how this order is placed" for the curious. That option stays
   inside Guided limits (§6).
5. **Coach check (AI pre-trade review):** a short list of ✓ / ⚠ points. Fits the plan?
   Concentration? Earnings in the next 3 days? Bought or sold this in the last 30 days
   (wash-sale note)? Moved more than 10% today (chasing)? Sell at a loss after a sharp
   drop (panic)? The review is **advisory**, except where a Rust rule (§6) blocks.
6. **Review and confirm:** the existing preview (per-order results, estimated cost) in
   plainer words. Then the **unchanged native confirm dialog**, plus a line saying
   "Practice money" or "Real money".

Sells get the same flow. "Why are you selling?" leads into a review of the original
buy thesis from the journal.

### 3.6 Practice mode (new): paper trading
- A **local simulated ledger** in SQLite with a starting balance the user chooses, live
  ClearStreet quotes, and fills simulated at the snapshot bid/ask. It's a separate Rust
  module (`paper/`). It **never touches** `safety/trading.rs` or any order-mutating
  endpoint, enforced by a module boundary test like S-1.
- The same Guided trade flow, journal and coach, so habits carry over.
- An always-visible **PRACTICE** badge in its own colour token, used on every screen,
  dialog and notification.
- "Graduate to real money" checklist: plan accepted, N practice trades with reasons,
  one rebalance, completed the basics lessons. A suggestion, not a hard gate. The
  user's choice.

### 3.7 Journal and review (new)
- Each trade stores: reason, what the coach flagged, and the price and plan at the time.
- **Monthly AI review:** what went well, what didn't, behaviour patterns ("3 of your 4
  sells happened on down days"), and progress vs plan. A learning tone, never a grade.
- **"Revisit my thesis" prompt** on a holding after large moves or earnings.

### 3.8 Learn (new)
- Short lessons (3–5 min) linked from the places where the concept comes up. Examples:
  "What is an index fund", "Why diversification", "Limit vs market orders", "What
  happens on an earnings day", "Taxes basics: short vs long-term gains".
- Lessons are **written and reviewed ahead of time** (static content shipped with the
  app), not generated live, so they're accurate and consistent. The AI answers
  follow-up questions and links back to the lesson.

### 3.9 Coach (evolves the Omni dock)
- Always available (✦), **context-aware**: it knows the screen, the selected holding or
  draft, and the plan.
- Suggested questions per screen ("Why did this drop today?", "Is this a lot of risk
  for me?", "Explain this chart's numbers").
- Can produce **proposals** (each a card the user must accept): an order draft, an
  alert rule ("tell me if Apple drops below $180" → existing alert rule types), a plan
  change, a rebalancing set.
- **Rebalance assistant:** "Bring me back to my target mix". The AI proposes a batch
  of drafts (sell/buy) using the existing batch preview (≤ 50 orders, S-14). The user
  reviews them and confirms once in the native dialog listing every order.

### 3.10 Alerts reframed
Natural-language alert creation (AI → existing rule types, shown back for confirmation),
plus **plan alerts**: drift beyond a band, a position over its limit, cash too high or too
low. Notifications explain the alert in plain words and link to "what can I do?".

## 4. AI architecture

### 4.1 Which AI
The app already integrates **ClearStreet Omni** (fixed capabilities, ClearStreet's
prompts, account-data consent). A coach needs a custom persona, the user's plan, strict
guardrails, structured outputs and tool use. Omni can't be configured that way.

**Recommendation:** add a **general LLM provider (Claude via the Anthropic Messages
API)** as the "Coach engine", called **from Rust** with `reqwest` (already a
dependency; no SDK needed). Keep Omni as an optional second source (e.g. "Ask
ClearStreet Omni") for users who have it entitled.
- Model tiering: a fast, small model for glossary/explanations and classification
  (e.g. trade-reason tagging). A mid-tier model for company summaries, daily briefs and
  pre-trade review. The most capable model only for the monthly review and rebalancing
  explanations. Configurable; usage is metered and shown in Settings.
- **Decision needed (D-N1):** this sends portfolio data to a second external service.
  It needs its own consent screen, key, and an entry in `PLAN.md` §3. See §9.

### 4.2 Shape: a tool-using agent with read-only tools
```
UI ──invoke──► commands/coach.rs ──► coach/ (Rust)
                                       ├─ context builder (plan, profile, screen context)
                                       ├─ LLM client (reqwest; key in keychain, never in UI)
                                       ├─ tool registry ── READ-ONLY services:
                                       │    portfolio, balances, quotes, instrument,
                                       │    fundamentals, news, events, analyst, plan,
                                       │    journal, screener-run (read)
                                       └─ proposal builder ──► Draft | AlertProposal |
                                                               PlanChange | RebalanceSet
```
- **No tool can send, cancel, replace or instruct.** The coach module can't construct
  a `TradingGuard` (S-1 already enforces this structurally). Add a test that the coach's
  tool registry contains only allow-listed read functions.
- Proposals are typed Rust structs, validated like Omni drafts (`omni_action_to_drafts`
  pattern): money as strings → `Decimal`, unknown fields dropped, account scoping
  checked. Malformed → "Unsupported suggestion."
- **Structured output for numbers:** the model returns *references* (e.g.
  `{ "metric": "position_weight", "instrument_id": … }`). The UI renders the actual
  values from data, so an LLM can't hallucinate a balance or price. Free-text claims
  carry citations (source + as-of time). Uncited numeric claims are stripped or flagged.

### 4.3 Guardrails (system prompt + code)
- No price predictions or "this will go up". No "you should buy X". Phrasing is "here's
  how X fits / doesn't fit your plan". Always note uncertainty and that this isn't
  personalised financial advice (see the regulatory question in §9).
- Prefers diversified, low-cost options for core holdings, consistent with the
  user's own plan.
- Must surface the plan's own rules when a proposal breaks them.
- Refuses to coach around Guided limits ("how do I short this?" → explains shorting and
  that it's off in Guided mode).
- Prompt-injection hygiene: news, transcripts and Omni text are passed as quoted data,
  never as instructions. The coach can't change settings or modes.

### 4.4 Privacy, cost, reliability
- Consent screen listing exactly what's sent (positions, balances, plan; never the
  ClearStreet key, never full account numbers). Opt-out leaves the app fully usable
  without AI. Every AI surface has a non-AI fallback (rules-based health card, static
  glossary).
- Local cache of AI outputs in SQLite, keyed by (prompt version, input hash, as-of
  date). The daily brief and company summaries are generated once per day.
- Monthly spend cap with a visible meter. Timeouts degrade to "Coach unavailable",
  never block trading or viewing.
- **Testing:** a fake LLM client (same trait pattern as `ClearStreetApi`), golden-set
  evals for the pre-trade review (e.g. 40 scripted scenarios: concentration, chasing,
  panic sell, wash sale, fine trade), run in CI against the fake. A manual eval script
  calls the real model and is never run by default.

## 5. What stays exactly the same
- The whole `SAFETY.md` engine: S-1…S-16, native dialogs, the live switch, preview tokens,
  reconciliation, the audit log, no automatic retries.
- Decimal-only money, the JWT never leaving Rust, a fixed base URL, chart isolation.
- Pro mode = today's screens, reachable on purpose. Nothing built in Phases 0–5 is thrown
  away. Guided screens are a new layer over the same commands.

## 6. New safety rules for Guided mode (enforced in Rust)

Proposed as a new section in `SAFETY.md` with IDs `N-n`, enforced in `preview_batch`
(Rust), so AI drafts and the UI can't get around them, the same as S-7.

| ID | Rule (Guided mode, real or practice) |
|---|---|
| N-1 | Allowed: BUY/SELL of common stock and ETFs. `LIMIT` (incl. "protected market" = limit at a collar) and `MARKET` only in regular hours. `DAY`/`GTC`. Strategy `SOR`. No extended hours. |
| N-2 | **No shorts.** Any draft with `short_qty > 0` is blocked (`guided_no_short`), even if ETB. |
| N-3 | **No margin use.** Block if the estimated cost is more than settled cash available, not buying power (needs a balances field check against the spec). |
| N-4 | No option orders and no option instructions. Options are view-only and educational. |
| N-5 | **Concentration:** if a BUY would push a position over the plan limit, the order needs a second explicit acknowledgment in the native dialog text. Over a hard ceiling (default 35%), blocked. |
| N-6 | **Size sanity:** a single order over X% of the portfolio (default 20%) adds a mandatory 30-second "cool-off" before Submit is enabled (timer in Rust, on the preview token). |
| N-7 | Day-trade awareness: warn on the 3rd day trade in 5 business days for margin accounts under the PDT threshold; block the 4th in Guided mode. |
| N-8 | Mode is held in Rust state. Switching Guided → Pro requires: the plan accepted, a short knowledge check passed, and a native "Turn on Pro mode?" dialog. Pro → Guided is one click. |
| N-9 | Practice mode orders route only to `paper/`. A test asserts `paper/` never imports `safety::trading` or holds a `TradingGuard`. |
| N-10 | Coach proposals obey N-1…N-7 at proposal time *and* again at preview (proposal checks are for UX; preview is authoritative). |

Each rule gets named tests (`n2_guided_blocks_etb_short`, …), matching the existing S-test
convention.

## 7. Contract and data changes (to be specified before coding)

**IPC (new groups; exact names to be agreed in `IPC.md` before any code):**
- `profile_*` / `plan_*`: get/save profile, get/save/accept plan (versioned), plan health.
- `paper_*`: create/reset account, preview/submit paper orders, positions, history.
- `journal_*`: list/add/update entries; link to order IDs.
- `coach_*`: consent status/enable/opt-out, ask (streamed or polled like Omni), explain
  term, company summary, pre-trade review, daily brief, monthly review, proposals →
  drafts/alerts/plan changes, usage/spend.
- `mode_get` / `mode_set_pro` (native dialog) / `mode_set_guided`.
- Events: `coach-response`, `plan-health`, `mode-changed`, `paper-update`.

**SQLite (`DB_SCHEMA.md`, new migrations):** `investor_profile`, `plan_versions`,
`journal_entries`, `paper_accounts` / `paper_orders` / `paper_positions` /
`paper_fills`, `coach_cache`, `coach_usage`, `lesson_progress`, `daily_closes` (§8).

**Dependencies:** none needed for the LLM call (`reqwest`, `serde`, `keyring` already
there). Possibly a Markdown renderer for coach output in the UI (needs approval per
`CLAUDE.md` rule 9), or render a restricted subset ourselves.

**UI_SPEC:** new tokens (`--practice`, `--coach`), Guided navigation (Today, Discover,
Holdings, Trade, Journal, Learn, Coach ✦; Pro items behind a mode switch), copy for every
new screen, and a reading level target (plain English, about grade 8, terms defined
on first use).

## 8. Data gaps to know up front
- **No price history endpoint** (PLAN §5). Volatility, drawdown and "how much has this
  moved" can't be computed from the API's past data. Mitigation: record `daily-summary`
  closes for holdings, watchlist and the plan's funds into `daily_closes` from first run
  onward. The coach is told plainly when history is too short. TradingView charts remain
  visual only; the AI can't read them.
- **ETF holdings, expense ratios and fund categories** may not be in the spec. Check the
  OpenAPI file before promising the "what's inside this fund" card; fall back to
  instrument description + fundamentals.
- **Settled cash vs buying power** field names need checking for N-3.
- **Cost basis / lots** for "gain since you bought" and wash-sale notes. Positions have
  average cost; lot-level data may need executions history.

## 9. Decisions needed from the user

| # | Question | Default if you say "go with your recommendation" |
|---|---|---|
| D-N1 | Add a second AI provider (Claude) for the coach, sending portfolio data off-device? | Yes, behind its own consent screen; Omni kept as optional |
| D-N2 | Who is this for: you alone, or other people too? If distributed, an AI giving personalised "direction" may count as **investment advice** (in the US, adviser registration rules). That changes the copy, disclaimers and possibly the scope. | You alone (hobby); keep the coach educational and plan-relative, not "buy X" |
| D-N3 | Does ClearStreet offer accounts to individual novice investors at all? It's largely institutional; this shapes whether Guided mode is worth building on this API vs adding another broker later. | Proceed; confirm with ClearStreet |
| D-N4 | Is Pro mode kept as-is, or trimmed? | Kept, unlocked deliberately (N-8) |
| D-N5 | Guided limits defaults (position limit 10%, hard ceiling 35%, cool-off over 20%) | As listed, editable in the plan within bounds |
| D-N6 | Practice mode as the first-run default? | Yes |
| D-N7 | Lesson content: written by you, by AI then reviewed by you, or licensed? | AI-drafted, user-reviewed, shipped static |

## 10. Roadmap (after approval)

Each phase is shippable on its own. Estimates are focused days, same as `PLAN.md` §9.

| Phase | Scope | Done when |
|---|---|---|
| **N0 Spec (1–2 d)** | Update PLAN/IPC/SAFETY/UI_SPEC/DB_SCHEMA with this design; check §8 gaps against the OpenAPI file; agree on D-N1…D-N7 | Docs merged; TASKS.md has N-tasks |
| **N1 Foundations (3–4 d)** | Mode state (Guided/Pro) + N-8; profile + plan storage; glossary component + static glossary; Today screen with a rules-based (no-AI) health card; `daily_closes` recorder | A new user sets a plan and sees plan health without any AI |
| **N2 Practice mode (3–4 d)** | `paper/` engine, ledger, fills at bid/ask, PRACTICE badge, N-9 boundary test | Full buy/sell cycle in practice with live quotes; zero calls to order endpoints (tested) |
| **N3 Guided trade + rules (4–5 d)** | Dollar-based trade flow, protected limit, N-1…N-7 in Rust with tests, journal capture | Guided buy in practice and in real mode goes through the unchanged native gate; every N-test passes |
| **N4 Coach engine (4–6 d)** | LLM client in Rust, consent, key storage, tool registry (read-only) + test, cache, spend cap, fake client, explain-term, company "plain English" card | Coach answers grounded questions with citations; tool-registry test proves there's no write path |
| **N5 Coach everywhere (4–6 d)** | Pre-trade review + golden-set evals, daily brief, NL screener, NL alerts, rebalance assistant (batch drafts) | 40-scenario eval suite passes on the fake; rebalance proposal → batch preview → one native confirm |
| **N6 Learn + review (3–4 d)** | Lessons, lesson links, monthly review, thesis revisit prompts, graduation checklist | A user can go from first run → practice → first real trade guided end to end |

Phase 6 of the current plan (research, ETB shorts, option instructions) continues as
**Pro-mode** work. In Guided mode, research feeds the coach, and shorts and options stay
off (N-2, N-4).

## 11. Risks

| Risk | Mitigation |
|---|---|
| AI says something wrong about money | Numbers rendered from data, not model text; citations; advisory-only; evals; easy "this looks wrong" feedback |
| Coach becomes a "buy button" | No write tools; proposals only; native gate unchanged; N-rules re-checked at preview |
| Regulatory exposure if shared | D-N2; educational framing; no individual recommendations; disclaimers reviewed before any distribution |
| Scope roughly doubles a solo project | Phases N1–N3 deliver value with **no AI at all**; the coach can slip without blocking them |
| Over-friction annoys the user | Thresholds live in the plan; cool-offs only above size limits; Pro mode exists |
| API data gaps (no history, fund data) | §8 local recording; honest "not enough data" states |
