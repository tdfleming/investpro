// Typed wrappers for every Tauri command (docs/IPC.md). Components never call invoke()
// directly; they import from here.
import { invoke as tauriInvoke, type InvokeArgs } from "@tauri-apps/api/core";
import { toAppError } from "./errors";
import type { PollerKind } from "./events";
import type {
  Account,
  AccountBalances,
  AlertRule,
  AlertRuleInput,
  CancelAllResult,
  EconomicEvent,
  EconomicEventsParams,
  EntitlementAgreement,
  ExecutionPage,
  Exposure,
  HistoryRange,
  MarketDataSnapshot,
  Instrument,
  InstrumentCore,
  InstructionList,
  InstructionRequest,
  InstructionResult,
  MarketHoursDetail,
  OmniActionResult,
  OmniEntitlementStatus,
  OmniMessage,
  OmniSendResult,
  OmniThread,
  ShownAgreement,
  OptionChain,
  OptionPositions,
  Order,
  OrderDraft,
  OrderListFilter,
  OrderPage,
  PortfolioHistorySegment,
  Position,
  PreviewResult,
  ReplaceChanges,
  ReplacePreview,
  SessionState,
  Settings,
  SettingsPatch,
  SubmitResult,
  UnknownOrderCheck,
  ValidationResult,
  WatchlistDetail,
  WatchlistEntry,
  CreateScreenerRequest,
  PatchScreenerRequest,
  ScreenerCatalog,
  ScreenerEntry,
  ScreenerPage,
  ScreenerSearchRequest,
  NewsItem,
  NewsParams,
  Research,
  ResearchKind,
  ResearchPage,
  BroadFund,
  GlossaryTerm,
  Graduation,
  Lesson,
  LessonMarkDoneResult,
  LessonSummary,
  MonthlyReviewResult,
  GuidedOrderPlan,
  GuidedOrderRequest,
  InstrumentFit,
} from "./types";
import type { ModeState, Money, ProCheckQuestions, ProCheckResult } from "./types";
import type {
  CurrentPlans,
  InvestorProfile,
  InvestorProfileInput,
  PlanHealth,
  PlanInput,
  PlanVersion,
  PlanVersionSummary,
} from "./types";
import type {
  CoachAnswer,
  CoachAskRequest,
  CoachAskStarted,
  CoachConsent,
  CoachProposalOf,
  CoachScreenContext,
  CoachSettings,
  CoachSettingsPatch,
  CoachStatus,
  CoachUsage,
  DailyBriefResult,
  PretradeReview,
  ProposalDrafts,
} from "./types";
import type {
  JournalEntry,
  JournalFilter,
  JournalNewNote,
  JournalPage,
  JournalPatch,
} from "./types";
import type {
  PaperAccount,
  PaperFillsPage,
  PaperOrder,
  PaperOrderFilter,
  PaperPosition,
  PaperSubmitResult,
} from "./types";

/**
 * `invoke` whose rejection is always a displayable AppError (src/lib/errors.ts), so no
 * caller ever shows a raw rejection.
 */
function invoke<T>(cmd: string, ...args: [InvokeArgs?]): Promise<T> {
  return Promise.resolve(tauriInvoke<T>(cmd, ...args)).catch((e: unknown) => {
    throw toAppError(e);
  });
}

export type BuildInfo = {
  version: string;
  build: "mock" | "prod";
  /** ClearStreet host this build talks to, e.g. "localhost:4011". */
  host: string;
};

// commands/app.rs
export const getBuildInfo = () => invoke<BuildInfo>("get_build_info");
export const getSettings = () => invoke<Settings>("get_settings");
export const updateSettings = (patch: SettingsPatch) =>
  invoke<Settings>("update_settings", { patch });
/** Opens (or retargets) the isolated chart window. Options open their underlying. */
export const openChartWindow = (symbol: string, exchange: string, interval?: string) =>
  invoke<void>("open_chart_window", { symbol, exchange, interval });
/** Opens the app's logs folder in the file manager. Rust picks the folder (P8-03). */
export const openLogsFolder = () => invoke<void>("open_logs_folder");
/** One poller's intervals in ms, from the constants Rust polls with (P8-03). */
export type PollInterval = {
  poller: PollerKind;
  openMs: number;
  closedMs: number;
  /** Faster pace while there is something to follow (open orders, an Omni answer). */
  busyMs?: number;
  /** Omni: the busy pace backs off up to this. */
  busyMaxMs?: number;
};
export const getPollIntervals = () => invoke<PollInterval[]>("get_poll_intervals");

