// One filter row of the screener builder (UI_SPEC §5.6): field select → period/lookback
// select (when the field has one) → operator select → value input(s), generated from the
// catalog. Values are strings exactly as typed (never trimmed or converted).

import { useId } from "react";
import { Button, Checkbox, IconButton, Select, TextInput } from "../../components";
import { CloseIcon } from "../../components/icons";
import {
  ANALYST_RATINGS,
  OPERATORS,
  arityOf,
  comboOptions,
  isTextOperator,
  operatorsFor,
  ratingLabel,
  variableText,
  withField,
  withOperator,
  type BuilderRow,
  type CatalogInfo,
  type RowValue,
} from "./model";

export type FilterRowProps = {
  row: BuilderRow;
  /** 0-based position; the UI says "Filter 1", "Filter 2", … */
  index: number;
  info: CatalogInfo;
  error?: string;
  onChange: (row: BuilderRow) => void;
  onRemove: () => void;
};

const CASE_INSENSITIVE = "CASE_INSENSITIVE";

function placeholderFor(valueType: string, format: string, op: string): string {
  if (isTextOperator(op)) return "Text";
  switch (valueType) {
    case "DECIMAL":
      return format === "PERCENT" ? "Percent, e.g. 2.5" : "Number, e.g. 1000000000";
    case "INTEGER":
      return "Whole number";
    default:
      return "Value";
  }
}

export function FilterRow({ row, index, info, error, onChange, onRemove }: FilterRowProps) {
  const baseId = useId();
  const errorId = `${baseId}-error`;
  const n = index + 1;
  const field = info.byName.get(row.field);
  const ops = field ? operatorsFor(info, field) : [];
  const combos = field ? comboOptions(field) : [];
  const arity = row.op ? arityOf(row.op) : 0;
  const describedBy = error ? errorId : undefined;

  const fieldOptions = [
    { value: "", label: "Choose a field…", disabled: true },
    ...info.fields.map((f) => ({ value: f.name, label: f.displayName, title: f.description })),
  ];
  // A loaded operator the catalog no longer lists stays visible so nothing changes silently.
  const opOptions = [
    ...ops.map((op) => ({ value: op, label: OPERATORS[op]?.label ?? op })),
    ...(row.op && !ops.includes(row.op)
      ? [{ value: row.op, label: OPERATORS[row.op]?.label ?? row.op }]
      : []),
    { value: "", label: "Not applied" },
  ];

  const setValue = (i: number, v: RowValue) =>
    onChange({ ...row, values: row.values.map((old, j) => (j === i ? v : old)) });

  const showCaseOption =
    info.caseInsensitive &&
    field?.valueType === "STRING" &&
    (isTextOperator(row.op) || row.op === "EQUAL" || row.op === "ONE_OF");

  return (
    <fieldset
      className="flex flex-col gap-2 rounded-md border border-line-soft bg-s1 p-3"
      aria-describedby={describedBy}
      data-testid="filter-row"
    >
      <legend className="sr-only">Filter {n}</legend>
      <div className="flex flex-wrap items-start gap-2">
        <div className="w-56">
          <label htmlFor={`${baseId}-field`} className="sr-only">
            Field (filter {n})
          </label>
          <Select
            id={`${baseId}-field`}
            value={row.field}
            options={fieldOptions}
            onChange={(e) => onChange(withField(row, info, e.target.value))}
          />
        </div>
        {combos.length > 0 && (
          <div className="w-44">
            <label htmlFor={`${baseId}-combo`} className="sr-only">
              Period (filter {n})
            </label>
            <Select
              id={`${baseId}-combo`}
              value={row.combo}
              options={combos}
              onChange={(e) => onChange({ ...row, combo: e.target.value })}
            />
          </div>
        )}
        {field && (
          <div className="w-40">
            <label htmlFor={`${baseId}-op`} className="sr-only">
              Operator (filter {n})
            </label>
            <Select
              id={`${baseId}-op`}
              value={row.op}
              options={opOptions}
              onChange={(e) => onChange(withOperator(row, e.target.value))}
            />
          </div>
        )}
        {field &&
          row.values.map((v, i) => (
            <div key={i} className="flex items-center gap-1.5">
              {arity === 2 && i === 1 && <span className="text-[13px] text-muted">and</span>}
              <ValueInput
                id={`${baseId}-v${i}`}
                label={
                  arity === 2
                    ? `${i === 0 ? "From" : "To"} (filter ${n})`
                    : arity === "many"
                      ? `Value ${i + 1} (filter ${n})`
                      : `Value (filter ${n})`
                }
                value={v}
                valueType={field.valueType}
                format={field.format}
                op={row.op}
                info={info}
                invalid={Boolean(error)}
                describedBy={describedBy}
                onChange={(nv) => setValue(i, nv)}
              />
              {arity === "many" && row.values.length > 1 && (
                <IconButton
                  label={`Remove value ${i + 1} (filter ${n})`}
                  icon={<CloseIcon />}
                  onClick={() => onChange({ ...row, values: row.values.filter((_, j) => j !== i) })}
                />
              )}
            </div>
          ))}
        {field && arity === "many" && (
          <Button
            size="sm"
            variant="ghost"
            className="mt-1"
            onClick={() =>
              onChange({ ...row, values: [...row.values, { kind: "literal", text: "" }] })
            }
          >
            Add value
          </Button>
        )}
        <IconButton
          className="mt-1 ml-auto"
          label={`Remove filter ${n}`}
          icon={<CloseIcon />}
          onClick={onRemove}
        />
      </div>
      {showCaseOption && (
        <Checkbox
          label="Ignore case"
          checked={row.args.includes(CASE_INSENSITIVE)}
          onChange={(e) =>
            onChange({
              ...row,
              args: e.target.checked
                ? [...row.args.filter((a) => a !== CASE_INSENSITIVE), CASE_INSENSITIVE]
                : row.args.filter((a) => a !== CASE_INSENSITIVE),
            })
          }
        />
      )}
      {field?.description && <p className="text-[12px] text-muted">{field.description}</p>}
      {error && (
        <p id={errorId} className="text-[12px] font-medium text-loss-text">
          {error}
        </p>
      )}
    </fieldset>
  );
}

