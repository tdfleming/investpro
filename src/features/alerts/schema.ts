// Alert rule form validation. Mirrors `validate_input` in src-tauri/src/alerts.rs rule for
// rule, with identical messages; Rust is authoritative. Thresholds stay strings and are
// parsed exactly (CLAUDE.md rule 3: never a float, not even to compare).

import { z } from "zod";
import type { AlertKind, AlertRepeat, AlertRule, AlertRuleInput } from "../../lib/types";
import { decimalSign, parseDecimalInput, significantDecimals } from "../orders/decimalInput";

export const MSG = {
  kind: "Choose an alert type.",
  repeat: "Choose once or every time.",
  value: "Enter a number.",
  pricePositive: "Enter a price greater than 0.",
  pctPositive: "Enter a percentage greater than 0.",
  priceDecimals: "Use at most 4 decimal places.",
  twoDecimals: "Use at most 2 decimal places.",
  instrument: "Choose a symbol.",
} as const;

/** A hyphenated UUID: the only instrument id form ClearStreet uses (Rust `is_uuid`). */
const UUID_RE = /^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$/;

export function isUuid(s: string): boolean {
  return UUID_RE.test(s);
}

export const ALERT_KINDS = [
  "price_above",
  "price_below",
  "pct_move",
  "position_pnl_above",
  "position_pnl_below",
] as const satisfies readonly AlertKind[];

export const ALERT_REPEATS = ["once", "every_time"] as const satisfies readonly AlertRepeat[];

/** Price and % move rules watch a quote; position P&L rules watch the portfolio poller. */
export function isMarketKind(kind: AlertKind): boolean {
  return kind === "price_above" || kind === "price_below" || kind === "pct_move";
}

export function isPriceKind(kind: AlertKind): boolean {
  return kind === "price_above" || kind === "price_below";
}

/** Max decimals the value field accepts for `kind`. */
export function maxDecimalsFor(kind: AlertKind): number {
  return isPriceKind(kind) ? 4 : 2;
}

/** The value error for `kind`, or null when `value` is fine. */
export function valueError(kind: AlertKind, value: string): string | null {
  const parsed = parseDecimalInput(value);
  if (!parsed) return MSG.value;
  const decimals = significantDecimals(value) ?? 0;
  if (isPriceKind(kind)) {
    if (decimalSign(parsed) <= 0) return MSG.pricePositive;
    if (decimals > 4) return MSG.priceDecimals;
    return null;
  }
  if (kind === "pct_move" && decimalSign(parsed) <= 0) return MSG.pctPositive;
  if (decimals > 2) return MSG.twoDecimals;
  return null;
}

export type AlertFormValues = {
  kind: AlertKind;
  value: string;
  repeat: AlertRepeat;
  /** "" = none (whole portfolio for P&L rules). */
  instrumentId: string;
  /** Exact symbol of `instrumentId`. */
  symbol: string;
  enabled: boolean;
};

export function emptyAlertForm(): AlertFormValues {
  return {
    kind: "price_above",
    value: "",
    repeat: "once",
    instrumentId: "",
    symbol: "",
    enabled: true,
  };
}

/** Form values of a saved rule, or of a rule the coach suggested. */
export function formFromRule(rule: AlertRuleInput): AlertFormValues {
  return {
    kind: rule.kind,
    value: rule.value,
    repeat: rule.repeat,
    instrumentId: rule.instrumentId ?? "",
    symbol: rule.symbol ?? "",
    enabled: rule.enabled ?? true,
  };
}

export const alertFormSchema = z
  .object({
    kind: z.enum(ALERT_KINDS, { error: MSG.kind }),
    value: z.string(),
    repeat: z.enum(ALERT_REPEATS, { error: MSG.repeat }),
    instrumentId: z.string(),
    symbol: z.string(),
    enabled: z.boolean(),
  })
  .superRefine((v, ctx) => {
    const err = valueError(v.kind, v.value);
    if (err) ctx.addIssue({ code: "custom", path: ["value"], message: err });
    const blank = v.instrumentId.trim() === "";
    if ((isMarketKind(v.kind) && blank) || (!blank && !isUuid(v.instrumentId))) {
      ctx.addIssue({ code: "custom", path: ["instrumentId"], message: MSG.instrument });
    }
  });

/**
 * Form values → `save_alert` input. Symbols are passed exactly as chosen. An edit (`id`
 * given) leaves `enabled` out so Rust keeps the rule's current state: a `once` rule that
 * fired while the form was open stays off.
 */
export function toAlertInput(values: AlertFormValues, id?: string): AlertRuleInput {
  const hasInstrument = values.instrumentId.trim() !== "";
  return {
    ...(id !== undefined ? { id } : {}),
    ...(hasInstrument ? { instrumentId: values.instrumentId, symbol: values.symbol } : {}),
    kind: values.kind,
    value: values.value.trim(),
    repeat: values.repeat,
    ...(id === undefined ? { enabled: values.enabled } : {}),
  };
}

/** Re-saves `rule` with `enabled` flipped (the Turn on / Turn off row action). */
export function toggledInput(rule: AlertRule): AlertRuleInput {
  return { ...toAlertInput(formFromRule(rule), rule.id), enabled: !rule.enabled };
}
