// Screener builder model (tasks P5-01, P5-02): catalog → field list, builder rows ↔ spec
// filters, and a defensive loader for saved screeners and Omni OPEN_SCREENER actions.
//
// Values stay strings throughout (CLAUDE.md rule 3): literals are checked with regular
// expressions only, never converted to numbers. Rust re-checks everything against the
// catalog before sending (it is authoritative); these checks only give early feedback.

import type {
  ScreenerCatalog,
  ScreenerCombination,
  ScreenerFieldRef,
  ScreenerFilter,
  ScreenerFilterValue,
  ScreenerSort,
  ScreenerVariable,
} from "../../lib/types";

// ---- Catalog --------------------------------------------------------------------------

export type CatalogField = {
  name: string;
  displayName: string;
  description: string;
  category: string;
  format: string;
  valueType: string;
  combinations: ScreenerCombination[];
  defaultCombination: ScreenerCombination;
};

export type CatalogInfo = {
  fields: CatalogField[];
  byName: Map<string, CatalogField>;
  operatorsByValueType: Partial<Record<string, string[]>>;
  builtinVariables: Set<string>;
  suffixes: Partial<Record<string, string>>;
  caseInsensitive: boolean;
};

/** Reads the struct-of-arrays catalog into a field list (sorted by category, then name). */
export function catalogInfo(c: ScreenerCatalog): CatalogInfo {
  const n = Math.min(
    c.fields.name.length,
    c.fields.kind.length,
    c.fields.display_name.length,
    c.fields.description.length,
  );
  const fields: CatalogField[] = [];
  for (let i = 0; i < n; i += 1) {
    const kind = c.kinds[c.fields.kind[i]];
    if (!kind) continue;
    fields.push({
      name: c.fields.name[i],
      displayName: c.fields.display_name[i] || c.fields.name[i],
      description: c.fields.description[i] ?? "",
      category: kind.category,
      format: kind.format,
      valueType: kind.value_type,
      combinations: kind.combinations ?? [],
      defaultCombination: kind.default_combination ?? {},
    });
  }
  fields.sort(
    (a, b) => a.category.localeCompare(b.category) || a.displayName.localeCompare(b.displayName),
  );
  const builtin = new Set<string>([
    ...(c.enums.builtin_variable ?? []),
    ...(c.variables ?? []).map((v) => v.name),
  ]);
  return {
    fields,
    byName: new Map(fields.map((f) => [f.name, f])),
    operatorsByValueType: c.operators_by_value_type ?? {},
    builtinVariables: builtin,
    suffixes: c.suffixes ?? {},
    caseInsensitive: (c.enums.operator_arg ?? []).includes("CASE_INSENSITIVE"),
  };
}

// ---- Operators ------------------------------------------------------------------------

export type Arity = 0 | 1 | 2 | "many";

/** Operators the builder knows, with how many values each takes (catalog `rules`). */
export const OPERATORS: Record<string, { label: string; arity: Arity }> = {
  LESS_THAN: { label: "Less than", arity: 1 },
  LESS_OR_EQUAL: { label: "At most", arity: 1 },
  GREATER_THAN: { label: "Greater than", arity: 1 },
  GREATER_OR_EQUAL: { label: "At least", arity: 1 },
  EQUAL: { label: "Equals", arity: 1 },
  BETWEEN: { label: "Between", arity: 2 },
  NOT_BETWEEN: { label: "Not between", arity: 2 },
  ONE_OF: { label: "One of", arity: "many" },
  REGEX: { label: "Matches pattern", arity: 1 },
  BEGINS_WITH: { label: "Begins with", arity: 1 },
  ENDS_WITH: { label: "Ends with", arity: 1 },
  CONTAINS: { label: "Contains", arity: 1 },
  IS_NULL: { label: "Is empty", arity: 0 },
  IS_NOT_NULL: { label: "Is not empty", arity: 0 },
};

const TEXT_OPERATORS = new Set(["REGEX", "BEGINS_WITH", "ENDS_WITH", "CONTAINS"]);

