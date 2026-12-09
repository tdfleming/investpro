// Stateful screener routes for the local mock (task P5-01/P5-02, docs/TESTING.md §4).
//
//   GET    /v1/screener/catalog            fixed catalog over the seed's equities
//   POST   /v1/screener                    evaluates filters/sorts/columns, pages results
//   GET    /v1/saved-screeners             saved screeners (seeded with one)
//   POST   /v1/saved-screeners             create
//   GET    /v1/saved-screeners/{id}        read
//   PATCH  /v1/saved-screeners/{id}        partial update (absent/null = unchanged, [] clears)
//   PUT    /v1/saved-screeners/{id}        replace (deprecated in the spec)
//   DELETE /v1/saved-screeners/{id}        delete
//
// Saved screeners live in `state.savedScreeners`, created on first use, so
// `/__mock/reset` (which rebuilds the seed state) restores the seeded list.
// Decimals are compared as strings (scaled BigInt), never as floats.

import { Buffer } from "node:buffer";
import { randomUUID } from "node:crypto";

import { INSTRUMENT_IDS } from "./seed.mjs";

/** Extra profile data per seed equity; price/volume/1-day change come from the snapshot. */
const PROFILES = {
  [INSTRUMENT_IDS.AAPL]: {
    sector: "Technology",
    market_cap: "3150000000000",
    beta: "1.20",
    eps: { QUARTER: "1.55", TRAILING_TWELVE_MONTHS: "6.42" },
    consensus_rating: "STRONG_BUY",
    next_earnings_date: "2027-01-29",
    change: { ONE_WEEK: "2.35", ONE_MONTH: "4.10" },
  },
  [INSTRUMENT_IDS.XLE]: {
    sector: "Energy",
    market_cap: "35000000000",
    beta: "0.95",
    eps: { QUARTER: null, TRAILING_TWELVE_MONTHS: null },
    consensus_rating: null,
    next_earnings_date: null,
    change: { ONE_WEEK: "-1.10", ONE_MONTH: "0.75" },
  },
  [INSTRUMENT_IDS.TSLA]: {
    sector: "Consumer Discretionary",
    market_cap: "790000000000",
    beta: "2.05",
    eps: { QUARTER: "0.62", TRAILING_TWELVE_MONTHS: "2.41" },
    consensus_rating: "BUY",
    next_earnings_date: "2027-01-22",
    change: { ONE_WEEK: "-3.80", ONE_MONTH: "6.25" },
  },
  [INSTRUMENT_IDS.GME]: {
    sector: "Consumer Discretionary",
    market_cap: "11000000000",
    beta: "1.45",
    eps: { QUARTER: "0.05", TRAILING_TWELVE_MONTHS: "0.29" },
    consensus_rating: "SELL",
    next_earnings_date: "2026-12-10",
    change: { ONE_WEEK: "12.40", ONE_MONTH: "-8.75" },
  },
  [INSTRUMENT_IDS.NOSH]: {
    sector: "Industrials",
    market_cap: "850000000",
    beta: "0.80",
    eps: { QUARTER: "0.10", TRAILING_TWELVE_MONTHS: "0.38" },
    consensus_rating: "HOLD",
    next_earnings_date: "2027-02-15",
    change: { ONE_WEEK: "-0.85", ONE_MONTH: "1.10" },
  },
  [INSTRUMENT_IDS.PROH]: {
    sector: "Financials",
    market_cap: "420000000",
    beta: "1.10",
    eps: { QUARTER: "-0.04", TRAILING_TWELVE_MONTHS: "-0.12" },
    consensus_rating: "STRONG_SELL",
    next_earnings_date: "2027-03-03",
    change: { ONE_WEEK: "0.40", ONE_MONTH: "-2.20" },
  },
};

