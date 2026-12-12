// Shared IPC types. Mirrors src-tauri/src (docs/IPC.md § Shared types).
// Money and quantity values are always strings in TypeScript (CLAUDE.md rule 3).

/** Every command rejects with this shape (docs/IPC.md § Errors). */
export type AppErrorKind =
  | "unauthorized"
  | "forbidden"
  | "validation"
  | "api"
  | "rate_limited"
  | "network"
  | "server"
  | "blocked"
  | "cancelled_by_user"
  | "outcome_unknown"
  | "not_connected"
  | "internal";

export type AppError = {
  kind: AppErrorKind;
  /** User-facing sentence, no jargon. */
  message: string;
  /** ClearStreet metadata.request_id, when there was a response. */
  requestId?: string;
  /** ClearStreet's HTTP status, when a response caused the error (e.g. 409 conflict). */
  httpStatus?: number;
  /** e.g. { limitPrice: "Required for limit orders." } */
  details?: Record<string, string>;
};

// The helpers live in errors.ts (the one error-to-text mapping); re-exported here so
// existing imports keep working.
export { isAppError, toAppError } from "./errors";

/** Payload of get_session_state and the session-changed event (docs/IPC.md). */
export type SessionState =
  | { state: "no_key" }
  | { state: "locked" } // Linux encrypted key file awaiting passphrase
  | { state: "needs_passphrase" } // Linux: valid key pasted, choose a passphrase to save it
  | {
      state: "connected";
      host: string;
      build: "mock" | "prod";
      accountIds: number[];
      selectedAccountId: number;
      keyExpiresAt?: string;
    }
  | { state: "expired" }; // got 401

export type OrderType =
  "MARKET" | "LIMIT" | "STOP" | "STOP_LIMIT" | "TRAILING_STOP" | "TRAILING_STOP_LIMIT";

export type Tif =
  | "DAY"
  | "GOOD_TILL_CANCEL"
  | "IMMEDIATE_OR_CANCEL"
  | "FILL_OR_KILL"
  | "GOOD_TILL_DATE"
  | "AT_OPEN"
  | "AT_CLOSE";

export type Side = "BUY" | "SELL";
export type Strategy = "SOR" | "VWAP" | "TWAP" | "DMA";
export type PositionIntent = "OPEN" | "CLOSE";
export type TrailingOffsetType = "PRICE" | "BPS";

/** What the ticket builds (IPC.md `OrderDraft`; Rust `orders::OrderDraft`). */
export type OrderDraft = {
  /** UI-generated uuid, for matching results to rows. */
  draftId: string;
  /** Ticker or OSI symbol, exact (never trimmed). */
  symbol: string;
  instrumentId?: string;
  side: Side;
  quantity: string;
  orderType: OrderType;
  limitPrice?: string;
  stopPrice?: string;
  trailingOffset?: string;
  trailingOffsetType?: TrailingOffsetType;
  limitOffset?: string;
  timeInForce: Tif;
  /** ISO UTC, only for GOOD_TILL_DATE. */
  expiresAt?: string;
  strategy: Strategy;
  /** Required when strategy is DMA. */
  dmaDestination?: string;
  strategyStartAt?: string;
  strategyEndAt?: string;
  extendedHours: boolean;
  source: "ticket" | "omni";
};

/** Why a short is refused (IPC.md `ShortAnalysis.blockReason`). */
export type ShortBlockReason =
  | "hard_to_borrow"
  | "not_shortable"
  | "short_prohibited"
  | "cash_account"
  | "unknown_shortability"
  /** SHORTS_ENABLED = false (it was until Phase 6). */
  | "shorts_disabled"
  /** An option SELL beyond what is held long (writing): never allowed. */
  | "option_writing";

/**
 * IPC.md `ShortAnalysis` (stock SELL drafts, and option SELLs that would write).
 * Quantities are decimal strings.
 */
export type ShortAnalysis = {
  heldLong: string;
  /** Open SELL quantity, including earlier drafts in the same batch. */
  openSellQty: string;
  /** Quantity this draft would open short ("0" if none). */
  shortQty: string;
  /** Quantity that closes the long. */
  closeQty: string;
  allowed: boolean;
  blockReason?: ShortBlockReason;
  /** Always present; null = unknown (SAFETY.md S-7 treats it as not shortable). */
  shortableAttribute: ShortableAttribute | null;
  /** Snapshot short_sale_restricted (Rule 201). null = unknown. */
  rule201: boolean | null;
  /** Percent string from /locates/rates. */
  borrowRate?: string;
};

/** One API order Rust will actually send, after splitting (IPC.md `PlannedOrder`). */
export type PlannedOrder = {
  draftId: string;
  /** "ip-<uuidv7>", sent as `id`. From validate_order it is not reserved; preview assigns new ones. */
  clientOrderId: string;
  side: Side;
  quantity: string;
  positionIntent: PositionIntent;
  /** "SELL 40 XLE LMT 89.40 DAY · CLOSE" (OSI symbols keep their spaces). */
  summary: string;
};

/** Result of `validate_order` (IPC.md `ValidationResult`). Never an error for bad input. */
export type ValidationResult = {
  ok: boolean;
  /** Keys are OrderDraft field names. */
  fieldErrors: Record<string, string>;
  /** 1 or 2 entries when ok. */
  planned: PlannedOrder[];
  /** null for BUY or when the symbol/quantity didn't resolve. */
  short: ShortAnalysis | null;
};

/** One non-blocking warning from the risk engine (`preview.errors[]`). */
export type PreviewWarning = { type: string; description: string };

/** One row of a preview (IPC.md `PreviewEntry`). */
export type PreviewEntry =
  | {
      clientOrderId: string;
      draftId: string;
      ok: true;
      summary: string;
      netAmount: string;
      grossAmount: string;
      buyingPowerAfter: string;
      buyingPowerChange: string;
      equityAfter: string;
      /** Non-blocking warnings from the risk engine. */
      errors: PreviewWarning[];
    }
  | {
      clientOrderId: string;
      draftId: string;
      ok: false;
      summary: string;
      errorType: string;
      errorMessage: string;
    };

/** Result of `preview_batch` / `resubmit_unknown_order` (IPC.md `PreviewResult`). */
export type PreviewResult = {
  /** One-time; expires at expiresAt, on a newer preview, or on an account/session change. */
  token: string;
  /** ISO, now + 60 s. */
  expiresAt: string;
  entries: PreviewEntry[];
  readyCount: number;
  rejectedCount: number;
  /** Guided mode only (N-rules; always present for `paper_preview`). */
  guided?: GuidedPreviewInfo;
};

/** IPC.md `GuidedPreviewInfo`: what the N-rules decided for a previewed batch. */
export type GuidedPreviewInfo = {
  /** N-6, RFC 3339 (Rust clock): `submit_batch` / `paper_submit` refuse before this. */
  coolOffUntil?: string;
  /** N-5: submit raises "Go above your plan's limit?" before the submit dialog. */
  acknowledge?: {
    symbol: string;
    /** Decimal string, one decimal at most ("22.5"). */
    weightAfterPct: string;
    limitPct: string;
    kind: "company" | "core";
  };
  warnings: "day_trade_third"[];
};

/** Result of `submit_batch` (IPC.md `SubmitResult`). */
export type SubmitResult = {
  /** `status` is the API value as returned (may be one the UI doesn't know). */
  accepted: { clientOrderId: string; orderId: string; status: string }[];
  rejected: { clientOrderId: string; errorType: string; message: string }[];
  /** Outcome unknown (timeout, dropped connection): reconciliation running. */
  unknown: { clientOrderId: string }[];
  requestId?: string;
};

/**
 * API order status. Unknown values arrive as "OTHER" (Rust `#[serde(other)]`). "UNKNOWN"
 * is local only: `list_orders` rows for a submit whose outcome is unknown (never from the API).
 */