// commands/live.rs
export const getLiveTrading = () => invoke<boolean>("get_live_trading");
/**
 * `true` makes Rust raise the native "Turn on live trading?" dialog; rejects with
 * `cancelled_by_user` if the safe button is pressed. `false` turns it off, no dialog.
 * The UI shows the value from the `live-trading-changed` event, not from this result.
 */
export const setLiveTrading = (on: boolean) => invoke<boolean>("set_live_trading", { on });

// commands/orders.rs (the gate: nothing here can send an order without a native dialog;
// the UI never passes orders to submit, only a token)
/** Read-only: one page of the selected account's orders. */
export const listOrders = (filter: OrderListFilter) => invoke<OrderPage>("list_orders", { filter });
/** Field rules + short analysis + planned legs for one draft. Never rejects for bad input. */
export const validateOrder = (draft: OrderDraft) =>
  invoke<ValidationResult>("validate_order", { draft });
/**
 * Fresh positions/orders, full validation, split, client IDs, ClearStreet preview. Sends
 * nothing. Rejects with `validation` (details keyed "<draftId>.<field>", or the 50-order
 * limit) or `blocked` (short not allowed). Any earlier token stops working.
 * `guidedPlanId` (Guided real money only, the plan's exact draft) links the batch to its
 * `GuidedOrderPlan` so Rust writes the journal entry at submit.
 */
export const previewBatch = (drafts: OrderDraft[], guidedPlanId?: string) =>
  invoke<PreviewResult>("preview_batch", { drafts, guidedPlanId });
/**
 * Rust checks live trading and the token, raises the native "Send n live orders?" dialog,
 * then sends exactly the previewed orders once. Rejects with `blocked` (live off, preview
 * expired/used) or `cancelled_by_user` (safe button; the token stays valid until expiry).
 * The UI cannot pass orders here, only the token.
 */
export const submitBatch = (token: string) => invoke<SubmitResult>("submit_batch", { token });
/**
 * Reads the order, validates the changes against its type and stores the exact replace
 * under a one-time token. Sends nothing. Rejects with `validation` (details keyed by the
 * `changes` field names) or `blocked` (order closed or already pending).
 */
export const previewReplace = (orderId: string, changes: ReplaceChanges) =>
  invoke<ReplacePreview>("preview_replace", { orderId, changes });
/**
 * Rust checks live trading and the token, raises the native "Replace this order?" dialog,
 * then sends the stored replace once. Rejects with `blocked`, `cancelled_by_user`, `api`
 * (ClearStreet's message) or `outcome_unknown` (never retried).
 */
export const submitReplace = (token: string) => invoke<Order>("submit_replace", { token });
/**
 * Rust raises the native "Cancel this order?" dialog, then sends one cancel. Allowed with
 * live trading off. Never retried.
 */
export const cancelOrder = (orderId: string) => invoke<void>("cancel_order", { orderId });
/**
 * Kill switch: Rust raises the native "Cancel all n open orders?" dialog, then sends one
 * cancel-all. Allowed with live trading off. `requested: 0` when nothing was open.
 */
export const cancelAllOrders = () => invoke<CancelAllResult>("cancel_all_orders");
/** Looks the order up by client ID now (GET only); updates its local state. */
export const checkUnknownOrder = (clientOrderId: string) =>
  invoke<UnknownOrderCheck>("check_unknown_order", { clientOrderId });
/** Only after a check returned `found:false`; otherwise rejects with `blocked`. */
export const dismissUnknownOrder = (clientOrderId: string) =>
  invoke<void>("dismiss_unknown_order", { clientOrderId });
/**
 * "Send again…": after one more lookup still finds nothing, returns a NEW preview (new
 * client ID) from the stored order. Sends nothing; submit it with submitBatch as usual.
 */
export const resubmitUnknownOrder = (clientOrderId: string) =>
  invoke<PreviewResult>("resubmit_unknown_order", { clientOrderId });

// commands/session.rs
export const getSessionState = () => invoke<SessionState>("get_session_state");
export const connectAccount = (key: string) => invoke<SessionState>("connect_account", { key });
export const setKeyFilePassphrase = (passphrase: string) =>
  invoke<SessionState>("set_key_file_passphrase", { passphrase });
