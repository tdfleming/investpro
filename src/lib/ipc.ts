// Typed wrappers for every Tauri command (docs/IPC.md). Components never call invoke()
// directly; they import from here.
import { invoke } from "@tauri-apps/api/core";
import type {
  Account,
  AccountBalances,
  ExecutionPage,
  HistoryRange,
  MarketDataSnapshot,
  MarketHoursDetail,
  OptionChain,
  PortfolioHistorySegment,
  Position,
  SessionState,
  Settings,
  SettingsPatch,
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

// commands/market.rs
export const getMarketStatus = () => invoke<MarketHoursDetail>("get_market_status");
export const getSnapshots = (instrumentIds: string[]) =>
  invoke<MarketDataSnapshot[]>("get_snapshots", { instrumentIds });
/** No API call: tells the quote poller what `owner` has on screen. `[]` removes it. */
export const setQuoteSubscriptions = (owner: string, instrumentIds: string[]) =>
  invoke<void>("set_quote_subscriptions", { owner, instrumentIds });
/** Distinct contract expiries (YYYY-MM-DD, ascending) for an underlying instrument. */
export const getOptionExpiries = (underlyingId: string) =>
  invoke<string[]>("get_option_expiries", { underlyingId });
/** Contracts + snapshots for one underlying and expiry. */
export const getOptionChain = (underlyingId: string, expiry: string) =>
  invoke<OptionChain>("get_option_chain", { underlyingId, expiry });