const OPERATORS = {
  DECIMAL: [
    "LESS_THAN",
    "LESS_OR_EQUAL",
    "GREATER_THAN",
    "GREATER_OR_EQUAL",
    "EQUAL",
    "BETWEEN",
    "NOT_BETWEEN",
    "IS_NULL",
    "IS_NOT_NULL",
  ],
  INTEGER: [
    "LESS_THAN",
    "LESS_OR_EQUAL",
    "GREATER_THAN",
    "GREATER_OR_EQUAL",
    "EQUAL",
    "BETWEEN",
    "NOT_BETWEEN",
    "IS_NULL",
    "IS_NOT_NULL",
  ],
  STRING: [
    "EQUAL",
    "ONE_OF",
    "REGEX",
    "BEGINS_WITH",
    "ENDS_WITH",
    "CONTAINS",
    "IS_NULL",
    "IS_NOT_NULL",
  ],
  ANALYST_RATING: ["EQUAL", "ONE_OF", "IS_NULL", "IS_NOT_NULL"],
  DATE: [
    "LESS_THAN",
    "LESS_OR_EQUAL",
    "GREATER_THAN",
    "GREATER_OR_EQUAL",
    "EQUAL",
    "BETWEEN",
    "NOT_BETWEEN",
    "IS_NULL",
    "IS_NOT_NULL",
  ],
};

const LOOKBACKS = ["ONE_DAY", "ONE_WEEK", "ONE_MONTH"];
const PERIODS = ["QUARTER", "TRAILING_TWELVE_MONTHS"];
const SUFFIXES = {
  QUARTER: "q",
  TRAILING_TWELVE_MONTHS: "ttm",
  ONE_DAY: "1d",
  ONE_WEEK: "1w",
  ONE_MONTH: "1m",
};

// kinds: index referenced by FIELDS[].kind
const KINDS = [
  {
    category: "PROFILE",
    format: "NONE",
    value_type: "STRING",
    combinations: [{}],
    default_combination: {},
  },
  {
    category: "MARKET_DATA",
    format: "CURRENCY",
    value_type: "DECIMAL",
    combinations: [{}],
    default_combination: {},
  },
  {
    category: "MARKET_DATA",
    format: "COUNT",
    value_type: "INTEGER",
    combinations: [{}],
    default_combination: {},
  },
  {
    category: "MARKET_DATA",
    format: "PERCENT",
    value_type: "DECIMAL",
    combinations: LOOKBACKS.map((lookback) => ({ lookback })),
    default_combination: { lookback: "ONE_DAY" },
  },
  {
    category: "VALUATION",
    format: "RATIO",
    value_type: "DECIMAL",
    combinations: [{}],
    default_combination: {},
  },
  {
    category: "FINANCIALS",
    format: "CURRENCY",
    value_type: "DECIMAL",
    combinations: PERIODS.map((period) => ({ period })),
    default_combination: { period: "TRAILING_TWELVE_MONTHS" },
  },
  {
    category: "ANALYST",
    format: "NONE",
    value_type: "ANALYST_RATING",
    combinations: [{}],
    default_combination: {},
  },
  {
    category: "EVENTS",
    format: "NONE",
    value_type: "DATE",
    combinations: [{}],
    default_combination: {},
  },
];

/** name, display name, description, kind index, value getter (inst, snap, profile, combo). */
const FIELDS = [
  ["symbol", "Symbol", "Trading symbol", 0, (i) => i.symbol],
  ["name", "Name", "Company or fund name", 0, (i) => i.name ?? null],
  ["sector", "Sector", "GICS sector", 0, (_i, _s, p) => p.sector ?? null],
  ["price", "Price", "Last trade price", 1, (_i, s) => s?.last_trade?.price ?? null],
  [
    "volume",
    "Volume",
    "Shares traded today",
    2,
    (_i, s) => (s ? String(s.cumulative_volume) : null),
  ],
  [
    "change_pct",
    "Change (Lookback) %",
    "Price change over the lookback window, in percent",
    3,
    (_i, s, p, c) =>
      (c.lookback ?? "ONE_DAY") === "ONE_DAY"
        ? (s?.session?.change_percent ?? null)
        : (p.change?.[c.lookback] ?? null),
  ],
  [
    "market_cap",
    "Market Cap",
    "Market capitalisation in USD",
    1,
    (_i, _s, p) => p.market_cap ?? null,
  ],
  ["beta", "Beta", "Five-year beta against the S&P 500", 4, (_i, _s, p) => p.beta ?? null],
  [
    "earnings_per_share",
    "Earnings Per Share",
    "Diluted EPS for the period",
    5,
    (_i, _s, p, c) => p.eps?.[c.period ?? "TRAILING_TWELVE_MONTHS"] ?? null,
  ],
  [
    "consensus_rating",
    "Consensus Rating",
    "Analyst consensus",
    6,
    (_i, _s, p) => p.consensus_rating ?? null,
  ],
  [
    "next_earnings_date",
    "Next Earnings Date",
    "Next scheduled earnings report",
    7,
    (_i, _s, p) => p.next_earnings_date ?? null,
  ],
];