export const unlockKeyFile = (passphrase: string) =>
  invoke<SessionState>("unlock_key_file", { passphrase });
export const forgetKey = () => invoke<SessionState>("forget_key");
export const selectAccount = (accountId: number) =>
  invoke<SessionState>("select_account", { accountId });

// commands/accounts.rs
export const listAccounts = () => invoke<Account[]>("list_accounts");
export const getBalances = () => invoke<AccountBalances>("get_balances");
export const getPositions = () => invoke<Position[]>("get_positions");
/** Exposure of positions already loaded (no API call; the maths is Decimal in Rust). */
export const computeExposure = (positions: Position[]) =>
  invoke<Exposure>("compute_exposure", { positions });
export const getPortfolioHistory = (range: HistoryRange) =>
  invoke<PortfolioHistorySegment[]>("get_portfolio_history", { range });
export const getExecutions = (pageToken?: string) =>
  invoke<ExecutionPage>("get_executions", { pageToken });

// commands/market.rs
export const getMarketStatus = () => invoke<MarketHoursDetail>("get_market_status");
/** US economic calendar, sorted by time: today and the next 7 days (New York) by default. */
export const getEconomicEvents = (params?: EconomicEventsParams) =>
  invoke<EconomicEvent[]>("get_economic_events", params ? { params } : undefined);
export const getSnapshots = (instrumentIds: string[]) =>
  invoke<MarketDataSnapshot[]>("get_snapshots", { instrumentIds });
/** No API call: tells the quote poller what `owner` has on screen. `[]` removes it. */
export const setQuoteSubscriptions = (owner: string, instrumentIds: string[]) =>
  invoke<void>("set_quote_subscriptions", { owner, instrumentIds });
export const searchInstruments = (q: string) =>
  invoke<InstrumentCore[]>("search_instruments", { q });
export const getInstrument = (instrumentId: string) =>
  invoke<Instrument>("get_instrument", { instrumentId });
/** Borrow rate as a percent string ("0.30" means 0.30%), or null when none is cached. */
export const getBorrowRate = (instrumentId: string) =>
  invoke<string | null>("get_borrow_rate", { instrumentId });
/** Distinct contract expiries (YYYY-MM-DD, ascending) for an underlying instrument. */
export const getOptionExpiries = (underlyingId: string) =>
  invoke<string[]>("get_option_expiries", { underlyingId });
/** Contracts + snapshots for one underlying and expiry. */
export const getOptionChain = (underlyingId: string, expiry: string) =>
  invoke<OptionChain>("get_option_chain", { underlyingId, expiry });

// commands/watchlists.rs
export const listWatchlists = () => invoke<WatchlistEntry[]>("list_watchlists");
export const getWatchlist = (id: string) => invoke<WatchlistDetail>("get_watchlist", { id });
export const createWatchlist = (name: string) =>
  invoke<WatchlistEntry>("create_watchlist", { name });
/** Rust raises a native confirm first; the safe button rejects with `cancelled_by_user`. */
export const deleteWatchlist = (id: string) => invoke<void>("delete_watchlist", { id });
/** `instrumentIdOrSymbol` is sent exactly as given (OSI symbols keep their spaces). */
export const addWatchlistItem = (watchlistId: string, instrumentIdOrSymbol: string) =>
  invoke<void>("add_watchlist_item", { watchlistId, instrumentIdOrSymbol });
export const removeWatchlistItem = (watchlistId: string, itemId: string) =>
  invoke<void>("remove_watchlist_item", { watchlistId, itemId });

// commands/screeners.rs (read-only searches and saved-screener CRUD; nothing touches orders)
/** The field catalog; Rust caches it for 24 h. */
export const getScreenerCatalog = () => invoke<ScreenerCatalog>("get_screener_catalog");
/**
 * One page of results. Rust checks the request against the catalog first and rejects with
 * `validation` (details keyed `filters.<i>`, `sorts.<i>`, `columns.<i>`, `pageSize`).
 */
export const runScreener = (req: ScreenerSearchRequest) =>
  invoke<ScreenerPage>("run_screener", { req });
