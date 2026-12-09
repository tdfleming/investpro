import { describe, expect, it } from "vitest";
import type { ScreenerColumn } from "../../lib/types";
import { compact, formatCell, isNumericColumn } from "./cellFormat";

const cell = (value: string | null, valueType?: string, type?: string): ScreenerColumn => ({
  name: "X",
  field: { name: "x", ...(valueType ? { value_type: valueType } : {}) },
  value,
  ...(type ? { type } : {}),
});

describe("compact", () => {
  it("shortens a million and up with string digits only", () => {
    expect(compact("3561234567890")).toBe("3.56T");
    expect(compact("45000000000")).toBe("45.00B");
    expect(compact("1999999")).toBe("2.00M");
    expect(compact("-12500000")).toBe("−12.50M");
    expect(compact("999999.99")).toBeNull();
    expect(compact("abc")).toBeNull();
    // Beyond float precision: still exact.
    expect(compact("123456789012345678901234567890")).toBe("123456789012345678.90T");
  });
});

describe("formatCell", () => {
  it("formats by the response's type hint, then value type", () => {
    expect(formatCell(cell("305.91", "DECIMAL", "CURR_USD"))).toBe("$305.91");
    expect(formatCell(cell("3561234567890", "DECIMAL", "CURR_USD"))).toBe("$3.56T");
    expect(formatCell(cell("-0.85", "DECIMAL", "PERCENT"))).toBe("−0.85%");
    expect(formatCell(cell("2.35", "DECIMAL", "PERCENT"))).toBe("+2.35%");
    expect(formatCell(cell("1.20", "DECIMAL"))).toBe("1.20");
    expect(formatCell(cell("12345678", "INTEGER"))).toBe("12.35M");
    expect(formatCell(cell("4321", "INTEGER"))).toBe("4,321");
    expect(formatCell(cell("STRONG_BUY", "ANALYST_RATING"))).toBe("Strong buy");
    expect(formatCell(cell("2027-01-29", "DATE"))).toBe("2027-01-29");
    expect(formatCell(cell("TSLA  270115C00250000", "STRING"))).toBe("TSLA  270115C00250000");
  });

  it("shows a dash for missing values and raw text for odd ones", () => {
    expect(formatCell(cell(null, "DECIMAL"))).toBe("—");
    expect(formatCell(cell("", "DECIMAL"))).toBe("—");
    expect(formatCell(cell("n/a", "DECIMAL", "CURR_USD"))).toBe("n/a");
  });

  it("right-aligns number columns", () => {
    expect(isNumericColumn(cell("1", "DECIMAL"))).toBe(true);
    expect(isNumericColumn(cell("1", undefined, "PERCENT"))).toBe(true);
    expect(isNumericColumn(cell("AAPL", "STRING"))).toBe(false);
  });
});
