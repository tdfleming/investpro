import { describe, expect, it } from "vitest";
import {
  APP_ERROR_KINDS,
  DEFAULT_ERROR_MESSAGES,
  GENERIC_ERROR_MESSAGE,
  errorTone,
  isAppError,
  toAppError,
} from "./errors";
import type { AppError, AppErrorKind } from "./types";

// One row per kind (IPC.md § Errors): a message Rust really sends, kept as is.
const RUST_MESSAGES: Record<AppErrorKind, string> = {
  unauthorized: "Key expired or revoked. Paste a new key to reconnect.",
  forbidden: "ClearStreet says this key isn't allowed to do that. (Trading not permitted)",
  validation: "Some fields need attention.",
  api: "Buying Power: required > available",
  rate_limited: "ClearStreet is rate limiting requests. Wait a moment, then try again.",
  network: "Couldn't reach ClearStreet. Check your connection and try again.",
  server: "ClearStreet had a problem. Try again in a moment.",
  blocked: "Turn on live trading to submit.",
  cancelled_by_user: "Cancelled. Nothing was sent.",
  outcome_unknown:
    "ClearStreet didn't confirm the cancel. The order now shows as NEW. Nothing was retried. Check the order list for the final status.",
  not_connected: "Connect your ClearStreet account first.",
  internal: "Couldn't use the system keychain. Check it's unlocked and try again.",
};

describe("AppError kinds", () => {
  it("lists exactly the documented kinds", () => {
    expect([...APP_ERROR_KINDS].sort()).toEqual(
      (Object.keys(DEFAULT_ERROR_MESSAGES) as AppErrorKind[]).sort(),
    );
    expect(APP_ERROR_KINDS).toHaveLength(12);
  });

  describe.each(APP_ERROR_KINDS)("%s", (kind) => {
    it("shows Rust's message, request ID kept", () => {
      const err: AppError = { kind, message: RUST_MESSAGES[kind], requestId: "rid-1" };
      expect(isAppError(err)).toBe(true);
      const shown = toAppError(err);
      expect(shown).toBe(err);
      expect(shown.message).toBe(RUST_MESSAGES[kind]);
      expect(shown.requestId).toBe("rid-1");
    });

    it("falls back to its default copy when the message is empty", () => {
      const shown = toAppError({ kind, message: "  ", requestId: "rid-2" });
      expect(shown).toEqual({ kind, message: DEFAULT_ERROR_MESSAGES[kind], requestId: "rid-2" });
    });

    it("has default copy that is a plain sentence", () => {
      const m = DEFAULT_ERROR_MESSAGES[kind];
      expect(m).toMatch(/\.$/);
      expect(m).not.toMatch(/\{|Error|HTTP|serde|JSON|undefined|null/);
    });
  });
});

describe("toAppError fallback", () => {
  it("turns an unknown kind into a generic internal error, keeping the request ID", () => {
    expect(
      toAppError({
        kind: "brand_new_kind",
        message: "raw text",
        requestId: "rid-3",
        httpStatus: 418,
      }),
    ).toEqual({
      kind: "internal",
      message: GENERIC_ERROR_MESSAGE,
      requestId: "rid-3",
      httpStatus: 418,
    });
  });

  it("wraps a thrown Error, a string and nothing as internal without their text", () => {
    for (const v of [new Error("TypeError: x is undefined"), "boom", undefined, null, 42]) {
      expect(toAppError(v)).toEqual({ kind: "internal", message: GENERIC_ERROR_MESSAGE });
    }
  });

  it("never shows a message that carries the API key", () => {
    const jwt = "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.c2lnbmF0dXJl";
    expect(toAppError({ kind: "api", message: `Bad token ${jwt}` }).message).toBe(
      DEFAULT_ERROR_MESSAGES.api,
    );
    expect(toAppError({ kind: "network", message: "Authorization: Bearer abc" }).message).toBe(
      DEFAULT_ERROR_MESSAGES.network,
    );
  });

  it("generic and unknown-outcome copy never suggest retrying", () => {
    expect(GENERIC_ERROR_MESSAGE.toLowerCase()).not.toContain("try again");
    const unknown = DEFAULT_ERROR_MESSAGES.outcome_unknown;
    expect(unknown.toLowerCase()).not.toContain("try again");
    expect(unknown).toContain("Check the order list");
    expect(unknown).toContain("Nothing was retried");
  });
});

describe("errorTone", () => {
  it("is amber only for an unknown outcome", () => {
    for (const kind of APP_ERROR_KINDS) {
      expect(errorTone({ kind })).toBe(kind === "outcome_unknown" ? "live" : "loss");
    }
  });
});