/**
 * True when the builder knows `op`. An own-property check (`Object.hasOwn` semantics; the
 * ES2020 lib this project targets doesn't type `Object.hasOwn`), so names like
 * `"toString"` or `"__proto__"` from a catalog or an Omni action never match.
 */
export function isKnownOperator(op: string): boolean {
  return Object.prototype.hasOwnProperty.call(OPERATORS, op);
}

/**
 * Operators offered for a field: the catalog's for its value type, in its order, that the
 * builder knows. A value type the catalog lists no operators for gets none (Rust refuses
 * such a filter too), so the field can only be "Not applied".
 */
export function operatorsFor(info: CatalogInfo, field: CatalogField): string[] {
  const listed = info.operatorsByValueType[field.valueType] ?? [];
  return listed.filter(isKnownOperator);
}

export function arityOf(op: string): Arity {
  return (isKnownOperator(op) ? OPERATORS[op]?.arity : undefined) ?? 1;
}

export function isTextOperator(op: string): boolean {
  return TEXT_OPERATORS.has(op);
}

// ---- Combinations (period / lookback) -------------------------------------------------

const PERIOD_LABELS: Record<string, string> = {
  QUARTER: "Quarterly",
  TRAILING_TWELVE_MONTHS: "Trailing 12 months",
  ANNUAL: "Annual",
};

const LOOKBACK_LABELS: Record<string, string> = {
  ONE_DAY: "1 day",
  ONE_WEEK: "1 week",
  ONE_MONTH: "1 month",
  THREE_MONTHS: "3 months",
  SIX_MONTHS: "6 months",
  YEAR_TO_DATE: "Year to date",
  ONE_YEAR: "1 year",
};

/** `""` for the empty combination, else `period:QUARTER` / `lookback:ONE_WEEK`. */
export function comboKey(c: { period?: string | null; lookback?: string | null }): string {
  if (c.period) return `period:${c.period}`;
  if (c.lookback) return `lookback:${c.lookback}`;
  return "";
}

export function comboFromKey(key: string): { period?: string; lookback?: string } {
  if (key.startsWith("period:")) return { period: key.slice(7) };
  if (key.startsWith("lookback:")) return { lookback: key.slice(9) };
  return {};
}

function humanise(token: string): string {
  const s = token.toLowerCase().replace(/_/g, " ");
  return s.charAt(0).toUpperCase() + s.slice(1);
}

export function comboLabel(c: ScreenerCombination): string {
  if (c.period) return PERIOD_LABELS[c.period] ?? humanise(c.period);
  if (c.lookback) return LOOKBACK_LABELS[c.lookback] ?? humanise(c.lookback);
  return "Current";
}

/** Period/lookback choices for a field; empty when it has nothing to choose. */
export function comboOptions(field: CatalogField): { value: string; label: string }[] {
  const opts = field.combinations.map((c) => ({ value: comboKey(c), label: comboLabel(c) }));
  if (opts.length === 0 || (opts.length === 1 && opts[0].value === "")) return [];
  if (!opts.some((o) => o.value === "")) {
    opts.unshift({ value: "", label: `Default (${comboLabel(field.defaultCombination)})` });
  }
  return opts;
}

// ---- Builder rows ---------------------------------------------------------------------

export type RowValue =
  { kind: "literal"; text: string } | { kind: "variable"; variable: ScreenerVariable };

export type BuilderRow = {
  /** Local React key. */
  id: string;
  /** Base field name; `""` until one is chosen. */
  field: string;
  /** `comboKey` of the chosen period/lookback (`""` = bare reference). */
  combo: string;
  /** Operator; `""` = an unenabled filter (kept, not applied). */
  op: string;
  /** Operator args passed through (e.g. `CASE_INSENSITIVE`). */
  args: string[];
  values: RowValue[];
};

let nextId = 0;
export function rowId(): string {
  nextId += 1;
  return `row-${nextId}`;
}

const emptyValues = (op: string): RowValue[] => {
  const a = arityOf(op);
  const n = a === "many" ? 1 : a;
  return Array.from({ length: n }, () => ({ kind: "literal", text: "" }));
};

export function newRow(): BuilderRow {
  return { id: rowId(), field: "", combo: "", op: "", args: [], values: [] };
}