export const listSavedScreeners = () => invoke<ScreenerEntry[]>("list_saved_screeners");
export const saveScreener = (req: CreateScreenerRequest) =>
  invoke<ScreenerEntry>("save_screener", { req });
export const updateSavedScreener = (id: string, req: PatchScreenerRequest) =>
  invoke<ScreenerEntry>("update_saved_screener", { id, req });
/** Rust raises a native confirm first; the safe button rejects with `cancelled_by_user`. */
export const deleteSavedScreener = (id: string) => invoke<void>("delete_saved_screener", { id });

// commands/omni.rs (nothing here sends, cancels or changes an order: SAFETY.md S-13).
// `accountId` is the account the UI believes is selected; Rust refuses (validation)
// before any API call when it isn't.
/** Whether Omni may read the selected account's data (`omni.account_data`). */
export const omniEntitlementStatus = () => invoke<OmniEntitlementStatus>("omni_entitlement_status");
export const omniAgreements = () => invoke<EntitlementAgreement[]>("omni_agreements");
/**
 * Only after the user pressed "Enable" on the consent screen, with exactly the agreements
 * shown. Rust refuses (validation) if any of them changed since.
 */
export const omniEnable = (accountId: number, agreements: ShownAgreement[]) =>
  invoke<void>("omni_enable", { accountId, agreements });
export const omniOptOut = () => invoke<void>("omni_opt_out");
export const omniListThreads = () => invoke<OmniThread[]>("omni_list_threads");
export const omniGetMessages = (threadId: string) =>
  invoke<OmniMessage[]>("omni_get_messages", { threadId });
/** No `threadId` starts a new thread. Rust starts the Omni poller (`omni-response`). */
export const omniSend = (accountId: number, text: string, threadId?: string) =>
  invoke<OmniSendResult>("omni_send", { accountId, threadId, text });
export const omniCancel = (responseId: string) => invoke<void>("omni_cancel", { responseId });
export const omniFeedback = (messageId: string, rating: "up" | "down", comment?: string) =>
  invoke<void>("omni_feedback", { messageId, rating, comment });
/**
 * Converts a stored PREFILL_ORDER into drafts (`source: 'omni'`) for the ticket batch, or
 * returns the order ids for a MODIFY / CANCEL. Sends nothing.
 */
export const omniActionToDrafts = (accountId: number, responseId: string, actionId: string) =>
  invoke<OmniActionResult>("omni_action_to_drafts", { accountId, responseId, actionId });

// commands/alerts.rs (alerts only notify: nothing here touches an order)
export const listAlerts = () => invoke<AlertRule[]>("list_alerts");
/** Creates (no `id`) or edits a rule. Rejects with `validation` (details keyed by field). */
export const saveAlert = (rule: AlertRuleInput) => invoke<AlertRule>("save_alert", { rule });
export const deleteAlert = (id: string) => invoke<void>("delete_alert", { id });

// commands/research.rs (read-only research and news; nothing here touches an order)
/**
 * One research view for an instrument UUID (symbols are refused with `validation`).
 * `pageToken` (from `data.nextPageToken`) only for statements and transcripts.
 */
export const getResearch = <K extends ResearchKind>(
  instrumentId: string,
  kind: K,
  pageToken?: string,
) => invoke<Extract<Research, { kind: K }>>("get_research", { instrumentId, kind, pageToken });
/** One page of news (20 items), optionally for some instrument UUIDs. */
export const getNews = (params: NewsParams) =>
  invoke<ResearchPage<NewsItem>>("get_news", { params });
/**
 * Rust opens the link in the system browser. Only http(s) links a recent `getNews`
 * returned are accepted (else `blocked`); the webview can't open URLs itself.
 */
export const openNewsLink = (url: string) => invoke<void>("open_news_link", { url });

// commands/instructions.rs (option exercise instructions; SAFETY.md §5)
/** ClearStreet's instructions plus local REJECTED / UNKNOWN rows. Read-only. */
export const listOptionInstructions = () => invoke<InstructionList>("list_option_instructions");
/** Held option positions + ITM / near flags for expiries within 7 days. Read-only (P8-02). */
export const getOptionPositions = () => invoke<OptionPositions>("get_option_positions");
/**
 * Rust checks live trading and the held position, raises the native confirm and sends one
 * instruction (never retried). The safe button rejects with `cancelled_by_user`.
 */