export type OrderStatus =
  | "PENDING_NEW"
  | "QUEUED"
  | "PENDING_TRIGGER"
  | "NEW"
  | "PARTIALLY_FILLED"
  | "FILLED"
  | "CANCELED"
  | "REJECTED"
  | "EXPIRED"
  | "PENDING_CANCEL"
  | "PENDING_REPLACE"
  | "REPLACED"
  | "DONE_FOR_DAY"
  | "STOPPED"
  | "SUSPENDED"
  | "CALCULATED"
  | "UNKNOWN"
  | "OTHER";

/** `changes` argument of `preview_replace` (IPC.md). Decimal strings; omitted = unchanged. */
export type ReplaceChanges = {
  quantity?: string;
  limitPrice?: string;
  stopPrice?: string;
  trailingOffset?: string;
  trailingOffsetType?: TrailingOffsetType;
  limitOffset?: string;
};

/** Result of `preview_replace` (IPC.md): one-time token plus the dialog's before/after lines. */
export type ReplacePreview = {
  token: string;
  expiresAt: string;
  before: string;
  after: string;
};

/** Result of `cancel_all_orders` (IPC.md). */
export type CancelAllResult = { requested: number };

/** Result of `check_unknown_order`. `order` is passed through exactly as ClearStreet sent it. */
export type UnknownOrderCheck = { found: boolean; order?: Order };

export type Settings = {
  density: "compact" | "comfortable";
  defaultOrderType: OrderType;
  defaultTif: Tif;
  notificationsAlerts: boolean;
  notificationsExpiry: boolean;
  trayMode: boolean;
  omniDockWidth: number;
  selectedAccountId?: number;
  /** Watchlist shown in the dashboard right rail; first watchlist when absent or deleted. */
  railWatchlistId?: string;
  /** First-run safety tour finished or skipped (UI_SPEC §6.4). Gates nothing. */
  safetyTourSeen: boolean;
};

export type SettingsPatch = Partial<Settings>;

/** Client-side alert rules (IPC.md `commands/alerts.rs`, DB_SCHEMA.md `alert_rules`). */
export type AlertKind =
  "price_above" | "price_below" | "pct_move" | "position_pnl_above" | "position_pnl_below";
export type AlertRepeat = "once" | "every_time";

export type AlertRule = {
  id: string;
  /** Absent for a portfolio-level P&L rule. */
  instrumentId?: string;
  /** Exact symbol (OSI symbols keep their spaces). */
  symbol?: string;
  kind: AlertKind;
  /** Decimal string: price, percent ("5" = 5 %) or money. */
  value: string;
  repeat: AlertRepeat;
  enabled: boolean;
  lastFiredAt?: string;
  /** The observed value that fired it. */
  lastValue?: string;
  createdAt: string;
  updatedAt: string;
  /** ClearStreet currently refuses quotes for this rule's instrument: it can't fire. */
  quoteUnavailable?: boolean;
};

/** `save_alert` input: no `id` creates a rule; an `id` edits that rule. */
export type AlertRuleInput = {
  id?: string;
  instrumentId?: string;
  symbol?: string;
  kind: AlertKind;
  value: string;
  repeat: AlertRepeat;
  /** Omitted: a new rule is on; an edit keeps the rule's current state (IPC.md). */
  enabled?: boolean;
};

/** IPC.md `alert-fired`. */
export type AlertFiredEvent = { alertId: string; message: string; at: string };

export type MarginType =
  | "OTHER"
  | "NONE"
  | "PORTFOLIO_MARGIN"
  | "RISK_BASED_HAIRCUT_BROKER_DEALER"
  | "REG_T"
  | "RISK_BASED_HAIRCUT_MARKET_MAKER"
  | "CIRO"
  | "FUTURES_NLV"
  | "FUTURES_TOT_EQ"
  | "UNKNOWN";

/** Mirrors Rust `AccountBalances` (snake_case from ClearStreet API). */
export type AccountBalances = {
  account_id: number;
  buying_power: string;
  currency: string;
  current_session: "intraday" | "overnight" | "other";
  daily_change: string;
  daily_pnl: string;
  daily_realized_pnl: string;
  daily_unrealized_pnl: string;
  equity: string;
  long_market_value: string;
  margin_type: MarginType;
  multiplier?: string | null;
  open_order_adjustment: string;
  settled_cash: string;
  short_market_value?: string | null;
  trade_cash: string;
  unrealized_pnl: string;
  unsettled_credits: string;
  unsettled_debits: string;
  withdrawable_cash: string;
  sod: {
    asof?: string | null;
    buying_power: string;
    equity: string;
    long_market_value: string;
    short_market_value: string;
    maintenance_margin_excess?: string | null;
    maintenance_margin_requirement?: string | null;
    trade_cash?: string | null;
  };
  margin_details?: {
    initial_margin_excess: string;
    initial_margin_requirement: string;
    maintenance_margin_excess: string;
    maintenance_margin_requirement: string;
    overnight_margin_excess: string;
    overnight_margin_requirement: string;
    usage?: { total: string; used: string } | null;
  } | null;
};

export type SecurityType = "COMMON_STOCK" | "INDEX" | "OPTION" | "CASH" | "OTHER";

/** Mirrors Rust `Account` (GET /v1/accounts). */
export type Account = {
  id: number;
  account_holder_entity_id: number;
  account_holder_entity_kind: "NATURAL_PERSON" | "LEGAL_ENTITY" | "OTHER";
  full_name: string;
  short_name: string;
  open_date: string;
  close_date?: string | null;
  options_level: number;
  status: "ACTIVE" | "INACTIVE" | "CLOSED" | "OTHER";
  subtype: "CASH" | "MARGIN" | "OTHER";
  type: "CUSTOMER" | "OTHER";
};

/** Mirrors Rust `Position` (GET …/positions). `symbol` may be an OSI symbol: keep it exact. */
export type Position = {
  account_id: number;
  instrument_id: string;
  instrument_type: SecurityType;
  symbol: string;
  position_type: "LONG" | "SHORT" | "OTHER";
  quantity: string;
  available_quantity: string;
  market_value: string;
  avg_price?: string | null;
  closing_price?: string | null;
  closing_price_date?: string | null;
  cost_basis?: string | null;
  daily_realized_pnl?: string | null;
  daily_unrealized_pnl?: string | null;
  daily_unrealized_pnl_pct?: string | null;
  instrument_price?: string | null;
  unrealized_pnl?: string | null;
  unrealized_pnl_pct?: string | null;
  underlying_instrument_id?: string | null;
  underlying_instrument_type?: SecurityType | null;
};

/** Mirrors Rust `PortfolioHistorySegment` (GET …/portfolio-history). */
export type PortfolioHistorySegment = {
  date: string;
  sod_equity: string;
  eod_equity: string;
  realized_pnl: string;
  unrealized_pnl: string;
  day_pnl?: string | null;
  net_pnl?: string | null;
  position_pnl?: string | null;
  bought_notional?: string | null;
  sold_notional?: string | null;
};

export type HistoryRange = "1D" | "1W" | "1M" | "YTD";

/** Mirrors Rust `Execution` (GET …/executions): one fill. */
export type Execution = {
  id: string;
  order_id: string;
  symbol?: string | null;
  instrument_id?: string | null;
  side: "BUY" | "SELL" | "OTHER";
  quantity: string;
  price?: string | null;
  transaction_time: string;
  venue?: string | null;
  underlying_instrument_id?: string | null;
  underlying_instrument_type?: SecurityType | null;
};

export type ExecutionPage = { items: Execution[]; nextPageToken?: string };

/**
 * Result of `compute_exposure` (IPC.md, P8-06): decimal strings computed in Rust. `short` is
 * a positive amount; `net` = long − short (negative when net short).
 */
export type Exposure = { long: string; short: string; gross: string; net: string };

export type MarketSessionType = "overnight" | "pre_market" | "regular" | "after_hours" | "other";

export type SessionSchedule = {
  open: string;
  close: string;
  time_until_open?: string | null;
  time_until_close?: string | null;
};

