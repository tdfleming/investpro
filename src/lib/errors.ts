// The one place the UI turns a command rejection into something it can show
// (docs/IPC.md § Errors, UI_SPEC §6.5). Rust writes the user-facing `message`; this module
// only makes sure there always is a safe one:
// - known kind with a usable message → shown as Rust wrote it;
// - known kind with an empty message, or one that looks like it carries a credential →
//   the kind's default copy below;
// - unknown kind or not an error object at all → a generic `internal` message (the request
//   ID is kept for support).
// No component maps kinds to text on its own; they read `toAppError(e).message`.
import type { AppError, AppErrorKind } from "./types";

/** Every kind in IPC.md § Errors, in documented order. */
export const APP_ERROR_KINDS = [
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
] as const satisfies readonly AppErrorKind[];

/** Shown for anything that isn't a recognisable AppError. Never suggests retrying. */
export const GENERIC_ERROR_MESSAGE =
  "Something went wrong inside InvestPro. This is a bug; please report it.";

/**
 * Default copy per kind, used only when Rust's message can't be shown. Kept in step with
 * the constructors in `src-tauri/src/error.rs` (UI_SPEC §6.5 lists both).
 */
export const DEFAULT_ERROR_MESSAGES: Record<AppErrorKind, string> = {
  unauthorized: "Key expired or revoked. Paste a new key to reconnect.",
  forbidden: "ClearStreet says this key isn't allowed to do that.",
  validation: "Some fields need attention.",
  api: "ClearStreet refused the request.",
  rate_limited: "ClearStreet is rate limiting requests. Wait a moment, then try again.",
  network: "Couldn't reach ClearStreet. Check your connection and try again.",
  server: "ClearStreet had a problem. Try again in a moment.",
  blocked: "That isn't allowed right now. Nothing was sent.",
  cancelled_by_user: "Cancelled. Nothing was sent.",
  outcome_unknown:
    "ClearStreet didn't confirm in time, so it may or may not have gone through. Nothing was retried. Check the order list before you act on it again.",
  not_connected: "Connect your ClearStreet account first.",
  internal: GENERIC_ERROR_MESSAGE,
};

/** Narrows an unknown rejection (from invoke) to AppError. */
export function isAppError(value: unknown): value is AppError {
  if (typeof value !== "object" || value === null) return false;
  const v = value as Record<string, unknown>;
  return (
    typeof v.kind === "string" &&
    (APP_ERROR_KINDS as readonly string[]).includes(v.kind) &&
    typeof v.message === "string"
  );
}

// A JWT (three base64url parts, header starting `eyJ`) or a bearer header. Rust never puts
// the key in a message (CLAUDE.md rule 2); this is a last line of defence.
const CREDENTIAL = /eyJ[\w-]{4,}\.[\w-]{4,}\.|\bbearer\s+\S/i;

function usable(message: string): boolean {
  return message.trim() !== "" && !CREDENTIAL.test(message);
}

/** The request ID and HTTP status of `value`, when it has well-formed ones. */
function supportFields(value: unknown): Pick<AppError, "requestId" | "httpStatus"> {
  if (typeof value !== "object" || value === null) return {};
  const v = value as Record<string, unknown>;
  return {
    ...(typeof v.requestId === "string" && v.requestId !== "" ? { requestId: v.requestId } : {}),
    ...(typeof v.httpStatus === "number" ? { httpStatus: v.httpStatus } : {}),
  };
}

/**
 * Turns any rejection into an AppError whose `message` is safe to show. A well-formed
 * error is returned as is (same object).
 */
export function toAppError(value: unknown): AppError {
  if (isAppError(value)) {
    return usable(value.message)
      ? value
      : { ...value, message: DEFAULT_ERROR_MESSAGES[value.kind] };
  }
  return { kind: "internal", message: GENERIC_ERROR_MESSAGE, ...supportFields(value) };
}

/**
 * Callout / text tone for an error. Amber only for an unknown outcome (UI_SPEC §1 colour
 * rules); everything else uses the loss colours.
 */
export function errorTone(err: Pick<AppError, "kind">): "live" | "loss" {
  return err.kind === "outcome_unknown" ? "live" : "loss";
}