export const submitOptionInstruction = (req: InstructionRequest) =>
  invoke<InstructionResult>("submit_option_instruction", { req });

// commands/history.rs (N1-06; local daily closes, no API call)
export type DailyCloseRow = {
  /** New York trading date, YYYY-MM-DD. */
  date: string;
  /** Decimal string; never parse to a number. */
  close: string;
  source: "last_trade" | "previous_close";
};
/** Recorded closes for the last `days` New York calendar days (1–400, default 30), oldest first. */
export const getDailyCloses = (instrumentId: string, days?: number) =>
  invoke<DailyCloseRow[]>("get_daily_closes", { instrumentId, days });

// commands/updates.rs (P7-01; prod build only, mock/dev builds reject with `blocked`)
export type UpdateCheck = {
  available: boolean;
  currentVersion: string;
  /** Offered version, only when `available`. */
  version?: string;
  /** Release notes (plain text; never render as HTML). */
  notes?: string;
  /** Publish date, RFC 3339. */
  date?: string;
};
/** Checks GitHub Releases for a newer version. Never installs anything. */
export const checkForUpdate = () => invoke<UpdateCheck>("check_for_update");
/**
 * Installs the version the last check offered: Rust refuses while an order change is being
 * sent, raises the native confirm (safe button → `cancelled_by_user`), turns live trading
 * off, installs and restarts the app.
 */
export const installUpdate = (version: string) => invoke<void>("install_update", { version });
/**
 * The newer version the last check (the quiet launch check, P8-04, or `checkForUpdate`)
 * offered, or null. No network call; always null in mock builds.
 */
export const getAvailableUpdate = () => invoke<UpdateCheck | null>("get_available_update");

// commands/learn.rs (N1: glossary; static, shipped with the app, no API call)
export const learnGlossary = () => invoke<GlossaryTerm[]>("learn_glossary");
// commands/learn.rs (N6: lessons and the graduation checklist; local only, no API call)
export const learnLessons = () => invoke<LessonSummary[]>("learn_lessons");
export const learnLesson = (id: string) => invoke<Lesson>("learn_lesson", { id });
export const learnMarkDone = (id: string, quizAnswers?: Record<string, string>) =>
  invoke<LessonMarkDoneResult>("learn_mark_done", { id, quizAnswers });
export const learnGraduation = () => invoke<Graduation>("learn_graduation");

// commands/guided.rs (N1-05 broad funds, N3-03 order plan). Read-only.
/** The shipped broad-fund list; Rust resolves instrument ids once per run (null = unknown). */
export const guidedBroadFunds = () => invoke<BroadFund[]>("guided_broad_funds");
/**
 * Guided mode only (else `blocked`). Rust converts dollars to a quantity and the protected
 * limit (SAFETY.md §9.2) and computes the pre-trade facts from fresh data. Sends nothing
 * and previews nothing; the plan is kept in Rust for 10 minutes by `planId`.
 */
export const guidedPlanOrder = (req: GuidedOrderRequest) =>
  invoke<GuidedOrderPlan>("guided_plan_order", { req });
/** Guided mode only. Read-only, no AI: how an example purchase would fit the plan. */
export const guidedInstrumentFit = (instrumentId: string) =>
  invoke<InstrumentFit>("guided_instrument_fit", { instrumentId });
// commands/mode.rs (N1-03; SAFETY.md §9.1, N-8)
/** Current Guided/Pro mode and Practice/Real money. */
export const modeGet = () => invoke<ModeState>("mode_get");
/**
 * Rust checks the plan is accepted and the Pro check passed (else `blocked` with the N-8
 * message), then raises the native "Turn on Pro mode?" dialog (safe → `cancelled_by_user`).
 * Every change turns live trading off and drops preview tokens; `mode-changed` follows.
 */
export const modeSetPro = () => invoke<ModeState>("mode_set_pro");
/** Back to Guided mode: no dialog; money returns to the last Guided money. */
export const modeSetGuided = () => invoke<ModeState>("mode_set_guided");
/**
 * Guided only (Pro → `blocked`). "real" raises the native "Use real money?" dialog
 * (safe → `cancelled_by_user`); "practice" needs none.
 */