const DEFAULT_RESPONSE_FIELDS = [
  "symbol",
  "name",
  "price",
  "change_pct_1d",
  "market_cap",
  "volume",
];
const DEFAULT_PAGE_SIZE = 25;

export function makeCatalog() {
  return {
    default_response_fields: DEFAULT_RESPONSE_FIELDS,
    enums: {
      builtin_variable: [
        "today",
        "start_of_week",
        "start_of_month",
        "start_of_quarter",
        "start_of_year",
      ],
      category: ["PROFILE", "MARKET_DATA", "VALUATION", "FINANCIALS", "ANALYST", "EVENTS"],
      date_unit: ["DAY", "WEEK", "MONTH", "YEAR"],
      format: ["CURRENCY", "PERCENT", "RATIO", "COUNT", "NONE"],
      lookback: LOOKBACKS,
      modifier_op: ["ADD", "SUBTRACT"],
      operator: OPERATORS.DECIMAL.concat([
        "ONE_OF",
        "REGEX",
        "BEGINS_WITH",
        "ENDS_WITH",
        "CONTAINS",
      ]),
      operator_arg: [
        "LEFT_INCLUSIVE",
        "RIGHT_INCLUSIVE",
        "LEFT_EXCLUSIVE",
        "RIGHT_EXCLUSIVE",
        "CASE_INSENSITIVE",
      ],
      period: PERIODS,
      value_type: ["DECIMAL", "INTEGER", "STRING", "ANALYST_RATING", "DATE"],
    },
    fields: {
      name: FIELDS.map((f) => f[0]),
      display_name: FIELDS.map((f) => f[1]),
      description: FIELDS.map((f) => f[2]),
      kind: FIELDS.map((f) => f[3]),
    },
    kinds: KINDS,
    modifiers: [],
    operators_by_value_type: OPERATORS,
    rules: {
      operators:
        "`BETWEEN` and `NOT_BETWEEN` take exactly two `right` values; `ONE_OF` takes one or more; all other operators take exactly one; `IS_NULL` and `IS_NOT_NULL` take none (omit `right`).",
    },
    suffixes: SUFFIXES,
    variables: [{ name: "today", resolves_to: "DATE", description: "The current date." }],
  };
}

// ---- decimal helpers (strings only) ----------------------------------------------------

const SCALE = 12;

/** "12.5" → 12500000000000n (scale 12); null if not a plain decimal. */
function scaled(text) {
  if (typeof text !== "string" && typeof text !== "number") return null;
  const s = String(text).trim();
  const m = /^(-)?(\d+)(?:\.(\d+))?$/.exec(s);
  if (!m) return null;
  const frac = (m[3] ?? "").slice(0, SCALE).padEnd(SCALE, "0");
  const v = BigInt(m[2] + frac);
  return m[1] ? -v : v;
}

class BadLiteral extends Error {}

function cmp(valueType, a, b) {
  if (valueType === "DECIMAL" || valueType === "INTEGER") {
    const x = scaled(a);
    const y = scaled(b);
    if (y === null) throw new BadLiteral(String(b));
    if (x === null) return null;
    return x < y ? -1 : x > y ? 1 : 0;
  }
  if (valueType === "DATE") {
    if (!/^\d{4}-\d{2}-\d{2}$/.test(String(b))) throw new BadLiteral(String(b));
    return a < b ? -1 : a > b ? 1 : 0;
  }
  return a < b ? -1 : a > b ? 1 : 0;
}