export type TradingSessions = {
  overnight?: SessionSchedule | null;
  pre_market?: SessionSchedule | null;
  regular?: SessionSchedule | null;
  after_hours?: SessionSchedule | null;
  maintenance?: SessionSchedule | null;
};

/** Mirrors Rust `MarketHoursDetail` (GET /v1/calendars/market-hours). */
export type MarketHoursDetail = {
  market: "us_equities" | "us_options" | "other";
  market_name: string;
  date: string;
  timezone: string;
  current_time: string;
  status: {
    is_open: boolean;
    day_type: "TRADING_DAY" | "EARLY_CLOSE" | "HOLIDAY" | "WEEKEND" | "OTHER";
    current_session?: MarketSessionType | null;
  };
  today_sessions: TradingSessions;
  next_sessions: TradingSessions;
};

export type EconomicEventImpact = "NONE" | "LOW" | "MEDIUM" | "HIGH" | "OTHER";

/**
 * API `EconomicEvent` (GET /v1/calendars/economic-events, P8-01), passed through unchanged.
 * The figures are display-only provider text (e.g. "0.30", "215"): show them as given with
 * `unit`, never parse them. `null` = no data.
 */
export type EconomicEvent = {
  timestamp: string;
  name: string;
  country: string;
  currency: string | null;
  impact: EconomicEventImpact | null;
  unit: string | null;
  actual: string | null;
  estimate: string | null;
  previous: string | null;
  change: string | null;
  change_percentage: string | null;
};

/** `get_economic_events` params: days after today (New York) to include, 1–30, default 7. */
export type EconomicEventsParams = { days?: number };

/** Mirrors Rust `MarketDataSnapshot` (GET /v1/market-data/snapshot). Prices are strings. */
export type MarketDataSnapshot = {
  instrument_id: string;
  symbol: string;
  name?: string | null;
  session: {
    ohlv_applicable: boolean;
    ohlv_date?: string | null;
    open?: string | null;
    high?: string | null;
    low?: string | null;
    previous_close?: string | null;
    previous_close_unadjusted?: string | null;
    change?: string | null;
    /** Already a percent ("0.9707" = 0.97 %), not a ratio. */
    change_percent?: string | null;
    cumulative_volume?: number | null;
  };
  last_quote?: {
    bid?: string | null;
    bid_size?: number | null;
    bid_timestamp?: string | null;
    bid_venue?: string | null;
    ask?: string | null;
    ask_size?: number | null;
    ask_timestamp?: string | null;
    ask_venue?: string | null;
    midpoint?: string | null;
  } | null;
  last_trade?: {
    price: string;
    size: number;
    timestamp?: string | null;
    venue?: string | null;
  } | null;
  cumulative_volume?: number | null;
  indicative_price?: string | null;
  open_interest?: number | null;
  greeks?: {
    theo_price: string;
    iv: string;
    delta: string;
    gamma: string;
    theta: string;
    vega: string;
    rho: string;
    timestamp: string;
  } | null;
  /** Rule 201. `null` is "unknown", never "clear to short" (SAFETY.md §3). */
  short_sale_restricted: boolean | null;
};

export type ShortableAttribute = "EASY_TO_BORROW" | "HARD_TO_BORROW" | "NOT_SHORTABLE" | "OTHER";

export type TickRule = { start_price: string; end_price?: string | null; tick_size: string };

/**
 * Mirrors Rust `Instrument` (GET /v1/instruments/{id}); search results (`InstrumentCore`)
 * use the same shape. `symbol` may be an OSI symbol: keep it exact (never trim).
 */
export type Instrument = {
  id: string;
  symbol: string;
  name?: string | null;
  instrument_type?: SecurityType | null;
  /** Listing venue (MIC), e.g. "XNAS". */
  venue: string;
  country_of_issue: string;
  currency: string;
  is_tradable: boolean;
  is_fractionable: boolean;
  is_marginable: boolean;
  is_liquidation_only: boolean;
  is_new_issue: boolean;
  is_ptp: boolean;
  is_threshold_security: boolean;
  is_short_prohibited: boolean;
  easy_to_borrow: boolean;
  /** null = unknown; SAFETY.md S-7 treats it as not shortable. */
  shortable_attribute?: ShortableAttribute | null;
  not_shortable_reasons?: string[] | null;
  long_margin_rate?: string | null;
  short_margin_rate?: string | null;
  previous_close?: string | null;
  cax_adjusted_previous_close?: string | null;
  adv?: string | null;
  notional_adv?: string | null;
  tick_rules: TickRule[];
  options_expiry_dates?: string[] | null;
  options_contract_expiry_dates?:
    { date: string; has_settles_on_close: boolean; has_settles_on_open: boolean }[] | null;
};

/** Search result row (IPC.md `InstrumentCore`). */
export type InstrumentCore = Instrument;

/** Mirrors Rust `OptionsContract` (GET /v1/instruments/options/contracts). */
export type OptionsContract = {
  id: string;
  /** Padded OSI symbol, e.g. "TSLA  270115C00250000". Never trim (CLAUDE.md rule 6). */
  symbol: string;
  currency: string;
  exchange: string;
  /** YYYY-MM-DD */
  expiry: string;
  contract_type: "CALL" | "PUT" | "OTHER";
  strike_price: string;
  multiplier: string;
  exercise_style: "AMERICAN" | "EUROPEAN" | "OTHER";
  listing_type: "STANDARD" | "FLEX" | "OTC" | "OTHER";
  is_liquidation_only: boolean;
  is_marginable: boolean;
  is_tradable: boolean;
  is_settle_on_open?: boolean | null;
  last_trade_cutoff?: string | null;
  open_interest?: number | null;
  tick_rules?: { start_price: string; end_price?: string | null; tick_size: string }[] | null;
  underlying_instrument_id?: string | null;
  underlying_instrument_type?: SecurityType | null;
};

/** Return value of `get_option_chain`. Contracts are sorted by strike, calls first. */
export type OptionChain = {
  contracts: OptionsContract[];
  snapshots: MarketDataSnapshot[];
};

/** Mirrors Rust `WatchlistEntry` (GET /v1/watchlists), passed through unchanged. */
export type WatchlistEntry = {
  id: string;
  name: string;
  created_at: string;
};

/** One row of a watchlist. `instrument` is null when ClearStreet has no detail for it. */
export type WatchlistItemEntry = {
  id: string;
  added_at: string;
  added_price?: string | null;
  instrument?: Instrument | null;
};

/** Mirrors Rust `WatchlistDetail` (GET /v1/watchlists/{id}). */
export type WatchlistDetail = WatchlistEntry & { items: WatchlistItemEntry[] };

/** Spec `OrderStrategy` as returned on an order: an object tagged by `type`. */
export type OrderStrategyObject =
  | { type: "SOR" }
  | { type: "VWAP" | "TWAP"; start_at?: string; end_at?: string }
  | { type: "DMA"; destination: string }
  | { type: "OTHER" };

/**
 * Mirrors Rust `Order` (GET …/orders), passed through unchanged. Unknown enum values
 * arrive as "OTHER". Money and quantities are strings.
 */
export type Order = {
  id: string;
  client_order_id: string;
  account_id: number;
  /** Ticker or OSI symbol, exact (OSI keeps its spaces). */
  symbol?: string | null;
  instrument_id?: string | null;
  instrument_type?: SecurityType | null;
  side: Side | "OTHER";
  status: OrderStatus;
  order_type: OrderType | "OTHER";
  time_in_force: Tif | "OTHER";
  quantity: string;
  filled_quantity: string;
  leaves_quantity: string;
  average_fill_price?: string | null;
  limit_price?: string | null;
  stop_price?: string | null;
  limit_offset?: string | null;
  trailing_offset?: string | null;
  trailing_offset_type?: TrailingOffsetType | "OTHER" | null;
  trailing_limit_px?: string | null;
  trailing_stop_px?: string | null;
  trailing_watermark_px?: string | null;
  trailing_watermark_ts?: string | null;
  strategy?: OrderStrategyObject | null;
  extended_hours?: boolean | null;
  expires_at?: string | null;
  releases_at?: string | null;
  details: string[];
  venue: string;
  created_at: string;
  updated_at: string;
  underlying_instrument_id?: string | null;
  underlying_instrument_type?: SecurityType | null;
};