type ValueInputProps = {
  id: string;
  label: string;
  value: RowValue;
  valueType: string;
  format: string;
  op: string;
  info: CatalogInfo;
  invalid: boolean;
  describedBy?: string;
  onChange: (v: RowValue) => void;
};

function ValueInput({
  id,
  label,
  value,
  valueType,
  format,
  op,
  info,
  invalid,
  describedBy,
  onChange,
}: ValueInputProps) {
  if (value.kind === "variable") {
    // Variables (e.g. "today − 30 days") come from saved screeners or Omni; the builder
    // shows them as is and lets the user replace one with a typed value.
    return (
      <span className="inline-flex h-10 items-center gap-2 rounded-sm border border-line bg-s2 px-3 text-[14px] text-text">
        <span id={id}>{variableText(value.variable, info)}</span>
        <Button
          size="sm"
          variant="ghost"
          aria-label={`Replace ${label} with a typed value`}
          onClick={() => onChange({ kind: "literal", text: "" })}
        >
          Edit
        </Button>
      </span>
    );
  }
  const common = {
    id,
    "aria-invalid": invalid || undefined,
    "aria-describedby": describedBy,
  };
  const labelEl = (
    <label htmlFor={id} className="sr-only">
      {label}
    </label>
  );
  if (valueType === "ANALYST_RATING" && !isTextOperator(op)) {
    const known: readonly string[] = ANALYST_RATINGS;
    const options = [
      { value: "", label: "Choose…", disabled: true },
      ...known.map((r) => ({ value: r, label: ratingLabel(r) })),
      ...(value.text && !known.includes(value.text)
        ? [{ value: value.text, label: ratingLabel(value.text) }]
        : []),
    ];
    return (
      <div className="w-40">
        {labelEl}
        <Select
          {...common}
          value={value.text}
          options={options}
          onChange={(e) => onChange({ kind: "literal", text: e.target.value })}
        />
      </div>
    );
  }
  const isDate = valueType === "DATE" && !isTextOperator(op);
  const numeric = (valueType === "DECIMAL" || valueType === "INTEGER") && !isTextOperator(op);
  return (
    <div className="w-44">
      {labelEl}
      <TextInput
        {...common}
        type={isDate ? "date" : "text"}
        inputMode={numeric ? (valueType === "INTEGER" ? "numeric" : "decimal") : undefined}
        className={numeric ? "font-num tabular-nums" : undefined}
        placeholder={isDate ? undefined : placeholderFor(valueType, format, op)}
        autoComplete="off"
        spellCheck={false}
        value={value.text}
        onChange={(e) => onChange({ kind: "literal", text: e.target.value })}
      />
    </div>
  );
}
