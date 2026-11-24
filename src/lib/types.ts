// Shared IPC types. Mirrors src-tauri/src (docs/IPC.md § Shared types).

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
  /** e.g. { limitPrice: "Required for limit orders." } */
  details?: Record<string, string>;
};

const KINDS: readonly AppErrorKind[] = [
  "unauthorized",
  "forbidden",
  "validation",
  "api",
  "rate_limited",
  "network",
  "server",
  "blocked",
  "cancelled_by_user",
  "outcome_unknown",
  "not_connected",
  "internal",
];

/** Narrows an unknown rejection (from invoke) to AppError. */
export function isAppError(value: unknown): value is AppError {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  return (
    typeof v.kind === "string" &&
    (KINDS as readonly string[]).includes(v.kind) &&
    typeof v.message === "string"
  );
}

/** Turns any rejection into an AppError so the UI always has kind + message. */
export function toAppError(value: unknown): AppError {
  if (isAppError(value)) return value;
  return { kind: "internal", message: "Something went wrong. This is a bug; please report it." };
}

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