/** `filter` argument of `list_orders` (IPC.md). */
export type OrderListFilter = { status?: "open" | "today" | "all"; pageToken?: string };

/** Return type of `list_orders` (IPC.md). */
export type OrderPage = { items: Order[]; nextPageToken?: string };

/** One entry of `order-update.unknown` (IPC.md): a submit whose outcome is unknown. */
export type UnknownOrderStatus = {
  clientOrderId: string;
  state: "checking" | "found" | "not_found";
};

/** Payload of the `order-update` event (IPC.md). */
export type OrderUpdate = {
  at: string;
  accountId: number;
  open: Order[];
  recentExecutions: Execution[];
  unknown: UnknownOrderStatus[];
};

// ---- Omni AI (IPC.md `commands/omni.rs`, `omni-response`) ----
// API objects passed through unchanged keep the API's snake_case. Shapes follow the spec
// (`Thread`, `Message`, `ResponseContentPart`, `StructuredAction`) and Rust
// `clearstreet::models::omni`. Prices and quantities stay strings.

/** Result of `omni_entitlement_status` (code `omni.account_data`, selected account). */
export type OmniEntitlementStatus = { enabled: boolean };

/** Spec `EntitlementAgreementResource`. `document_content` is plain text. */
export type EntitlementAgreement = {
  agreement_id: string;
  /** e.g. "omni_account_data_access"; sent back to `omni_enable`. */
  agreement_key: string;
  version: number;
  title: string;
  document_content: string;
  document_sha256: string;
  entitlement_codes: string[];
};

/** `omni_enable` argument: one agreement exactly as the consent screen showed it. */
export type ShownAgreement = {
  agreementKey: string;
  agreementId: string;
  documentSha256: string;
};

/** Spec `Thread`. */
export type OmniThread = {
  id: string;
  title: string;
  created_at: string;
  updated_at: string;
};

/** Spec `ResponseStatus`. Unknown values arrive as "other" (Rust `#[serde(other)]`). */
export type OmniResponseStatus =
  "queued" | "running" | "succeeded" | "failed" | "canceled" | "steered" | "merged" | "other";

/** Spec `ErrorStatus`. `code == "execution_interrupted"` means "send again". */
export type OmniError = { code: string; message: string; details?: unknown };

/** One order of a PREFILL_ORDER NEW action (spec `NewOrderRequest` + `item_id`). */
export type PrefillNewOrder = {
  symbol?: string | null;
  instrument_id?: string | null;
  side: Side | "OTHER";
  quantity: string;
  order_type: OrderType | "OTHER";
  time_in_force: Tif | "OTHER";
  limit_price?: string | null;
  stop_price?: string | null;
  trailing_offset?: string | null;
  trailing_offset_type?: TrailingOffsetType | "OTHER" | null;
  limit_offset?: string | null;
  extended_hours?: boolean | null;
  item_id?: string | null;
};

/** One order of a PREFILL_ORDER MODIFY action (spec `ReplaceOrderRequest` + ids). */
export type PrefillModifyOrder = {
  account_id?: number | null;
  order_id: string;
  quantity?: string | null;
  limit_price?: string | null;
  stop_price?: string | null;
  trailing_offset?: string | null;
  trailing_offset_type?: TrailingOffsetType | "OTHER" | null;
  limit_offset?: string | null;
  item_id?: string | null;
};

/** One order of a PREFILL_ORDER CANCEL action. */
export type PrefillCancelOrder = {
  account_id: number;
  order_id: string;
  item_id?: string | null;
};

/** Spec `PrefillOrderAction`, tagged by `action_type`. All three only fill in forms (S-13). */
export type PrefillOrderAction =
  | { action_type: "NEW"; orders: PrefillNewOrder[] }
  | { action_type: "MODIFY"; orders: PrefillModifyOrder[] }
  | { action_type: "CANCEL"; orders: PrefillCancelOrder[] };

/** Spec `OpenChartAction`. `timeframe` is a range ("1D", "1M", "1Y", …). */
export type OpenChartAction = {
  symbol: string;
  timeframe?: string | null;
  item_id?: string | null;
  extras?: unknown;
};

/** Spec `OpenEntitlementConsentAction`. */
export type OpenEntitlementConsentAction = {
  account_ids: number[];
  agreement_key: string;
  entitlement_codes: string[];
  reason: string;
  item_id?: string | null;
};

/** Spec `StructuredAction`: an object keyed by the action name. */
export type OmniStructuredAction =
  | { prefill_order: PrefillOrderAction }
  | { open_chart: OpenChartAction }
  | { open_screener: Record<string, unknown> }
  | { open_entitlement_consent: OpenEntitlementConsentAction };

/** Spec `StructuredActionPart` (without the `type` tag). */
export type StructuredActionPart = {
  action_id: string;
  action: OmniStructuredAction;
  clicked: boolean;
  clicked_item_ids?: string[];
  item_id?: string | null;
};

/**
 * Spec `ResponseContentPart`, tagged by `type`. Chart, suggested-action and custom
 * payloads are not rendered yet; any other type is ignored.
 */
export type ResponseContentPart =
  | { type: "text"; text: string }
  | { type: "thinking"; thoughts: string[] }
  | ({ type: "structured_action" } & StructuredActionPart)
  | { type: "chart" | "suggested_actions" | "custom"; payload: unknown }
  | { type: "unknown" };

export type OmniMessageRole = "USER" | "ASSISTANT" | "OTHER";
export type OmniMessageOutcome =
  "completed" | "errored" | "canceled" | "steered" | "merged" | "other";

/** Spec `Message` (thread history). */
export type OmniMessage = {
  id: string;
  thread_id: string;
  seq: number;
  role: OmniMessageRole;
  outcome: OmniMessageOutcome;
  content: { parts: ResponseContentPart[] };
  created_at: string;
  error?: OmniError | null;
  context?: unknown;
};

/** Result of `omni_send`. The Omni poller starts for `responseId`. */
export type OmniSendResult = { threadId: string; responseId: string };

/**
 * Result of `omni_action_to_drafts` (IPC.md): drafts (`source: 'omni'`) for a PREFILL_ORDER
 * NEW, or the order ids for MODIFY / CANCEL (SAFETY.md §6).
 */
export type OmniActionResult = OrderDraft[] | { kind: "modify" | "cancel"; orderIds: string[] };

/** Payload of the `omni-response` event (IPC.md). `parts` is the response's full list so far. */
export type OmniResponseEvent = {
  /** The account the response was sent for. The UI drops events for any other account. */
  accountId: number;
  responseId: string;
  threadId: string;
  status: OmniResponseStatus;
  parts: ResponseContentPart[];
  final: boolean;
  continuedInResponseId?: string;
  /** The response's assistant message once ClearStreet reports it (`omni_feedback` target). */
  outputMessageId?: string;
  /**
   * Not in IPC.md: read if Rust ever adds it. Without it, a `failed` response is treated
   * as interrupted ("Omni was interrupted. Send your message again.").
   */
  error?: OmniError | null;
};

// ---- Screeners (commands/screeners.rs, Phase 5) ------------------------------------------
// Spec shapes in snake_case, passed through Rust. Filter literals and result cells are
// always strings here: Rust turns any JSON number into its exact decimal text.

/** A screener field reference: base `name` plus at most one of `period` / `lookback`. */
export type ScreenerFieldRef = {
  name: string;
  period?: string | null;
  lookback?: string | null;
  /** Only in responses; Rust strips it before sending. */
  value_type?: string | null;
};

/** Variable modifier, passed through unchanged (the builder never edits it). */
export type ScreenerModifier = { name: string; args: ReadonlyArray<string | number> };

export type ScreenerVariable = {
  name: string;
  period?: string | null;
  lookback?: string | null;
  modifier?: ScreenerModifier | null;
};

