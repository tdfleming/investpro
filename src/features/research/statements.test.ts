import { describe, expect, it } from "vitest";
import { formatLine, humaniseKey, periodLabel, statementRows, STATEMENT_LINES } from "./statements";
import { period } from "./testData";

describe("statements", () => {
  it("labels periods", () => {
    expect(periodLabel({ period: "Q1", year: 2025, period_type: "QUARTERLY" })).toBe("Q1 2025");
    expect(periodLabel({ period: "FY", year: 2024, period_type: "ANNUAL" })).toBe("FY 2024");
    expect(periodLabel({ period: "Q4", year: 2024, period_type: "ANNUAL" })).toBe("FY 2024");
    expect(periodLabel({ period: "Q2", year: 2025, period_type: "TTM" })).toBe("TTM 2025");
  });

  it("keeps known lines in order, drops empty ones, appends unknown ones", () => {
    const rows = statementRows("income", [
      period({ values: { net_income: "1", revenue: "2", zeta_metric: "3", alpha_metric: "4" } }),
      period({ values: { eps: "0.5" } }),
    ]);
    expect(rows.map((r) => r.key)).toEqual([
      "revenue",
      "net_income",
      "eps",
      "alpha_metric",
      "zeta_metric",
    ]);
    expect(rows[3]?.label).toBe("Alpha metric");
  });

  it("formats money, per-share and share counts from strings", () => {
    expect(formatLine("94930000000", "money", "USD")).toBe("$94.93B");
    expect(formatLine("-2600000000", "money", "USD")).toBe("−$2.60B");
    expect(formatLine("523000", "money", "USD")).toBe("$523,000.00");
    expect(formatLine("94930000000", "money", "EUR")).toBe("94.93B");
    expect(formatLine("1.4", "perShare", "USD")).toBe("$1.40");
    expect(formatLine("1.4", "perShare", "EUR")).toBe("1.40");
    expect(formatLine("15400000000", "shares", "USD")).toBe("15.40B");
    expect(formatLine(undefined, "money", "USD")).toBe("—");
  });

  it("has no duplicate line keys per statement", () => {
    for (const lines of Object.values(STATEMENT_LINES)) {
      const keys = lines.map((l) => l.key);
      expect(new Set(keys).size).toBe(keys.length);
    }
    expect(humaniseKey("free_cash_flow")).toBe("Free cash flow");
  });
});
