import { describe, expect, it } from "vitest";
import {
  compareDecimalStrings,
  decimalSign,
  isMultipleOf,
  isWholeDecimal,
  parseDecimalInput,
  significantDecimals,
} from "./decimalInput";

const p = (s: string) => {
  const d = parseDecimalInput(s);
  if (!d) throw new Error(`not a decimal: ${s}`);
  return d;
};

describe("parseDecimalInput (same grammar as Rust parse_decimal)", () => {
  it("accepts plain decimals", () => {
    expect(parseDecimalInput("10")).toEqual({ negative: false, digits: 10n, scale: 0 });
    expect(parseDecimalInput(" 10.5 ")).toEqual({ negative: false, digits: 105n, scale: 1 });
    expect(parseDecimalInput(".5")).toEqual({ negative: false, digits: 5n, scale: 1 });
    expect(parseDecimalInput("5.")).toEqual({ negative: false, digits: 5n, scale: 0 });
    expect(parseDecimalInput("-0.25")).toEqual({ negative: true, digits: 25n, scale: 2 });
    expect(parseDecimalInput("+3")).toEqual({ negative: false, digits: 3n, scale: 0 });
    expect(parseDecimalInput("007.10")).toEqual({ negative: false, digits: 710n, scale: 2 });
    expect(parseDecimalInput("0.000000001")).not.toBeNull();
  });

  it("rejects everything else", () => {
    for (const bad of [
      "",
      " ",
      ".",
      "-",
      "+",
      "1e5",
      "1,000",
      "1.2.3",
      "abc",
      "--1",
      "1 000",
      "0x10",
      "NaN",
      "Infinity",
      "−1",
    ]) {
      expect(parseDecimalInput(bad), bad).toBeNull();
    }
    expect(parseDecimalInput("9".repeat(29))).toBeNull();
    expect(parseDecimalInput("9".repeat(28))).not.toBeNull();
  });
});

describe("significantDecimals", () => {
  it("ignores trailing zeros", () => {
    expect(significantDecimals("1.50")).toBe(1);
    expect(significantDecimals("2")).toBe(0);
    expect(significantDecimals("0.0001")).toBe(4);
    expect(significantDecimals("0.00015")).toBe(5);
    expect(significantDecimals("1.230000")).toBe(2);
    expect(significantDecimals("x")).toBeNull();
  });
});

describe("compareDecimalStrings", () => {
  it("compares by value, exactly", () => {
    expect(compareDecimalStrings("250", "250.00")).toBe(0);
    expect(compareDecimalStrings("1000", "250")).toBe(1);
    expect(compareDecimalStrings("97.5", "247.50")).toBe(-1);
    expect(compareDecimalStrings("-0.5", "0.1")).toBe(-1);
    expect(compareDecimalStrings("-0", "0")).toBe(0);
    // Past the 8th decimal still counts (floats and src/lib/decimal would say equal).
    expect(compareDecimalStrings("0.000000001", "0")).toBe(1);
    expect(compareDecimalStrings("0.1000000000000000001", "0.1")).toBe(1);
    expect(compareDecimalStrings("x", "1")).toBeNull();
  });
});

describe("sign, whole, multiple", () => {
  it("decimalSign", () => {
    expect(decimalSign(p("0.000"))).toBe(0);
    expect(decimalSign(p("-0"))).toBe(0);
    expect(decimalSign(p("-0.01"))).toBe(-1);
    expect(decimalSign(p("3"))).toBe(1);
  });

  it("isWholeDecimal", () => {
    expect(isWholeDecimal(p("2"))).toBe(true);
    expect(isWholeDecimal(p("2.000"))).toBe(true);
    expect(isWholeDecimal(p("2.5"))).toBe(false);
    expect(isWholeDecimal(p("0.0000000001"))).toBe(false);
  });

  it("isMultipleOf", () => {
    expect(isMultipleOf(p("2.95"), p("0.05"))).toBe(true);
    expect(isMultipleOf(p("2.97"), p("0.05"))).toBe(false);
    expect(isMultipleOf(p("12.3"), p("0.10"))).toBe(true);
    expect(isMultipleOf(p("12.30001"), p("0.01"))).toBe(false);
    expect(isMultipleOf(p("1"), p("0"))).toBe(false);
  });
});