/** One `right` entry: a literal (string) or a variable. */
export type ScreenerFilterValue = { value?: string | null; variable?: ScreenerVariable | null };

/** `op` and `right` both absent: an "unenabled" filter (kept, not applied). */
export type ScreenerFilter = {
  left: ScreenerFieldRef;
  op?: { name: string; args?: string[] } | null;
  right?: ScreenerFilterValue[] | null;
};

export type ScreenerSort = { field: ScreenerFieldRef; direction?: "ASC" | "DESC" | null };

/** `run_screener` argument (spec `ScreenerSearchRequest`). */
export type ScreenerSearchRequest = {
  filters?: ScreenerFilter[];
  sorts?: ScreenerSort[];
  columns?: ScreenerFieldRef[];
  page_size?: number;
  page_token?: string;
  sort_case_sensitive?: boolean;
};

/** One result cell. `type` is a format hint (`CURR_USD`, `PERCENT`, …). */
export type ScreenerColumn = {
  name: string;
  field: ScreenerFieldRef;
  type?: string | null;
  value?: string | null;
};

/** `run_screener` result: one page. Each row starts with an `instrument_id` column. */
export type ScreenerPage = {
  rows: ScreenerColumn[][];
  nextPageToken?: string;
  totalItems?: number;
};

export type ScreenerCombination = { period?: string | null; lookback?: string | null };

export type ScreenerFieldKind = {
  category: string;
  format: string;
  value_type: string;
  combinations: ScreenerCombination[];
  default_combination: ScreenerCombination;
};

/** `get_screener_catalog` (spec `Catalog`). `fields` is struct-of-arrays. */
export type ScreenerCatalog = {
  default_response_fields: string[];
  enums: Partial<Record<string, string[]>>;
  fields: { kind: number[]; name: string[]; display_name: string[]; description: string[] };
  kinds: ScreenerFieldKind[];
  operators_by_value_type: Partial<Record<string, string[]>>;
  suffixes: Partial<Record<string, string>>;
  variables: { name: string; resolves_to: string; description: string }[];
  rules?: unknown;
  modifiers?: unknown[];
};

/** A saved screener (spec `ScreenerEntry`). */
export type ScreenerEntry = {
  id: string;
  name: string;
  filters: ScreenerFilter[];
  columns?: ScreenerFieldRef[] | null;
  sorts?: ScreenerSort[] | null;
  shared: boolean;
  created_at: string;
  updated_at: string;
};

export type CreateScreenerRequest = {
  name: string;
  filters: ScreenerFilter[];
  columns?: ScreenerFieldRef[];
  sorts?: ScreenerSort[];
  shared?: boolean;
};

/** Absent = unchanged; `[]` clears. */
export type PatchScreenerRequest = Partial<CreateScreenerRequest>;

// ---------------------------------------------------------------------------------------
// Research (P6-01) and news (P6-02): commands/research.rs. API objects keep snake_case;
// every money / ratio / per-share value is a decimal string (null = no data).
// ---------------------------------------------------------------------------------------

export type ResearchKind =
  "fundamentals" | "income" | "balance" | "cashflow" | "analysts" | "transcripts" | "events";

/** Statement kinds: one page = up to 8 periods (columns), newest first. */
export type StatementKind = "income" | "balance" | "cashflow";

/** One page of a paged list (`nextPageToken` absent on the last page). */
export type ResearchPage<T> = { items: T[]; nextPageToken?: string };

export type Fundamentals = {
  /** Shares per day over 30 days (a whole-number string). */
  average_volume: string | null;
  beta: string | null;
  description: string | null;
  /** TTM yield as a ratio ("0.005" = 0.5%). */
  dividend_yield: string | null;
  earnings_per_share: string | null;
  fifty_two_week_high: string | null;
  fifty_two_week_low: string | null;
  industry: string | null;
  list_date: string | null;
  logo_url: string | null;
  market_cap: string | null;
  previous_close: string | null;
  price_to_earnings: string | null;
  reporting_currency: string | null;
  sector: string | null;
};

export type AnalystRating = "STRONG_BUY" | "BUY" | "HOLD" | "SELL" | "STRONG_SELL" | "OTHER";

export type AnalystConsensus = {
  date: string;
  distribution: {
    strong_buy: number;
    buy: number;
    hold: number;
    sell: number;
    strong_sell: number;
  } | null;
  price_target: { high: string; low: string; average: string; currency: string } | null;
  rating: AnalystRating | null;
};

export type FiscalPeriodType = "QUARTERLY" | "ANNUAL" | "TTM" | "BIANNUAL" | "OTHER";

/**
 * One statement period. `values` holds every decimal line item the API sent, keyed by the
 * API field name (e.g. `revenue`); null / missing items are absent.
 */
export type StatementPeriod = {
  year: number;
  period: string;
  period_type: FiscalPeriodType;
  reported_currency: string;
  filing_date: string;
  accepted_date: string;
  values: Record<string, string>;
};

export type EarningsTranscript = {
  year: number;
  period: "Q1" | "Q2" | "Q3" | "Q4" | "OTHER";
  period_type: FiscalPeriodType;
  date: string;
  content: string;
};

export type EarningsEvent = {
  date: string;
  eps_actual: string | null;
  eps_estimate: string | null;
  /** Already a percent ("2.5" = 2.5%). */
  eps_surprise_percent: string | null;
  report_time: "BMO" | "AMC" | "OTHER" | null;
  revenue_actual: string | null;
  revenue_estimate: string | null;
  revenue_surprise_percent: string | null;
  transcript_available: boolean;
};

export type DividendEvent = {
  ex_date: string;
  adjusted_dividend_amount: string;
  declaration_date: string | null;
  dividend_amount: string | null;
  /** Percent per the spec example ("0.44" = 0.44%). */
  dividend_yield: string | null;
  frequency: string | null;
  payment_date: string | null;
  record_date: string | null;
};

export type SplitEvent = {
  date: string;
  numerator: string;
  denominator: string;
  split_type: string;
};

/** IPO amounts are free text in the spec. */
export type IpoEvent = {
  date: string;
  actions: string | null;
  announced_at: string | null;
  company: string | null;
  exchange: string | null;
  market_cap: string | null;
  offering_amount: string | null;
  price_range: string | null;
  shares: string | null;
};

export type InstrumentEvents = {
  instrument_id: string;
  earnings: EarningsEvent[];
  dividends: DividendEvent[];
  splits: SplitEvent[];
  ipos: IpoEvent[];
  reporting_currency: string | null;
};

/** `get_research` result, typed per kind. `null` data = ClearStreet has none. */
export type Research =
  | { kind: "fundamentals"; data: Fundamentals | null }
  | { kind: "income"; data: ResearchPage<StatementPeriod> }
  | { kind: "balance"; data: ResearchPage<StatementPeriod> }
  | { kind: "cashflow"; data: ResearchPage<StatementPeriod> }
  | { kind: "analysts"; data: AnalystConsensus | null }
  | { kind: "transcripts"; data: ResearchPage<EarningsTranscript> }
  | { kind: "events"; data: InstrumentEvents };

export type NewsInstrument = {
  instrument_id: string;
  name: string | null;
  /** Show exactly as given (OSI symbols keep their spaces). */
  symbol: string | null;
};

export type NewsItem = {
  instruments: NewsInstrument[];
  news_type: "NEWS" | "PRESS_RELEASE" | "OTHER";
  published_at: string;
  publisher: string;
  site: string | null;
  text: string | null;
  title: string;
  /** A safe http(s) link Rust will open with `open_news_link`; null when there is none. */
  url: string | null;
};

export type NewsParams = { instrumentIds?: string[]; pageToken?: string };

// ---------------------------------------------------------------------------------------
// Option instructions (IPC.md `commands/instructions.rs`, P6-04)
// ---------------------------------------------------------------------------------------

export type InstructionType = "EXERCISE" | "DO_NOT_EXERCISE" | "CONTRARY_EXERCISE";

