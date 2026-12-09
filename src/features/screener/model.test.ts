import { describe, expect, it } from "vitest";
import {
  catalogInfo,
  comboOptions,
  literalError,
  loadScreener,
  newRow,
  isKnownOperator,
  operatorsFor,
  rowError,
  rowsToFilters,
  serverRowErrors,
  variableText,
  withField,
  withOperator,
  type BuilderRow,
} from "./model";
import { CATALOG } from "./testData";

const info = catalogInfo(CATALOG);
const field = (name: string) => {
  const f = info.byName.get(name);
  if (!f) throw new Error(name);
  return f;
};

describe("catalogInfo", () => {
  it("reads the struct-of-arrays into typed fields", () => {
    expect(info.fields).toHaveLength(9);
    expect(field("market_cap")).toMatchObject({
      displayName: "Market Cap",
      valueType: "DECIMAL",
      format: "CURRENCY",
      category: "MARKET_DATA",
    });
    expect(info.builtinVariables.has("today")).toBe(true);
    expect(info.caseInsensitive).toBe(true);
  });

  it("drops fields whose kind index is out of range and cuts to the shortest array", () => {
    const odd = catalogInfo({
      ...CATALOG,
      fields: {
        name: ["a", "b", "c"],
        display_name: ["A", "B"],
        description: ["", ""],
        kind: [0, 99],
      },
    });
    expect(odd.fields.map((f) => f.name)).toEqual(["a"]);
  });
});

describe("operators and combinations", () => {
  it("offers the catalog's operators for the value type, in order", () => {
    expect(operatorsFor(info, field("symbol"))).toEqual(["EQUAL", "ONE_OF", "CONTAINS", "IS_NULL"]);
    expect(operatorsFor(info, field("consensus_rating"))).toEqual(["EQUAL", "ONE_OF"]);
  });

  it("skips operators it doesn't know", () => {
    const i = catalogInfo({ ...CATALOG, operators_by_value_type: { STRING: ["EQUAL", "FROB"] } });
    expect(operatorsFor(i, i.byName.get("symbol") ?? field("symbol"))).toEqual(["EQUAL"]);
  });

  it("offers nothing for a value type the catalog lists no operators for", () => {
    const i = catalogInfo({ ...CATALOG, operators_by_value_type: { STRING: ["EQUAL"] } });
    expect(operatorsFor(i, i.byName.get("price") ?? field("price"))).toEqual([]);
  });

  it("matches only the builder's own operator names (no prototype keys)", () => {
    const i = catalogInfo({
      ...CATALOG,
      operators_by_value_type: { STRING: ["toString", "__proto__", "constructor", "EQUAL"] },
    });
    expect(operatorsFor(i, i.byName.get("symbol") ?? field("symbol"))).toEqual(["EQUAL"]);
    expect(isKnownOperator("hasOwnProperty")).toBe(false);
    expect(isKnownOperator("BETWEEN")).toBe(true);
  });

  it("offers period/lookback choices only when there is one to make", () => {
    expect(comboOptions(field("price"))).toEqual([]);
    expect(comboOptions(field("change_pct"))).toEqual([
      { value: "", label: "Default (1 day)" },
      { value: "lookback:ONE_DAY", label: "1 day" },
      { value: "lookback:ONE_WEEK", label: "1 week" },
    ]);
    expect(comboOptions(field("earnings_per_share"))[2]).toEqual({
      value: "period:TRAILING_TWELVE_MONTHS",
      label: "Trailing 12 months",
    });
  });
});

describe("rows ↔ filters", () => {
  it("builds spec filters with string literals exactly as typed", () => {
    let r = withField(newRow(), info, "market_cap");
    expect(r.op).toBe("GREATER_OR_EQUAL");
    r = { ...r, values: [{ kind: "literal", text: "1000000000" }] };
    let between = withOperator(withField(newRow(), info, "price"), "BETWEEN");
    between = {
      ...between,
      values: [
        { kind: "literal", text: "1" },
        { kind: "literal", text: "100.50" },
      ],
    };
    const eps: BuilderRow = {
      ...withField(newRow(), info, "earnings_per_share"),
      combo: "period:QUARTER",
      values: [{ kind: "literal", text: "0.5" }],
    };
    const empty = withOperator(withField(newRow(), info, "market_cap"), "IS_NULL");
    const sym: BuilderRow = {
      ...withField(newRow(), info, "symbol"),
      op: "CONTAINS",
      args: ["CASE_INSENSITIVE"],
      values: [{ kind: "literal", text: "  tsla " }],
    };
    expect(rowsToFilters([r, between, eps, empty, sym, newRow()])).toEqual([
      {
        left: { name: "market_cap" },
        op: { name: "GREATER_OR_EQUAL" },
        right: [{ value: "1000000000" }],
      },
      {
        left: { name: "price" },
        op: { name: "BETWEEN" },
        right: [{ value: "1" }, { value: "100.50" }],
      },
      {
        left: { name: "earnings_per_share", period: "QUARTER" },
        op: { name: "GREATER_OR_EQUAL" },
        right: [{ value: "0.5" }],
      },
      { left: { name: "market_cap" }, op: { name: "IS_NULL" } },
      {
        left: { name: "symbol" },
        op: { name: "CONTAINS", args: ["CASE_INSENSITIVE"] },
        right: [{ value: "  tsla " }],
      },
    ]);
  });

  it("keeps values that still fit when the operator changes", () => {
    const r = {
      ...withField(newRow(), info, "price"),
      values: [{ kind: "literal" as const, text: "5" }],
    };
    expect(withOperator(r, "BETWEEN").values).toEqual([
      { kind: "literal", text: "5" },
      { kind: "literal", text: "" },
    ]);
    expect(withOperator(r, "IS_NULL").values).toEqual([]);
    expect(withOperator(withOperator(r, "BETWEEN"), "LESS_THAN").values).toEqual([
      { kind: "literal", text: "5" },
    ]);
  });
});