const ARITY = {
  IS_NULL: 0,
  IS_NOT_NULL: 0,
  BETWEEN: 2,
  NOT_BETWEEN: 2,
  ONE_OF: "1+",
};

function isoToday() {
  return new Date().toISOString().slice(0, 10);
}

class RequestError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

export function createScreenerRoutes({ getState, envelope, sendJson, sendApiError, readJsonBody }) {
  const fieldIndex = new Map(FIELDS.map((f, i) => [f[0], i]));

  function savedList() {
    const state = getState();
    if (!state.savedScreeners) {
      const now = "2026-12-01T14:30:00Z";
      state.savedScreeners = [
        {
          id: "5c7f1a52-9a3e-4c1b-8f2d-6e0b9d4a7c31",
          name: "Over $10B",
          filters: [
            {
              left: { name: "market_cap" },
              op: { name: "GREATER_OR_EQUAL" },
              right: [{ value: "10000000000" }],
            },
          ],
          sorts: [{ field: { name: "market_cap" }, direction: "DESC" }],
          shared: false,
          created_at: now,
          updated_at: now,
        },
      ];
    }
    return state.savedScreeners;
  }

  function resolveField(ref, where) {
    if (!ref || typeof ref.name !== "string") {
      throw new RequestError(
        422,
        `Failed to deserialize the JSON body: ${where} needs a field name`,
      );
    }
    const i = fieldIndex.get(ref.name);
    if (i === undefined) throw new RequestError(400, `Unknown screener field: ${ref.name}`);
    if (ref.period && ref.lookback) {
      throw new RequestError(
        400,
        `${ref.name}: a field reference carries at most one of period / lookback`,
      );
    }
    const kind = KINDS[FIELDS[i][3]];
    const combo = {};
    if (ref.period) combo.period = ref.period;
    if (ref.lookback) combo.lookback = ref.lookback;
    if (
      (combo.period || combo.lookback) &&
      !kind.combinations.some((c) => c.period === combo.period && c.lookback === combo.lookback)
    ) {
      throw new RequestError(400, `${ref.name}: ${combo.period ?? combo.lookback} is not offered`);
    }
    const effective =
      combo.period || combo.lookback
        ? combo
        : kind.combinations.some((c) => !c.period && !c.lookback)
          ? {}
          : kind.default_combination;
    return { i, kind, combo, effective, explicit: Boolean(combo.period || combo.lookback) };
  }

  function valueOf(field, inst) {
    const state = getState();
    const getter = FIELDS[field.i][4];
    const v = getter(inst, state.snapshots[inst.id], PROFILES[inst.id] ?? {}, field.effective);
    return v === undefined ? null : v;
  }

  function literal(entry, field) {
    if (entry && typeof entry === "object" && entry.variable) {
      const name = entry.variable.name;
      if (name === "today") return isoToday();
      const ref = resolveField(entry.variable, "right[].variable");
      return { ref };
    }
    if (!entry || !("value" in entry) || entry.value === null) {
      throw new RequestError(400, "A right entry needs a value or a variable");
    }
    void field;
    return String(entry.value);
  }

  function compileFilter(f, n) {
    const field = resolveField(f.left, `filters[${n}].left`);
    if (!f.op && (f.right === undefined || f.right === null)) return null; // unenabled
    if (!f.op) throw new RequestError(400, `filters[${n}]: op is required with right`);
    const op = f.op.name;
    const vt = field.kind.value_type;
    if (!OPERATORS[vt].includes(op)) {
      throw new RequestError(400, `filters[${n}]: ${op} is not valid for ${vt} fields`);
    }
    const right = Array.isArray(f.right) ? f.right : [];
    const arity = ARITY[op] ?? 1;
    const ok = arity === "1+" ? right.length >= 1 : right.length === arity;
    if (!ok) throw new RequestError(400, `filters[${n}]: ${op} takes ${arity} value(s)`);
    const vals = right.map((r) => literal(r, field));
    const ci = Array.isArray(f.op.args) && f.op.args.includes("CASE_INSENSITIVE");
    // Validate literal shapes now so a bad request fails even with no rows.
    for (const v of vals) {
      if (
        typeof v === "string" &&
        ["DECIMAL", "INTEGER", "DATE"].includes(vt) &&
        !["REGEX", "BEGINS_WITH", "ENDS_WITH", "CONTAINS"].includes(op)
      ) {
        try {
          cmp(vt, vt === "DATE" ? "2000-01-01" : "0", v);
        } catch {
          throw new RequestError(
            422,
            `Failed to deserialize the JSON body into the target type: invalid digit found in string (filters[${n}])`,
          );
        }
      }
    }
    return (inst) => {
      const a = valueOf(field, inst);
      const resolved = vals.map((v) => (typeof v === "object" ? valueOf(v.ref, inst) : v));
      const norm = (s) => (ci && typeof s === "string" ? s.toLowerCase() : s);
      switch (op) {
        case "IS_NULL":
          return a === null;
        case "IS_NOT_NULL":
          return a !== null;
      }
      if (a === null || resolved.some((v) => v === null)) return false;
      const c = (b) => cmp(vt, a, b);
      switch (op) {
        case "LESS_THAN":
          return c(resolved[0]) < 0;
        case "LESS_OR_EQUAL":
          return c(resolved[0]) <= 0;
        case "GREATER_THAN":
          return c(resolved[0]) > 0;
        case "GREATER_OR_EQUAL":
          return c(resolved[0]) >= 0;
        case "EQUAL":
          return vt === "STRING" || vt === "ANALYST_RATING"
            ? norm(a) === norm(resolved[0])
            : c(resolved[0]) === 0;
        case "BETWEEN":
          return c(resolved[0]) >= 0 && c(resolved[1]) <= 0;
        case "NOT_BETWEEN":
          return c(resolved[0]) < 0 || c(resolved[1]) > 0;
        case "ONE_OF":
          return resolved.some((v) => norm(a) === norm(v));
        case "BEGINS_WITH":
          return norm(a).startsWith(norm(resolved[0]));
        case "ENDS_WITH":
          return norm(a).endsWith(norm(resolved[0]));
        case "CONTAINS":
          return norm(a).includes(norm(resolved[0]));
        case "REGEX":
          try {
            return new RegExp(resolved[0], ci ? "i" : "").test(a);
          } catch {
            return false;
          }
        default:
          return false;
      }
    };
  }

  function column(fieldRef, inst) {
    const f = resolveField(fieldRef, "columns[]");
    const [name, display] = FIELDS[f.i];
    const suffixToken = f.explicit ? (f.combo.period ?? f.combo.lookback) : null;
    const ref = { name, value_type: f.kind.value_type };
    if (f.explicit && f.combo.period) ref.period = f.combo.period;
    if (f.explicit && f.combo.lookback) ref.lookback = f.combo.lookback;
    const col = {
      field: ref,
      name: suffixToken ? `${display} (${SUFFIXES[suffixToken]})` : display,
      value: valueOf(f, inst),
    };
    if (f.kind.format === "CURRENCY") col.type = "CURR_USD";
    if (f.kind.format === "PERCENT") col.type = "PERCENT";
    return col;
  }

  /** "change_pct_1d" → { name: "change_pct", lookback: "ONE_DAY" }. */
  function decodeApiName(apiName) {
    for (const [token, suffix] of Object.entries(SUFFIXES)) {
      if (apiName.endsWith(`_${suffix}`)) {
        const name = apiName.slice(0, -(suffix.length + 1));
        if (fieldIndex.has(name)) {
          return PERIODS.includes(token) ? { name, period: token } : { name, lookback: token };
        }
      }
    }
    return { name: apiName };
  }

  function encodeToken(offset, limit) {
    return Buffer.from(JSON.stringify({ offset, limit })).toString("base64url");
  }

  function decodeToken(token) {
    try {
      const v = JSON.parse(Buffer.from(String(token), "base64url").toString("utf8"));
      if (
        Number.isSafeInteger(v.offset) &&
        Number.isSafeInteger(v.limit) &&
        v.offset >= 0 &&
        v.limit > 0
      ) {
        return v;
      }
    } catch {
      // fall through
    }
    throw new RequestError(400, "Invalid page_token");
  }

  function search(body) {
    const state = getState();
    const filters = Array.isArray(body.filters) ? body.filters : [];
    const preds = filters.map(compileFilter).filter(Boolean);
    const universe = state.instruments.filter((i) => i.instrument_type !== "OPTION");
    let rows = universe.filter((inst) => preds.every((p) => p(inst)));

    const sorts = Array.isArray(body.sorts) ? body.sorts : [];
    const sortFields = sorts.map((s, n) => ({
      f: resolveField(s.field, `sorts[${n}].field`),
      dir: s.direction === "ASC" ? 1 : -1,
    }));
    if (sortFields.length > 0) {
      rows = [...rows].sort((x, y) => {
        for (const { f, dir } of sortFields) {
          const a = valueOf(f, x);
          const b = valueOf(f, y);
          if (a === b) continue;
          if (a === null) return 1;
          if (b === null) return -1;
          const c =
            f.kind.value_type === "DECIMAL" || f.kind.value_type === "INTEGER"
              ? cmp(f.kind.value_type, a, b)
              : body.sort_case_sensitive
                ? a < b
                  ? -1
                  : 1
                : a.toLowerCase() < b.toLowerCase()
                  ? -1
                  : 1;
          if (c !== 0) return c * dir;
        }
        return 0;
      });
    }

    const columns =
      Array.isArray(body.columns) && body.columns.length > 0
        ? body.columns
        : DEFAULT_RESPONSE_FIELDS.map(decodeApiName);
    // Validate column references even when no row matches.
    for (const c of columns) resolveField(c, "columns[]");

    let offset = 0;
    let limit = DEFAULT_PAGE_SIZE;
    if (body.page_token) {
      ({ offset, limit } = decodeToken(body.page_token));
    } else if (body.page_size !== undefined && body.page_size !== null) {
      if (!Number.isSafeInteger(body.page_size) || body.page_size < 1) {
        throw new RequestError(400, "page_size must be at least 1");
      }
      limit = body.page_size;
    }
    const page = rows.slice(offset, offset + limit);
    const data = page.map((inst) => [
      { field: { name: "instrument_id" }, name: "Instrument ID", value: inst.id },
      ...columns.map((c) => column(c, inst)),
    ]);
    const next = offset + limit < rows.length ? encodeToken(offset + limit, limit) : null;
    return {
      data,
      metadata: {
        total_items: rows.length,
        total_pages: Math.max(1, Math.ceil(rows.length / limit)),
        page_number: Math.floor(offset / limit) + 1,
        next_page_token: next,
      },
    };
  }

  // ---- saved screeners ----

  const PATCH_KEYS = ["name", "columns", "filters", "sorts", "shared"];

  function validateParts(body) {
    for (const [n, f] of (Array.isArray(body.filters) ? body.filters : []).entries()) {
      compileFilter(f, n);
    }
    for (const [n, s] of (Array.isArray(body.sorts) ? body.sorts : []).entries()) {
      resolveField(s?.field, `sorts[${n}].field`);
    }
    for (const c of Array.isArray(body.columns) ? body.columns : []) resolveField(c, "columns[]");
  }

  function makeEntry(body, base) {
    const now = new Date().toISOString();
    const entry = {
      id: base?.id ?? randomUUID(),
      name: body.name,
      filters: Array.isArray(body.filters) ? body.filters : [],
      shared: body.shared ?? base?.shared ?? false,
      created_at: base?.created_at ?? now,
      updated_at: now,
    };
    if (Array.isArray(body.columns) && body.columns.length > 0) entry.columns = body.columns;
    if (Array.isArray(body.sorts) && body.sorts.length > 0) entry.sorts = body.sorts;
    return entry;
  }

  async function body(req) {
    try {
      const b = await readJsonBody(req);
      if (b === null || typeof b !== "object" || Array.isArray(b)) {
        throw new RequestError(400, "Failed to parse the request body as JSON");
      }
      return b;
    } catch (e) {
      if (e instanceof RequestError) throw e;
      throw new RequestError(400, "Failed to parse the request body as JSON");
    }
  }

  async function handleSaved(method, segs, req, res) {
    const list = savedList();
    if (segs.length === 2) {
      if (method === "GET") {
        sendJson(res, 200, envelope(list));
        return;
      }
      if (method === "POST") {
        const b = await body(req);
        if (typeof b.name !== "string" || b.name.trim() === "") {
          throw new RequestError(400, "name cannot be empty");
        }
        validateParts(b);
        const entry = makeEntry(b);
        list.push(entry);
        sendJson(res, 200, envelope(entry));
        return;
      }
    }
    if (segs.length === 3) {
      const id = decodeURIComponent(segs[2]);
      if (!/^[0-9a-f-]{32,36}$/i.test(id)) {
        throw new RequestError(
          400,
          `Cannot parse \`screener_id\` with value \`${id}\`: UUID parsing failed`,
        );
      }
      const idx = list.findIndex((s) => s.id === id);
      if (idx === -1) throw new RequestError(404, "Screener not found");
      const current = list[idx];
      if (method === "GET") {
        sendJson(res, 200, envelope(current));
        return;
      }
      if (method === "DELETE") {
        list.splice(idx, 1);
        sendJson(res, 200, envelope(null));
        return;
      }
      if (method === "PUT") {
        const b = await body(req);
        if (typeof b.name !== "string" || b.name.trim() === "") {
          throw new RequestError(400, "name cannot be empty");
        }
        validateParts(b);
        list[idx] = makeEntry(b, current);
        sendJson(res, 200, envelope(list[idx]));
        return;
      }
      if (method === "PATCH") {
        const b = await body(req);
        const unknown = Object.keys(b).filter((k) => !PATCH_KEYS.includes(k));
        if (unknown.length > 0) {
          throw new RequestError(
            422,
            `Failed to deserialize the JSON body into the target type: unknown field \`${unknown[0]}\`, expected one of \`name\`, \`columns\`, \`filters\`, \`sorts\`, \`shared\``,
          );
        }
        if (b.name === "") throw new RequestError(400, "name cannot be empty");
        validateParts(b);
        const next = { ...current, updated_at: new Date().toISOString() };
        if (typeof b.name === "string") next.name = b.name;
        if (typeof b.shared === "boolean") next.shared = b.shared;
        if (Array.isArray(b.filters)) next.filters = b.filters;
        for (const key of ["columns", "sorts"]) {
          if (Array.isArray(b[key])) {
            if (b[key].length === 0) delete next[key];
            else next[key] = b[key];
          }
        }
        list[idx] = next;
        sendJson(res, 200, envelope(next));
        return;
      }
    }
    throw new RequestError(404, `Unknown saved-screener route: ${method} /${segs.join("/")}`);
  }

  async function handleAsync(method, segs, req, res) {
    try {
      if (
        segs[1] === "screener" &&
        segs.length === 3 &&
        segs[2] === "catalog" &&
        method === "GET"
      ) {
        sendJson(res, 200, envelope(makeCatalog()));
        return;
      }
      if (segs[1] === "screener" && segs.length === 2 && method === "POST") {
        const b = await body(req);
        const { data, metadata } = search(b);
        const env = envelope(data);
        env.metadata = { ...env.metadata, ...metadata };
        sendJson(res, 200, env);
        return;
      }
      if (segs[1] === "saved-screeners") {
        await handleSaved(method, segs, req, res);
        return;
      }
      throw new RequestError(404, `Unknown screener route: ${method} /${segs.join("/")}`);
    } catch (e) {
      if (e instanceof RequestError) {
        sendApiError(res, e.status, e.message);
      } else if (e instanceof BadLiteral) {
        sendApiError(
          res,
          422,
          "Failed to deserialize the JSON body into the target type: invalid digit found in string",
        );
      } else {
        sendApiError(
          res,
          500,
          `Mock screener error: ${e instanceof Error ? e.message : String(e)}`,
        );
      }
    }
  }

  return {
    /** True when the route is a screener route (handled asynchronously). */
    handle(method, segs, req, res) {
      if (segs[0] !== "v1") return false;
      if (segs[1] !== "screener" && segs[1] !== "saved-screeners") return false;
      void handleAsync(method, segs, req, res);
      return true;
    },
  };
}