/** API `PositionInstruction`, passed through unchanged. `symbol` is an exact OSI symbol. */
export type PositionInstruction = {
  id: string;
  account_id: number;
  client_instruction_id: string;
  instruction_type: InstructionType | "OTHER";
  instrument_id: string;
  symbol: string;
  quantity: string;
  accepted_quantity?: string | null;
  /** SENT | ACCEPTED | REJECTED | CANCEL_REQUESTED | CANCELLED | CANCEL_FAILED | UNKNOWN (or new). */
  status: string;
  rejection?: { reason: string; description: string } | null;
  rejection_reason?: string | null;
  created_at?: string | null;
  updated_at?: string | null;
  underlying_instrument_id?: string | null;
};

/** A REJECTED or UNKNOWN instruction kept only in SQLite (ClearStreet never lists them). */
export type LocalInstruction = {
  clientInstructionId: string;
  instrumentId: string;
  /** Exact, padded OSI symbol. */
  osiSymbol: string;
  instructionType: InstructionType;
  quantity: string;
  status: "REJECTED" | "UNKNOWN";
  rejectionReason?: string;
  rejectionDescription?: string;
  requestId?: string;
  createdAt: string;
  updatedAt: string;
};

export type InstructionList = {
  remote: PositionInstruction[];
  localRejected: LocalInstruction[];
};

/** Mirrors Rust `expiry::Moneyness`: ITM, or within 2 % of the strike (expiry-reminder rule). */
export type Moneyness = "ITM" | "NEAR";

/** Mirrors Rust `expiry::OptionPositionRow` (`get_option_positions`). */
export type OptionPositionRow = {
  /** The position as ClearStreet returned it; `symbol` is the exact OSI symbol. */
  position: Position;
  /** YYYY-MM-DD, read from the OSI symbol; null when the symbol isn't OSI. */
  expiry: string | null;
  optionType: "CALL" | "PUT" | null;
  strike: string | null;
  /** New York calendar days to expiry (negative once expired). */
  daysToExpiry: number | null;
  /** Expires today or within 7 days. */
  upcoming: boolean;
  underlyingPrice: string | null;
  /** Upcoming rows only; null = far from the money, not upcoming, or no price. */
  moneyness: Moneyness | null;
  /** Upcoming row whose underlying couldn't be priced: moneyness unknown, not far OTM. */
  unpriced: boolean;
};

/** Mirrors Rust `expiry::OptionPositions`. */
export type OptionPositions = {
  /** New York date (YYYY-MM-DD) the rows were computed for. */
  today: string;
  /** Soonest expiry first. */
  positions: OptionPositionRow[];
  /** Underlying prices couldn't be fetched, so no row has a moneyness flag. */
  pricesUnavailable: boolean;
};

export type InstructionRequest = {
  instrumentId: string;
  /** Exact, padded OSI symbol (never trimmed). */
  osiSymbol: string;
  instructionType: InstructionType;
  quantity: string;
};

export type InstructionResult = {
  status: "accepted" | "rejected" | "unknown";
  clientInstructionId: string;
  instruction?: PositionInstruction;
  rejection?: { reason: string; description: string };
  requestId?: string;
};

// ---------------------------------------------------------------------------------------
// Novice redesign, static content (N1-05): commands/learn.rs, commands/guided.rs
// ---------------------------------------------------------------------------------------

/** One glossary entry (IPC.md `learn_glossary`; Rust `learn::GlossaryTerm`). */
export type GlossaryTerm = {
  /** Stable kebab-case id, e.g. "pe-ratio". */
  id: string;
  /** Display name, e.g. "P/E ratio". */
  term: string;
  /** One or two sentences, shown in the `Term` tooltip. */
  short: string;
  long: string;
  /** Linked lesson (N6), when there is one. */
  lessonId?: string;
};

/** IPC.md `learn_lessons` (N6). Static content plus `lesson_progress`. */
export type LessonTopic = "basics" | "orders" | "risk" | "taxes";
export type LessonSummary = {
  id: string;
  title: string;
  minutes: number;
  topic: LessonTopic;
  done: boolean;
};
export type LessonQuizQuestion = {
  id: string;
  text: string;
  options: { id: string; text: string }[];
};
/** IPC.md `learn_lesson`. `body` is restricted markdown (UI_SPEC §10.12). */
export type Lesson = {
  id: string;
  title: string;
  minutes: number;
  topic: LessonTopic;
  body: string;
  quiz: LessonQuizQuestion[];
  done: boolean;
};
/** `wrong`: question ids answered wrongly; `done` is false while any are wrong. */
export type LessonMarkDoneResult = { done: boolean; wrong: string[] };
export type GraduationItemId =
  "plan_accepted" | "practice_trades" | "rebalance_done" | "basics_done";
/** A suggestion, never a gate. */
export type Graduation = { items: { id: GraduationItemId; done: boolean; detail: string }[] };

/** One row of the shipped broad-fund list (IPC.md `guided_broad_funds`). */
export type BroadFund = {
  symbol: string;
  /** null when ClearStreet didn't resolve the symbol (Rust logs it). */
  instrumentId: string | null;
  name: string;
  /** Shown after "Broad fund: " / "What it is: " (UI_SPEC §10.3, §10.5). */
  whatItIs: string;
};

// --- Novice redesign: Guided order plan (IPC.md `commands/guided.rs`, N3-03) ---

export type TradeReason =
  | "core_plan"
  | "long_term_belief"
  | "rebalancing"
  | "recommended"
  | "going_up_fast"
  | "need_cash"
  | "thesis_changed"
  | "other";

/** IPC.md `GuidedOrderRequest`. Money and quantities are decimal strings. */
export type GuidedOrderRequest = {
  /** UUID */
  instrumentId: string;
  side: Side;
  /** `all`: SELL only (the position's available quantity). */
  amount: { dollars: string } | { quantity: string } | { all: true };
  /** Default "LIMIT" (the protected limit). */
  orderType?: "LIMIT" | "MARKET";
  /** Only when the user changed "how". */
  limitPrice?: string;
  /** Default "DAY". */
  timeInForce?: "DAY" | "GOOD_TILL_CANCEL";
  reason: TradeReason;
  /** At most 280 characters. */
  reasonNote?: string;
};

export type PretradeFactKind =
  | "fits_plan"
  | "over_limit"
  | "core_over_target"
  | "cash_after"
  | "earnings_soon"
  | "chasing"
  | "panic_sell"
  | "wash_sale_may"
  | "recent_trade"
  | "day_trade"
  | "cool_off";

/** IPC.md `PretradeFact` (SAFETY.md §9.2, computed in Rust). */
export type PretradeFact = {
  kind: PretradeFactKind;
  level: "ok" | "warn" | "block";
  figures: Record<string, string>;
};

export type GuidedBlockReason =
  | "guided_instrument"
  | "guided_otc"
  | "guided_order_type"
  | "guided_market_closed"
  | "guided_tif"
  | "guided_strategy"
  | "guided_extended_hours"
  | "guided_replace"
  | "guided_no_short"
  | "guided_margin"
  | "guided_cash_unknown"
  | "guided_option"
  | "guided_concentration_ceiling"
  | "guided_portfolio_unknown"
  | "guided_day_trade_limit"
  | "guided_day_trades_unknown";

/** IPC.md `GuidedOrderPlan`. */
export type GuidedOrderPlan = {
  /** uuid v7, kept in Rust memory for 10 minutes. */
  planId: string;
  /** Ready for `previewBatch` / `paperPreview` (source "ticket"). */
  draft: OrderDraft;
  /** The ask (BUY) or bid (SELL) used. */
  price: string;
  /** The protected limit (or the user's own limit). */
  limitPrice: string;
  quantity: string;
  /** Cost (BUY) or proceeds (SELL). */
  estimatedAmount: string;
  /** Absent when the portfolio value is unknown (as built, N3-03). */
  weightBeforePct?: string;
  weightAfterPct?: string;
  cashAfter: string;
  facts: PretradeFact[];
  /** Empty = previewable. */
  blocks: { code: GuidedBlockReason; message: string }[];
};