describe("validation", () => {
  it("checks literals by value type without converting them", () => {
    expect(literalError("DECIMAL", "EQUAL", "1000000000.25")).toBeNull();
    expect(literalError("DECIMAL", "EQUAL", "-3")).toBeNull();
    expect(literalError("DECIMAL", "EQUAL", "1e9")).toBe("Enter a number.");
    expect(literalError("DECIMAL", "EQUAL", "1,000")).toBe("Enter a number.");
    expect(literalError("DECIMAL", "EQUAL", " 1")).toBe("Enter a number.");
    expect(literalError("INTEGER", "EQUAL", "1.5")).toBe("Enter a whole number.");
    expect(literalError("DATE", "LESS_THAN", "2026-12-31")).toBeNull();
    expect(literalError("DATE", "LESS_THAN", "12/31/2026")).toBe("Enter a date (YYYY-MM-DD).");
    expect(literalError("DECIMAL", "CONTAINS", "abc")).toBeNull();
    expect(literalError("STRING", "EQUAL", "")).toBe("Enter a value.");
  });

  it("reports the first problem per row", () => {
    expect(rowError(newRow(), info)).toBe("Choose a field.");
    const r = withField(newRow(), info, "market_cap");
    expect(rowError(r, info)).toBe("Enter a value.");
    expect(rowError({ ...r, values: [{ kind: "literal", text: "big" }] }, info)).toBe(
      "Enter a number.",
    );
    expect(rowError({ ...r, values: [{ kind: "literal", text: "5" }] }, info)).toBeNull();
    expect(rowError({ ...r, op: "" }, info)).toBeNull();
  });

  it("maps Rust validation details back to rows", () => {
    expect(
      serverRowErrors({ "filters.2": "Enter a number.", sorts: "x", "filters.0": "Unknown." }),
    ).toEqual(
      new Map([
        [2, "Enter a number."],
        [0, "Unknown."],
      ]),
    );
    expect(serverRowErrors(undefined).size).toBe(0);
  });
});

describe("loadScreener (saved screeners and Omni OPEN_SCREENER)", () => {
  it("loads the spec's OpenScreenerAction example and lists what it ignored", () => {
    const loaded = loadScreener(
      {
        filters: [
          { left: { name: "sector" }, op: { name: "EQUAL" }, right: [{ value: "Technology" }] },
          {
            left: { name: "market_cap" },
            op: { name: "GREATER_OR_EQUAL" },
            right: [{ value: "10000000000" }],
          },
          {
            left: { name: "dividend_yield" },
            op: { name: "GREATER_THAN" },
            right: [{ value: "1" }],
          },
          { left: { name: "price" }, op: { name: "REGEX" }, right: [{ value: "1" }] },
          { left: { name: "price" }, op: { name: "BETWEEN" }, right: [{ value: "1" }] },
          { left: { name: "price" }, op: { name: "EQUAL" }, right: [{ value: 5 }] },
          {
            left: { name: "earnings_per_share", period: "ANNUAL" },
            op: { name: "EQUAL" },
            right: [{ value: "1" }],
          },
          { left: { name: "symbol" } },
          "junk",
        ],
        sorts: [
          { direction: "DESC", field: { name: "market_cap" } },
          { field: { name: "nope" } },
          { direction: "UP", field: { name: "price" } },
        ],
        columns: [{ name: "symbol" }, { name: "nope" }],
        page_size: 25,
        item_id: "x",
        surprise: true,
      },
      info,
    );
    expect(loaded.rows.map((r) => [r.field, r.op, r.values])).toEqual([
      ["sector", "EQUAL", [{ kind: "literal", text: "Technology" }]],
      ["market_cap", "GREATER_OR_EQUAL", [{ kind: "literal", text: "10000000000" }]],
      ["symbol", "", []],
    ]);
    expect(loaded.sorts).toEqual([{ field: { name: "market_cap" }, direction: "DESC" }]);
    expect(loaded.columns).toEqual([{ name: "symbol" }]);
    expect(loaded.ignored).toEqual([
      'Option "surprise" isn\'t supported.',
      "Filter on dividend_yield (not a screener field).",
      "Filter on Price (operator Matches pattern isn't available).",
      "Filter on Price (wrong number of values).",
      "Filter on Price (a value couldn't be read).",
      "Filter on Earnings Per Share (Annual isn't offered).",
      "Filter on a malformed filter.",
      "Sort by nope (not a screener field).",
      "Sort by price (direction UP).",
      "Column nope (not a screener field).",
    ]);
  });

  it("keeps variables and their modifiers unchanged", () => {
    const loaded = loadScreener(
      {
        filters: [
          {
            left: { name: "next_earnings_date" },
            op: { name: "GREATER_OR_EQUAL" },
            right: [
              { variable: { name: "today", modifier: { name: "SUBTRACT", args: [30, "DAY"] } } },
            ],
          },
        ],
      },
      info,
    );
    expect(loaded.ignored).toEqual([]);
    const v = loaded.rows[0].values[0];
    expect(v.kind).toBe("variable");
    if (v.kind === "variable") expect(variableText(v.variable, info)).toBe("today − 30 day");
    expect(rowsToFilters(loaded.rows)[0].right).toEqual([
      { variable: { name: "today", modifier: { name: "SUBTRACT", args: [30, "DAY"] } } },
    ]);
  });

  it("never throws on garbage", () => {
    expect(loadScreener(null, info).ignored).toEqual(["The screener couldn't be read."]);
    expect(loadScreener({ filters: "x" }, info).ignored).toEqual(["The filters couldn't be read."]);
  });
});
