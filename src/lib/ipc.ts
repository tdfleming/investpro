// Typed wrappers for every Tauri command (docs/IPC.md). Components never call invoke()
// directly; they import from here.
import { invoke } from "@tauri-apps/api/core";
import type {
  Account,
  AccountBalances,
  ExecutionPage,
  HistoryRange,
  MarketDataSnapshot,
  Instrument,
  InstrumentCore,
  MarketHoursDetail,
  OptionChain,
  OrderDraft,
  OrderListFilter,
  OrderPage,
  PortfolioHistorySegment,
  Position,
  PreviewResult,
  SessionState,
  Settings,
  SettingsPatch,
  SubmitResult,
  ValidationResult,
  WatchlistDetail,
  WatchlistEntry,
} from "./types";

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

// commands/live.rs
export const getLiveTrading = () => invoke<boolean>("get_live_trading");
/**
 * `true` makes Rust raise the native "Turn on live trading?" dialog; rejects with
 * `cancelled_by_user` if the safe button is pressed. `false` turns it off, no dialog.
 * The UI shows the value from the `live-trading-changed` event, not from this result.
 */
export const setLiveTrading = (on: boolean) => invoke<boolean>("set_live_trading", { on });

// commands/orders.rs (the gate: only `submit_batch` can send, and only after Rust's
// native confirmation dialog; the UI never passes orders to submit, only a token)
/** Never rejects for bad input: returns `ok: false` with field errors. Debounce 250 ms. */
export const validateOrder = (draft: OrderDraft) =>
  invoke<ValidationResult>("validate_order", { draft });
/** 1–50 drafts. Sends nothing (POST …/orders/preview); returns a one-time 60 s token. */
export const previewBatch = (drafts: OrderDraft[]) =>
  invoke<PreviewResult>("preview_batch", { drafts });
/**
 * Rust checks live trading + the token, then raises the native "Send n live order(s)?"
 * dialog; the safe button rejects with `cancelled_by_user`. Never retried.
 */
export const submitBatch = (token: string) => invoke<SubmitResult>("submit_batch", { token });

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
export const getPortfolioHistory = (range: HistoryRange) =>
  invoke<PortfolioHistorySegment[]>("get_portfolio_history", { range });
export const getExecutions = (pageToken?: string) =>
  invoke<ExecutionPage>("get_executions", { pageToken });

// commands/orders.rs (read-only list; order-changing commands go through safety/)
export const listOrders = (filter: OrderListFilter) => invoke<OrderPage>("list_orders", { filter });

// commands/market.rs
export const getMarketStatus = () => invoke<MarketHoursDetail>("get_market_status");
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