/** Picks a field: default operator, empty values for it. */
export function withField(row: BuilderRow, info: CatalogInfo, name: string): BuilderRow {
  const field = info.byName.get(name);
  if (!field) return { ...row, field: "", combo: "", op: "", args: [], values: [] };
  const op = operatorsFor(info, field)[0] ?? "";
  return { ...row, field: name, combo: "", op, args: [], values: emptyValues(op) };
}

/** Changes the operator, keeping values that still fit. */
export function withOperator(row: BuilderRow, op: string): BuilderRow {
  const a = arityOf(op);
  let values = row.values;
  if (a === 0) values = [];
  else if (a === "many") values = values.length > 0 ? values : emptyValues(op);
  else {
    values = values.slice(0, a);
    while (values.length < a) values = [...values, { kind: "literal", text: "" }];
  }
  const args = TEXT_OPERATORS.has(op) || op === "EQUAL" || op === "ONE_OF" ? row.args : [];
  return { ...row, op, values, args };
}

/** The spec filter for a row (rows without a field are skipped by the caller). */
export function rowToFilter(row: BuilderRow): ScreenerFilter {
  const left: ScreenerFieldRef = { name: row.field, ...comboFromKey(row.combo) };
  if (row.op === "") return { left };
  const op = row.args.length > 0 ? { name: row.op, args: row.args } : { name: row.op };
  if (arityOf(row.op) === 0) return { left, op };
  const right: ScreenerFilterValue[] = row.values.map((v) =>
    v.kind === "literal" ? { value: v.text } : { variable: v.variable },
  );
  return { left, op, right };
}

export function rowsToFilters(rows: readonly BuilderRow[]): ScreenerFilter[] {
  return rows.filter((r) => r.field !== "").map(rowToFilter);
}

// ---- Validation (feedback only; Rust is authoritative) --------------------------------

const PLAIN_DECIMAL = /^-?\d+(\.\d+)?$/;
const PLAIN_INTEGER = /^-?\d+$/;
const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/;

/** Message for one literal, or null when it looks fine. */
export function literalError(valueType: string, op: string, text: string): string | null {
  if (text === "") return "Enter a value.";
  if (text.length > 256) return "That value is too long.";
  if (TEXT_OPERATORS.has(op)) return null;
  switch (valueType) {
    case "DECIMAL":
      return PLAIN_DECIMAL.test(text) ? null : "Enter a number.";
    case "INTEGER":
      return PLAIN_INTEGER.test(text) || /^-?\d+\.0+$/.test(text) ? null : "Enter a whole number.";
    case "DATE":
      return ISO_DATE.test(text) ? null : "Enter a date (YYYY-MM-DD).";
    default:
      return null;
  }
}

/** Message for a row, or null. */
export function rowError(row: BuilderRow, info: CatalogInfo): string | null {
  if (row.field === "") return "Choose a field.";
  const field = info.byName.get(row.field);
  if (!field) return `${row.field} isn't a screener field.`;
  if (row.op === "") return null;
  const a = arityOf(row.op);
  if (a === "many" && row.values.length === 0) return "Enter at least one value.";
  for (const v of row.values) {
    if (v.kind === "literal") {
      const e = literalError(field.valueType, row.op, v.text);
      if (e) return e;
    }
  }
  return null;
}

/** Row index → message, for every row with a problem. */
export function rowErrors(rows: readonly BuilderRow[], info: CatalogInfo): Map<number, string> {
  const out = new Map<number, string>();
  rows.forEach((r, i) => {
    const e = rowError(r, info);
    if (e) out.set(i, e);
  });
  return out;
}

/** Maps Rust `validation` details (`filters.<i>`) back to row indexes. */
export function serverRowErrors(details: Record<string, string> | undefined): Map<number, string> {
  const out = new Map<number, string>();
  for (const [key, message] of Object.entries(details ?? {})) {
    const m = /^filters\.(\d+)$/.exec(key);
    if (m) out.set(Number.parseInt(m[1], 10), message);
  }
  return out;
}

// ---- Loading saved screeners and Omni actions -----------------------------------------

