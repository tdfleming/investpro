// Typed wrappers for every Tauri command (docs/IPC.md). Components never call invoke()
// directly; they import from here.
import { invoke } from "@tauri-apps/api/core";
import type { SessionState } from "./types";

export type BuildInfo = {
  version: string;
  build: "mock" | "prod";
  /** ClearStreet host this build talks to, e.g. "localhost:4011". */
  host: string;
};

export const getBuildInfo = () => invoke<BuildInfo>("get_build_info");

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