/** IPC.md `InstrumentFit`: the "How it fits your plan" card. Percents have at most one decimal. */
export type InstrumentFit = {
  money: Money;
  instrumentId: string;
  symbol: string;
  /** `null`: the user doesn't own any. */
  owned: { value: string; weightPct: string | null } | null;
  /** The example purchase, "1000.00". */
  exampleAmount: string;
  /** `null`: the portfolio value is unknown. */
  weightAfterPct: string | null;
  /** `null`: no single-position limit applies (broad funds). */
  limitPct: string | null;
  overLimit: boolean;
  sector: string | null;
  /** Other held companies in that sector; `null`: can't tell. */
  sameSectorCount: number | null;
  asOf: string;
};

// --- Novice redesign: mode (IPC.md § Novice redesign, commands/mode.rs; N1-03) ---

export type Mode = "guided" | "pro";
export type Money = "practice" | "real";

/** IPC.md `ModeState`; also the `mode-changed` payload. */
export type ModeState = {
  mode: Mode;
  /** Always "real" when `mode` is "pro". */
  money: Money;
  /** RFC 3339, last successful `mode_set_pro`. */
  proUnlockedAt?: string;
  /** Plan accepted && Pro check passed. */
  canTurnOnPro: boolean;
  proBlockers: ("plan_not_accepted" | "check_not_passed")[];
  /** Bumped by every committed change in this app run; the store ignores older replies. */
  epoch: number;
};

export type ProCheckQuestion = {
  id: string;
  text: string;
  options: { id: string; text: string }[];
};

export type ProCheckQuestions = { questions: ProCheckQuestion[] };

export type ProCheckResult = {
  passed: boolean;
  /** Ids of the questions that need another look. */
  wrong: string[];
};

// ---------------------------------------------------------------------------------------
// Novice redesign, profile and plan (N1-04): commands/profile.rs, commands/plan.rs
// ---------------------------------------------------------------------------------------

export type InvestorGoal = "retirement" | "house" | "growth" | "learning" | "other";

export type InvestorProfile = {
  goals: InvestorGoal[];
  /** 1–50; the About you screen maps its three choices to 2 / 7 / 15. */
  horizonYears: number;
  experience: "none" | "some" | "experienced";
  /** "If your investments fell 20% in a month, what would you do?" */
  drop20Reaction: "sell_all" | "sell_some" | "hold" | "buy_more";
  /**
   * Question id → answer id, from `src-tauri/resources/risk_questions.json`. As built:
   * one question, `priority` → `avoid_losses` | `balance` | `growth`.
   */
  riskAnswers: Record<string, string>;
  /** 0–100, computed in Rust from the answers (never sent by the UI). */
  riskScore: number;
  hasEmergencyFund: boolean;
  hasHighInterestDebt: boolean;
  updatedAt: string;
};
export type InvestorProfileInput = Omit<InvestorProfile, "riskScore" | "updatedAt">;

/** Percent decimal strings; the three add up to "100". */
export type TargetMix = { corePct: string; companiesPct: string; cashPct: string };
export type GuidedLimits = {
  /** Default "10", bounds 2–20. */
  positionLimitPct: string;
  /** Default "35", bounds positionLimitPct–35. */
  hardCeilingPct: string;
  /** Default "20", bounds 5–20. */
  coolOffOverPct: string;
  /** Default "5", bounds 2–15. */
  driftBandPct: string;
};
export type PlanWontDo = "margin" | "shorts" | "options" | "day_trading" | "otc";
export type PlanInput = {
  /** 1–80 characters. */
  title: string;
  /** Plain-English policy, ≤ 4,000 characters (restricted markdown, UI_SPEC §10.12). */
  summary: string;
  targetMix: TargetMix;
  limits: GuidedLimits;
  reviewEvery: "month" | "quarter";
  wontDo: PlanWontDo[];
  source: "template" | "coach" | "user";
};
export type PlanVersion = PlanInput & {
  version: number;
  status: "draft" | "accepted" | "superseded";
  createdAt: string;
  acceptedAt?: string;
};
export type PlanVersionSummary = Pick<
  PlanVersion,
  "version" | "status" | "title" | "createdAt" | "acceptedAt"
>;
/** `plan_get` result. */
export type CurrentPlans = { accepted: PlanVersion | null; draft: PlanVersion | null };

export type PlanHealthReasonKind =
  | "drift"
  | "position_over_limit"
  | "cash_low"
  | "cash_high"
  | "big_move"
  | "earnings_soon"
  | "unknown_order"
  | "key_expiring"
  | "history_short";
export type PlanHealthReason = {
  kind: PlanHealthReasonKind;
  severity: "info" | "warn";
  instrumentId?: string;
  symbol?: string;
  /**
   * Phrased by UI_SPEC §10.3. As built: drift `{ bucket: 'core'|'companies', nowPct,
   * targetPct, bandPct }`; cash_low / cash_high `{ nowPct, targetPct, bandPct }`;
   * position_over_limit `{ weightPct, limitPct, ceilingPct }`; big_move `{ changePct }`;
   * unknown_order `{ count }`; key_expiring `{ days }`; history_short `{ days }`.
   */
  figures: Record<string, string>;
};
export type PlanHealth = {
  at: string;
  status: "on_track" | "slightly_off" | "needs_attention" | "no_plan" | "unknown";
  /** Most important first. */
  reasons: PlanHealthReason[];
  /** Current mix, from positions; null when the holdings couldn't be read. */
  mix: { corePct: string; companiesPct: string; cashPct: string } | null;
  money: Money;
};

// commands/paper.rs (N2-02). Practice money only: every paper command is refused with
// `blocked` while the money is real. Amounts are decimal strings, never numbers.
export type PaperAccount = {
  id: string;
  startingCash: string;
  cash: string;
  /** cash + marketValue. */
  equity: string;
  /** Holdings at the last quote the paper engine saw (a holding with no quote counts at cost). */
  marketValue: string;
  createdAt: string;
  resetCount: number;
};
export type PaperPosition = {
  instrumentId: string;
  symbol: string;
  name: string;
  quantity: string;
  avgPrice: string;
  costBasis: string;
  /** null until the quote poller has a price for it. */
  lastPrice: string | null;
  marketValue: string | null;
  unrealizedPnl: string | null;
  unrealizedPnlPct: string | null;
};
export type PaperOrderStatus = "open" | "filled" | "cancelled" | "expired" | "rejected";
export type PaperOrder = {
  /** `pp-…`, the paper order id. */
  id: string;
  draft: OrderDraft;
  status: PaperOrderStatus;
  limitPrice?: string;
  filledPrice?: string;
  filledAt?: string;
  rejectReason?: string;
  createdAt: string;
  updatedAt: string;
};
export type PaperFill = {
  id: string;
  orderId: string;
  instrumentId: string;
  symbol: string;
  side: Side;
  quantity: string;
  price: string;
  at: string;
};
export type PaperSubmitResult = {
  filled: PaperOrder[];
  open: PaperOrder[];
  rejected: PaperOrder[];
};
export type PaperFillsPage = { items: PaperFill[]; nextPageToken?: string };
export type PaperOrderFilter = { status?: "open" | "all" };
/** IPC.md `paper-update` (main window only). */
export type PaperUpdate = {
  at: string;
  account: PaperAccount;
  positions: PaperPosition[];
  openOrders: PaperOrder[];
  /** Newest first, up to 20. */
  recentFills: PaperFill[];
};

// --- Novice redesign: journal (IPC.md `commands/journal.rs`, N3-04) ---

export type JournalOutcome = "submitted" | "not_sent" | "cancelled" | "filled" | "unknown";