export type LoadedScreener = {
  rows: BuilderRow[];
  sorts: ScreenerSort[];
  /** `undefined` = the default column set. */
  columns: ScreenerFieldRef[] | undefined;
  /** Parts that couldn't be loaded, as short sentences. */
  ignored: string[];
};

type Obj = Record<string, unknown>;
const isObj = (v: unknown): v is Obj => typeof v === "object" && v !== null && !Array.isArray(v);
const optStr = (v: unknown): v is string | null | undefined =>
  v === undefined || v === null || typeof v === "string";

/** Known keys of `OpenScreenerAction` / `ScreenerEntry` (others are reported as ignored). */
const ACTION_KEYS = new Set([
  "filters",
  "sorts",
  "columns",
  "page_size",
  "item_id",
  // ScreenerEntry
  "id",
  "name",
  "shared",
  "created_at",
  "updated_at",
]);

function fieldRefOf(v: unknown, info: CatalogInfo): ScreenerFieldRef | string {
  if (!isObj(v) || typeof v.name !== "string" || !optStr(v.period) || !optStr(v.lookback)) {
    return "a malformed field";
  }
  const field = info.byName.get(v.name);
  if (!field) return `${v.name} (not a screener field)`;
  if (v.period && v.lookback) return `${field.displayName} (period and lookback together)`;
  const ref: ScreenerFieldRef = { name: v.name };
  if (v.period) ref.period = v.period;
  if (v.lookback) ref.lookback = v.lookback;
  if (
    (ref.period || ref.lookback) &&
    !field.combinations.some((c) => comboKey(c) === comboKey(ref))
  ) {
    return `${field.displayName} (${comboLabel(ref)} isn't offered)`;
  }
  return ref;
}

function valueOf(v: unknown, info: CatalogInfo): RowValue | null {
  if (!isObj(v)) return null;
  const hasValue = v.value !== undefined && v.value !== null;
  const hasVar = v.variable !== undefined && v.variable !== null;
  if (hasValue === hasVar) return null;
  if (hasValue) {
    // Rust rewrites numbers to exact text; anything else that isn't a string is refused
    // rather than converted here (CLAUDE.md rule 3).
    return typeof v.value === "string" ? { kind: "literal", text: v.value } : null;
  }
  const variable = v.variable;
  if (!isObj(variable) || typeof variable.name !== "string") return null;
  if (!optStr(variable.period) || !optStr(variable.lookback)) return null;
  if (!info.builtinVariables.has(variable.name) && !info.byName.has(variable.name)) return null;
  const out: ScreenerVariable = { name: variable.name };
  if (variable.period) out.period = variable.period;
  if (variable.lookback) out.lookback = variable.lookback;
  if (isObj(variable.modifier)) {
    const m = variable.modifier;
    if (typeof m.name !== "string" || !Array.isArray(m.args)) return null;
    const args = m.args as unknown[];
    if (!args.every((a) => typeof a === "string" || typeof a === "number")) return null;
    out.modifier = { name: m.name, args: args as (string | number)[] };
  }
  return { kind: "variable", variable: out };
}

function filterToRow(f: unknown, info: CatalogInfo): BuilderRow | string {
  if (!isObj(f)) return "a malformed filter";
  const left = fieldRefOf(f.left, info);
  if (typeof left === "string") return left;
  const field = info.byName.get(left.name);
  if (!field) return `${left.name} (not a screener field)`;
  const base = {
    id: rowId(),
    field: left.name,
    combo: comboKey(left),
    args: [] as string[],
  };
  const noOp = f.op === undefined || f.op === null;
  const noRight = f.right === undefined || f.right === null;
  if (noOp && noRight) return { ...base, op: "", values: [] };
  if (!isObj(f.op) || typeof f.op.name !== "string") {
    return `${field.displayName} (malformed operator)`;
  }
  const op = f.op.name;
  if (!isKnownOperator(op) || !operatorsFor(info, field).includes(op)) {
    return `${field.displayName} (operator ${(isKnownOperator(op) ? OPERATORS[op]?.label : undefined) ?? op} isn't available)`;
  }
  const args = Array.isArray(f.op.args)
    ? (f.op.args as unknown[]).filter((a): a is string => typeof a === "string")
    : [];
  const rightRaw: unknown[] = Array.isArray(f.right) ? (f.right as unknown[]) : [];
  const values: RowValue[] = [];
  for (const r of rightRaw) {
    const v = valueOf(r, info);
    if (!v) return `${field.displayName} (a value couldn't be read)`;
    values.push(v);
  }
  const a = arityOf(op);
  const countOk =
    a === "many" ? values.length >= 1 : a === 0 ? values.length === 0 : values.length === a;
  if (!countOk) return `${field.displayName} (wrong number of values)`;
  return { ...base, op, args, values };
}

