import { describe, expect, it } from "vitest";
import { isAppError, toAppError } from "./types";

describe("AppError helpers", () => {
  it("accepts the Rust error shape", () => {
    const err = { kind: "api", message: "Bad request", requestId: "ea0b1c2d" };
    expect(isAppError(err)).toBe(true);
    expect(toAppError(err)).toBe(err);
  });

  it("rejects unknown kinds and non-objects", () => {
    expect(isAppError({ kind: "nope", message: "x" })).toBe(false);
    expect(isAppError("boom")).toBe(false);
    expect(isAppError(null)).toBe(false);
  });

  it("wraps anything else as internal", () => {
    expect(toAppError(new Error("boom"))).toEqual({
      kind: "internal",
      message: "Something went wrong inside InvestPro. This is a bug; please report it.",
    });
  });
});