/** IPC.md `JournalEntry`. Trade entries are written by Rust at submit only. */
export type JournalEntry = {
  /** uuid v7 */
  id: string;
  money: Money;
  kind: "trade" | "note";
  instrumentId?: string;
  symbol?: string;
  side?: Side;
  reason?: TradeReason;
  reasonNote?: string;
  /** What the coach made of the user's note when `reason` is "other" (N5-06). */
  reasonTag?: TradeReason;
  note?: string;
  /** What the check showed at the time (immutable). */
  facts: PretradeFact[];
  coachSummary?: string;
  priceAtTime?: string;
  quantity?: string;
  estimatedAmount?: string;
  planVersion?: number;
  /** Real: `ip-…` client order ids; practice: paper order ids. */
  clientOrderIds: string[];
  /** `null` for a note. */
  outcome: JournalOutcome | null;
  /** The user's later reflection, at most 2,000 characters. */
  outcomeNote?: string;
  createdAt: string;
  updatedAt: string;
};

export type JournalFilter = {
  money?: Money;
  instrumentId?: string;
  /** RFC 3339, or a `YYYY-MM-DD` New York date (from its start). */
  from?: string;
  /** RFC 3339 (exclusive), or a `YYYY-MM-DD` New York date (through its end). */
  to?: string;
  pageToken?: string;
};
export type JournalPage = { items: JournalEntry[]; nextPageToken?: string };
/** `journal_add`: a free note, 1–2,000 characters. */
export type JournalNewNote = { money: Money; instrumentId?: string; note: string };
/** `journal_update`: only the user's own text; any other field is refused. */
export type JournalPatch = { outcomeNote?: string; note?: string };

// --- Novice redesign: coach (IPC.md `commands/coach.rs`, N4-02) ---

export type CoachModel = "claude-opus-5-5" | "claude-sonnet-5-5" | "claude-haiku-5-5";
export type CoachEffort = "low" | "medium" | "high" | "xhigh" | "max";
export type CoachRoute =
  | "explain_term"
  | "ask"
  | "company_summary"
  | "pretrade_review"
  | "daily_brief"
  | "monthly_review"
  | "nl_screener"
  | "nl_alert"
  | "rebalance"
  | "plan_draft"
  | "trade_reason_tag"
  | "thesis_revisit";

/** IPC.md `CoachStatus`. Never holds any part of the key. */
export type CoachStatus = {
  /** Consent to the current text, a key, and not opted out. */
  enabled: boolean;
  consentedVersion: number | null;
  currentConsentVersion: number;
  keySet: boolean;
  optedOut: boolean;
  /** Local calendar month, "2026-12". */
  month: string;
  /** USD, rounded up to a cent. */
  spent: string;
  cap: string;
  capReached: boolean;
  build: "mock" | "prod";
};
/** What the consent screen lists (UI_SPEC §10.10). `detail` is "" when there is none. */
export type CoachConsent = {
  version: number;
  sent: { item: string; detail: string }[];
  neverSent: string[];
  provider: string;
  retentionNote: string;
};
export type CoachRouteSettings = { model: CoachModel; effort: CoachEffort };
export type CoachSettings = {
  /** "1.00" to "100.00" */
  monthlyCap: string;
  routes: Record<CoachRoute, CoachRouteSettings>;
};
/** `coach_update_settings`: only the routes given change. */
export type CoachSettingsPatch = {
  monthlyCap?: string;
  routes?: Partial<Record<CoachRoute, CoachRouteSettings>>;
};
export type CoachUsage = {
  month: string;
  spent: string;
  cap: string;
  requests: number;
  byRoute: { route: CoachRoute; requests: number; spent: string }[];
};

// --- Novice redesign: coach answers (IPC.md `commands/coach.rs`, N4-04/N4-05) ---

export type CoachScreenContext = {
  screen:
    | "today"
    | "discover"
    | "holdings"
    | "instrument"
    | "trade"
    | "journal"
    | "learn"
    | "practice"
    | "other";
  instrumentId?: string;
  guidedPlanId?: string;
  termId?: string;
  lessonId?: string;
};
export type CitationSource =
  | "positions"
  | "balances"
  | "plan"
  | "profile"
  | "quote"
  | "fundamentals"
  | "news"
  | "transcript"
  | "analysts"
  | "events"
  | "journal"
  | "lesson"
  | "glossary"
  | "portfolio_history"
  | "paper";
export type Figure = {
  value: string;
  format: "money" | "signedMoney" | "price" | "qty" | "pct" | "pctRaw" | "date" | "text";
  label: string;
  source: CitationSource;
  asOf: string;
};
export type Citation = {
  id: string;
  source: CitationSource;
  label: string;
  asOf: string;
  instrumentId?: string;
  /** Plain text only, never a link. */
  newsUrl?: string;
  /** News: the article's own headline. Never shown as the coach's words. */
  headline?: string;
};
export type CoachAnswer = {
  answerId: string;
  route: CoachRoute;
  /** The model asked for. */
  model: CoachModel;
  /** The model that answered; differs from `model` after a fallback. */
  servedBy: string;
  /** Restricted markdown (UI_SPEC §10.12) with `{{fig:id}}` and `[[c:id]]` tokens. */
  text: string;
  figures: Record<string, Figure>;
  citations: Citation[];
  /** Spans of `text` in UTF-16 code units (JavaScript string indexes). */
  unverified: { start: number; end: number }[];
  removedSentences: number;
  asOf: string;
  cached: boolean;
  costUsd: string;
};
export type CoachAskRequest = {
  conversationId?: string;
  /** 1 to 4,000 characters, sent as typed. */
  text: string;
  context: CoachScreenContext;
};
export type CoachAskStarted = { requestId: string; conversationId: string };
/** Something the coach suggests (SAFETY C-4). Checked in Rust; nothing happens until the user acts.
 * Rust never makes an `order` proposal yet (IPC.md "N5 decisions"). */
export type CoachProposal =
  | { kind: "order"; proposalId: string; lines: string[]; explanation: string }
  /** `lines` is empty when no trade is needed; `explanation` then says why. */
  | { kind: "rebalance"; proposalId: string; lines: string[]; explanation: string }
  | {
      kind: "alert";
      proposalId: string;
      rule: AlertRuleInput;
      /** ClearStreet's name of the instrument, shown with the ticker. */
      name: string;
      explanation: string;
    }
  | {
      kind: "screener";
      proposalId: string;
      request: ScreenerSearchRequest;
      /** One line per filter of `request`, in the same order. */
      plainFilters: string[];
      /** What couldn't be used, in plain words. */
      dropped: string[];
    }
  | {
      kind: "plan_change";
      proposalId: string;
      plan: PlanInput;
      changes: string[];
      /** The coach is on but couldn't draft a plan: `plan` is the starter plan. Absent when
       * the coach drafted it, or is off. */
      coachError?: AppError;
    };
export type CoachProposalOf<K extends CoachProposal["kind"]> = Extract<CoachProposal, { kind: K }>;
/** `facts` always come from Rust; a coach failure only fills `coachError`. */
export type PretradeReview = {
  facts: PretradeFact[];
  /** `null` with the coach off or failed. */
  answer: CoachAnswer | null;
  coachError?: AppError;
};
export type DailyBriefResult = { cached: CoachAnswer } | { requestId: string };
/** Same shape as the brief: a stored review, or a stream in `coach-response`. */
export type MonthlyReviewResult = { cached: CoachAnswer } | { requestId: string };
export type ProposalDrafts = {
  drafts: OrderDraft[];
  notAdded: { symbol: string; message: string }[];
  /** By draft id: the facts the journal records for the order, as for a Guided trade. */
  facts: Record<string, PretradeFact[]>;
  /** By draft id: ClearStreet's name of the instrument. */
  names: Record<string, string>;
};
/** IPC.md `coach-response`, for `ask` and `daily_brief`. */
export type CoachResponseEvent = {
  requestId: string;
  conversationId?: string;
  route: CoachRoute;
  status: "streaming" | "tool" | "done" | "refused" | "error" | "cancelled";
  /** Checked whole sentences; show as plain text. */
  textDelta?: string;
  toolLabel?: string;
  answer?: CoachAnswer;
  error?: AppError;
};