/**
 * Loads a saved screener or an Omni `open_screener` payload into builder state. Anything
 * the builder can't represent is dropped and listed in `ignored`; never throws.
 */
export function loadScreener(raw: unknown, info: CatalogInfo): LoadedScreener {
  const out: LoadedScreener = { rows: [], sorts: [], columns: undefined, ignored: [] };
  if (!isObj(raw)) {
    out.ignored.push("The screener couldn't be read.");
    return out;
  }
  for (const key of Object.keys(raw)) {
    if (!ACTION_KEYS.has(key)) out.ignored.push(`Option "${key}" isn't supported.`);
  }
  const filters: unknown[] = Array.isArray(raw.filters) ? (raw.filters as unknown[]) : [];
  if (raw.filters !== undefined && !Array.isArray(raw.filters)) {
    out.ignored.push("The filters couldn't be read.");
  }
  for (const f of filters) {
    const row = filterToRow(f, info);
    if (typeof row === "string") out.ignored.push(`Filter on ${row}.`);
    else out.rows.push(row);
  }
  if (Array.isArray(raw.sorts)) {
    for (const s of raw.sorts as unknown[]) {
      const ref = isObj(s) ? fieldRefOf(s.field, info) : "a malformed sort";
      const dir = isObj(s) ? s.direction : undefined;
      if (typeof ref === "string") out.ignored.push(`Sort by ${ref}.`);
      else if (dir !== undefined && dir !== null && dir !== "ASC" && dir !== "DESC") {
        out.ignored.push(`Sort by ${ref.name} (direction ${String(dir)}).`);
      } else out.sorts.push(dir ? { field: ref, direction: dir } : { field: ref });
    }
  }
  if (Array.isArray(raw.columns)) {
    const cols: ScreenerFieldRef[] = [];
    for (const c of raw.columns as unknown[]) {
      const ref = fieldRefOf(c, info);
      if (typeof ref === "string") out.ignored.push(`Column ${ref}.`);
      else cols.push(ref);
    }
    if (cols.length > 0) out.columns = cols;
  }
  return out;
}

// ---- Display helpers ------------------------------------------------------------------

/** "today − 30 days", "Market Cap", "EPS (Quarterly) + 5". */
export function variableText(v: ScreenerVariable, info: CatalogInfo): string {
  const field = info.byName.get(v.name);
  let s = field ? field.displayName : v.name.replace(/_/g, " ");
  if (v.period || v.lookback) s += ` (${comboLabel(v)})`;
  const m = v.modifier;
  if (m && m.args.length > 0) {
    const sign = m.name === "SUBTRACT" ? "−" : "+";
    const amount = String(m.args[0]);
    const unit = m.args[1] !== undefined ? ` ${String(m.args[1]).toLowerCase()}` : "";
    s += ` ${sign} ${amount}${unit}`;
  }
  return s;
}

/** Stable JSON of what would be saved, to tell whether the builder changed. */
export function screenerSignature(
  filters: ScreenerFilter[],
  sorts: ScreenerSort[],
  columns: ScreenerFieldRef[] | undefined,
): string {
  return JSON.stringify({ filters, sorts, columns: columns ?? null });
}

export const ANALYST_RATINGS = ["STRONG_BUY", "BUY", "HOLD", "SELL", "STRONG_SELL"] as const;

export function ratingLabel(value: string): string {
  return humanise(value);
}
