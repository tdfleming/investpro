// Display text for alert rules (UI_SPEC §5.6 Alerts: SYMBOL, CONDITION, STATUS, LAST FIRED).
import type { BadgeTone } from "../../components";
import { fmtMoney, fmtPctRaw, fmtPrice, fmtSignedMoney, fmtTime } from "../../lib/format";
import type { AlertKind, AlertRule } from "../../lib/types";

export const KIND_LABEL: Record<AlertKind, string> = {
  price_above: "Price above",
  price_below: "Price below",
  pct_move: "% move",
  position_pnl_above: "Position P&L above",
  position_pnl_below: "Position P&L below",
};

/** Invented: P&L alerts read the real account's positions, even while trading practice money. */
export const PNL_REAL_ACCOUNT =
  "P&L alerts watch your real account's holdings, not your practice money.";

export function isPnlKind(kind: AlertKind): boolean {
  return kind === "position_pnl_above" || kind === "position_pnl_below";
}

/** The SYMBOL column: the exact symbol, or "Portfolio" for a portfolio-wide P&L rule. */
export function subjectText(rule: Pick<AlertRule, "symbol" | "instrumentId">): string {
  return rule.symbol ?? rule.instrumentId ?? "Portfolio";
}

export function conditionText(rule: Pick<AlertRule, "kind" | "value">): string {
  switch (rule.kind) {
    case "price_above":
      return `Price above ${fmtPrice(rule.value)}`;
    case "price_below":
      return `Price below ${fmtPrice(rule.value)}`;
    case "pct_move":
      return `Moves ${rule.value}% from previous close`;
    case "position_pnl_above":
      return `P&L above ${fmtMoney(rule.value)}`;
    case "position_pnl_below":
      return `P&L below ${fmtMoney(rule.value)}`;
  }
}

/** Names a rule in a button's label: "AAPL Price above 215.00". */
export function alertName(rule: AlertRule): string {
  return `${subjectText(rule)} ${conditionText(rule)}`;
}

export function repeatText(rule: Pick<AlertRule, "repeat">): string {
  return rule.repeat === "once" ? "Once" : "Every time";
}

export type AlertStatus = { label: "On" | "Off" | "Fired"; tone: BadgeTone };

/** "Fired" is a `once` rule that disabled itself by firing. */
export function statusOf(rule: Pick<AlertRule, "enabled" | "repeat" | "lastFiredAt">): AlertStatus {
  if (rule.enabled) return { label: "On", tone: "gain" };
  if (rule.repeat === "once" && rule.lastFiredAt) return { label: "Fired", tone: "info" };
  return { label: "Off", tone: "neutral" };
}

/** The observed value that fired a rule, formatted for its kind. */
export function firedValueText(kind: AlertKind, value: string): string {
  if (kind === "pct_move") return fmtPctRaw(value);
  if (kind === "position_pnl_above" || kind === "position_pnl_below") return fmtSignedMoney(value);
  return fmtPrice(value);
}

const MONTHS = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/** "Dec 8 14:02:31 · 215.10", or "—" when it never fired. */
export function lastFiredText(rule: Pick<AlertRule, "kind" | "lastFiredAt" | "lastValue">): string {
  if (!rule.lastFiredAt) return "—";
  const d = new Date(rule.lastFiredAt);
  if (Number.isNaN(d.getTime())) return "—";
  const when = `${MONTHS[d.getMonth()]} ${d.getDate()} ${fmtTime(rule.lastFiredAt)}`;
  return rule.lastValue ? `${when} · ${firedValueText(rule.kind, rule.lastValue)}` : when;
}