export const modeSetMoney = (money: Money) => invoke<ModeState>("mode_set_money", { money });
/** The static Pro mode check questions (no answers). */
export const modeProCheckQuestions = () => invoke<ProCheckQuestions>("mode_pro_check_questions");
/** Grades the answers (question id → option id); a pass is stored in Rust. */
export const modeProCheckSubmit = (answers: Record<string, string>) =>
  invoke<ProCheckResult>("mode_pro_check_submit", { answers });

// commands/profile.rs (N1-04). Local only; never touches an order.
/** The saved "About you" profile, or null. */
export const profileGet = () => invoke<InvestorProfile | null>("profile_get");
/** Validates in Rust (`validation`, `details` keyed by field) and computes `riskScore`. */
export const profileSave = (profile: InvestorProfileInput) =>
  invoke<InvestorProfile>("profile_save", { profile });

// commands/plan.rs (N1-04). Plans never move money (no dialog).
export const planGet = () => invoke<CurrentPlans>("plan_get");
/** Newest first. */
export const planListVersions = () => invoke<PlanVersionSummary[]>("plan_list_versions");
/** Rules-based starter plan; `blocked` "Answer the About you questions first." without a profile. */
export const planTemplate = () => invoke<PlanInput>("plan_template");
/** Replaces the current draft. Bounds checked in Rust (`details` keys like `limits.hardCeilingPct`). */
export const planSaveDraft = (plan: PlanInput) => invoke<PlanVersion>("plan_save_draft", { plan });
/**
 * Draft → accepted; the previous accepted → superseded. Rust emits `plan-health` after.
 * `createdAt` is the draft's `createdAt` as shown: a draft saved again since is `blocked`
 * "Your draft changed. Review it and accept again."
 */
export const planAccept = (version: number, createdAt: string) =>
  invoke<PlanVersion>("plan_accept", { version, createdAt });
/** Rules-based plan health (no AI) for the current money. */
export const planHealth = () => invoke<PlanHealth>("plan_health");

// commands/paper.rs (N2-02; SAFETY.md §9.1, N-9). Practice money only: every paper command
// is `blocked` while the money is real. Nothing here reaches a ClearStreet trading endpoint.
/** The practice account, or null before one is created. */
export const paperGetAccount = () => invoke<PaperAccount | null>("paper_get_account");
/** Whole dollars, 1,000–1,000,000 (`validation`, `details.startingCash`). Fails if one exists. */
export const paperCreateAccount = (startingCash: string) =>
  invoke<PaperAccount>("paper_create_account", { startingCash });
/**
 * Raises the native "Reset practice account?" dialog (safe → `cancelled_by_user`), then
 * clears paper orders, fills and holdings; `paper-update` follows.
 */
export const paperResetAccount = (startingCash: string) =>
  invoke<PaperAccount>("paper_reset_account", { startingCash });
export const paperGetPositions = () => invoke<PaperPosition[]>("paper_get_positions");
/** Newest first, 200 max. No `status` means all. */
export const paperListOrders = (filter: PaperOrderFilter) =>
  invoke<PaperOrder[]>("paper_list_orders", { filter });
/** 50 per page, newest first. */
export const paperListFills = (pageToken?: string) =>
  invoke<PaperFillsPage>("paper_list_fills", { pageToken });
/**
 * Local preview against the practice account (no ClearStreet preview call). The token is a
 * paper token: 60 s, single use, never accepted by `submit_batch` (and vice versa).
 */
export const paperPreview = (drafts: OrderDraft[], guidedPlanId?: string) =>
  invoke<PreviewResult>("paper_preview", { drafts, guidedPlanId });
/**
 * N-5 acknowledgment dialog if needed, N-6 cool-off, then the native "Practice order"
 * dialog (no live trading needed). Safe button → `cancelled_by_user`, token kept.
 */
export const paperSubmit = (token: string) => invoke<PaperSubmitResult>("paper_submit", { token });
/** No dialog (no money). Only open orders. */
export const paperCancelOrder = (orderId: string) =>
  invoke<void>("paper_cancel_order", { orderId });

// --- Novice redesign: journal (IPC.md `commands/journal.rs`, N3-04) ---

/** 50 per page, newest first. */
export const journalList = (filter: JournalFilter = {}) =>
  invoke<JournalPage>("journal_list", { filter });
