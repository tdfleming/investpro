import { describe, expect, it } from "vitest";
import {
  addDecimal,
  chartGeometry,
  compareDecimal,
  fromScaled,
  ratioPercent,
  subtractDecimal,
  toScaled,
} from "./decimal";

describe("compareDecimal", () => {
  it("compares by value, not text", () => {
    expect(compareDecimal("250", "250.00")).toBe(0);
    expect(compareDecimal("1000", "250")).toBe(1);
    expect(compareDecimal("97.5", "247.50")).toBe(-1);
    expect(compareDecimal("-0.5", "0.1")).toBe(-1);
    expect(compareDecimal("−2", "-2")).toBe(0);
  });

  it("sees differences floats would round away", () => {
    expect(compareDecimal("247.50000001", "247.5")).toBe(1);
  });

  it("returns null for non-decimals", () => {
    expect(compareDecimal("abc", "1")).toBeNull();
    expect(compareDecimal("1", "")).toBeNull();
  });
});

describe("addDecimal", () => {
  it("adds exactly, and refuses non-decimals", () => {
    expect(addDecimal("0.1", "0.2")).toBe("0.30000000");
    expect(addDecimal("9007199254740993", "-1")).toBe("9007199254740992.00000000");
    expect(addDecimal("", "1")).toBeNull();
    expect(addDecimal("1", "abc")).toBeNull();
  });
});

describe("toScaled / fromScaled", () => {
  it("round-trips decimal strings exactly", () => {
    expect(fromScaled(toScaled("148203.17") ?? 0n)).toBe("148203.17000000");
    expect(fromScaled(toScaled("-3564.8") ?? 0n)).toBe("-3564.80000000");
    expect(fromScaled(toScaled(".5") ?? 0n)).toBe("0.50000000");
    expect(fromScaled(toScaled("−2") ?? 0n)).toBe("-2.00000000");
  });

  it("rejects non-decimals", () => {
    expect(toScaled("")).toBeNull();
    expect(toScaled("abc")).toBeNull();
    expect(toScaled("1e5")).toBeNull();
  });

  it("is exact where floats are not", () => {
    expect(subtractDecimal("0.3", "0.1")).toBe("0.20000000");
    expect(subtractDecimal("125000.00", "124725.60")).toBe("274.40000000");
    expect(subtractDecimal("x", "1")).toBeNull();
  });
});

describe("ratioPercent", () => {
  it("computes num / den × 100 rounded half away from zero to 4 places", () => {
    expect(ratioPercent("274.40", "124725.60")).toBe("0.2200");
    expect(ratioPercent("1", "3")).toBe("33.3333");
    expect(ratioPercent("2", "3")).toBe("66.6667");
    expect(ratioPercent("-1", "8")).toBe("-12.5000");
    expect(ratioPercent("0", "100")).toBe("0.0000");
  });

  it("returns null for a zero or invalid denominator", () => {
    expect(ratioPercent("1", "0")).toBeNull();
    expect(ratioPercent("1", "0.000")).toBeNull();
    expect(ratioPercent("1", "")).toBeNull();
  });
});

describe("chartGeometry (display-only pixel coordinates)", () => {
  it("maps max to the top and min to the bottom of the plot area", () => {
    const geo = chartGeometry(["100", "300", "200"], 100, 50, 5);
    expect(geo).not.toBeNull();
    expect(geo?.minIndex).toBe(0);
    expect(geo?.maxIndex).toBe(1);
    expect(geo?.points).toEqual([
      { x: 5, y: 45 },
      { x: 50, y: 5 },
      { x: 95, y: 25 },
    ]);
  });

  it("draws a flat line in the middle when all values are equal", () => {
    const geo = chartGeometry(["10.00", "10.0"], 100, 50, 0);
    expect(geo?.points).toEqual([
      { x: 0, y: 25 },
      { x: 100, y: 25 },
    ]);
  });

  it("handles a single point and bad input", () => {
    expect(chartGeometry(["5"], 100, 50, 0)?.points).toEqual([{ x: 50, y: 25 }]);
    expect(chartGeometry([], 100, 50, 0)).toBeNull();
    expect(chartGeometry(["1", "oops"], 100, 50, 0)).toBeNull();
  });

  it("orders values exactly even beyond float precision", () => {
    // These differ only in the 8th decimal; as floats near 1e9 they'd round together.
    const geo = chartGeometry(["999999999.00000001", "999999999.00000002"], 100, 50, 0);
    expect(geo?.minIndex).toBe(0);
    expect(geo?.maxIndex).toBe(1);
  });
});