/** A free note (kind `note`). Trade entries are written by Rust at submit, never here. */
export const journalAdd = (entry: JournalNewNote) => invoke<JournalEntry>("journal_add", { entry });
/** Only `note` / `outcomeNote`; reason, facts, prices and links can't change. */
export const journalUpdate = (id: string, patch: JournalPatch) =>
  invoke<JournalEntry>("journal_update", { id, patch });

// --- Novice redesign: coach (IPC.md `commands/coach.rs`, N4-02) ---

/** No network. */
export const coachStatus = () => invoke<CoachStatus>("coach_status");
export const coachConsentText = () => invoke<CoachConsent>("coach_consent_text");
/** `version` is the one shown to the user; an older one is refused. */
export const coachConsentAccept = (version: number) =>
  invoke<CoachStatus>("coach_consent_accept", { version });
/** Stops running coach requests at once. */
export const coachOptOut = () => invoke<CoachStatus>("coach_opt_out");
/**
 * Checks the key with Anthropic, then saves it; needs consent first. `passphrase` only for
 * the Linux key file (the same one as for the ClearStreet key).
 */
export const coachSetKey = (key: string, passphrase?: string) =>
  invoke<CoachStatus>("coach_set_key", { key, passphrase });
/** Raises the native "Remove the coach key?" dialog (safe → `cancelled_by_user`). */
export const coachForgetKey = () => invoke<CoachStatus>("coach_forget_key");
export const coachGetSettings = () => invoke<CoachSettings>("coach_get_settings");
export const coachUpdateSettings = (patch: CoachSettingsPatch) =>
  invoke<CoachSettings>("coach_update_settings", { patch });
/** `month` is "YYYY-MM"; the current one when left out. */
export const coachUsage = (month?: string) => invoke<CoachUsage>("coach_usage", { month });

// --- Novice redesign: coach answers (N4-04/N4-05) ---

/** Starts an answer; it arrives in `coach-response` events with the same `requestId`. */
export const coachAsk = (req: CoachAskRequest) => invoke<CoachAskStarted>("coach_ask", { req });
/** Stops an answer. What was already used still counts toward the monthly limit. */
export const coachCancel = (requestId: string) => invoke<void>("coach_cancel", { requestId });
export const coachExplainTerm = (termId: string, context?: CoachScreenContext) =>
  invoke<CoachAnswer>("coach_explain_term", { termId, context });
export const coachCompanySummary = (instrumentId: string, refresh?: boolean) =>
  invoke<CoachAnswer>("coach_company_summary", { instrumentId, refresh });
/** Facts always; the coach's note only when it is on and answers. Never rejects for a coach problem. */
export const coachPretradeReview = (guidedPlanId: string) =>
  invoke<PretradeReview>("coach_pretrade_review", { guidedPlanId });
/** Today's stored brief, or a `requestId` whose answer arrives in `coach-response` events. */
export const coachDailyBrief = (refresh?: boolean) =>
  invoke<DailyBriefResult>("coach_daily_brief", { refresh });
/** Turns words into filters. Runs no search. */
export const coachNlScreener = (text: string) =>
  invoke<CoachProposalOf<"screener">>("coach_nl_screener", { text });
/** Turns words into an alert rule. Saves nothing. */
export const coachNlAlert = (text: string) =>
  invoke<CoachProposalOf<"alert">>("coach_nl_alert", { text });
export const coachRebalance = () => invoke<CoachProposalOf<"rebalance">>("coach_rebalance");
/** The template plan when the coach is off (`plan.source` says which). Saves nothing. */
export const coachPlanDraft = () => invoke<CoachProposalOf<"plan_change">>("coach_plan_draft");
/** Drafts for `previewBatch` / `paperPreview`; pass `proposalId` there as the plan id. */
export const coachProposalToDrafts = (proposalId: string) =>
  invoke<ProposalDrafts>("coach_proposal_to_drafts", { proposalId });
/** `month` = "YYYY-MM", a finished month. A stored review, or a stream in `coach-response`. */
export const coachMonthlyReview = (month: string, refresh?: boolean) =>
  invoke<MonthlyReviewResult>("coach_monthly_review", { month, refresh });
export const coachThesisRevisit = (instrumentId: string) =>
  invoke<CoachAnswer>("coach_thesis_revisit", { instrumentId });
/** Stored on this computer only. */
export const coachFeedback = (answerId: string, rating: "up" | "down", comment?: string) =>
  invoke<void>("coach_feedback", { answerId, rating, comment });
