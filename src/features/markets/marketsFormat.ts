// Display helpers for the Markets screen (UI_SPEC §5.11). Times are shown in New York time
// ("ET"); economic figures are provider text shown as given (never parsed to a number).
import type {
  EconomicEvent,
  EconomicEventImpact,
  MarketHoursDetail,
  SessionSchedule,
  TradingSessions,
} from "../../lib/types";

const DASH = "—";
const TZ = "America/New_York";

const TIME_FMT = new Intl.DateTimeFormat("en-US", {
  timeZone: TZ,
  hour: "2-digit",
  minute: "2-digit",
  hour12: false,
});

const DAY_FMT = new Intl.DateTimeFormat("en-US", {
  timeZone: TZ,
  weekday: "short",
  month: "short",
  day: "numeric",
});

const KEY_FMT = new Intl.DateTimeFormat("en-CA", {
  timeZone: TZ,
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
});

function parse(iso: string): Date | null {
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? null : d;
}

/** "09:30" (24 h, New York time), or "—" for a bad timestamp. */
export function fmtEtTime(iso: string): string {
  const d = parse(iso);
  if (!d) return DASH;
  const parts = TIME_FMT.formatToParts(d);
  const hour = parts.find((p) => p.type === "hour")?.value ?? "00";
  const minute = parts.find((p) => p.type === "minute")?.value ?? "00";
  return `${hour === "24" ? "00" : hour}:${minute}`;
}

/** "Fri, Dec 11" (New York date), or "—" for a bad timestamp. */
export function fmtEtDay(iso: string): string {
  const d = parse(iso);
  return d ? DAY_FMT.format(d) : DASH;
}

/** "2026-12-11": the New York calendar date, for grouping. Empty for a bad timestamp. */
export function etDateKey(iso: string): string {
  const d = parse(iso);
  return d ? KEY_FMT.format(d) : "";
}

/** "09:30–16:00 ET" for one session. */
export function fmtSessionRange(s: SessionSchedule): string {
  return `${fmtEtTime(s.open)}–${fmtEtTime(s.close)} ET`;
}

export type SessionRow = { label: string; range: string };

const SESSION_ORDER: [keyof TradingSessions, string][] = [
  ["overnight", "Overnight"],
  ["pre_market", "Pre-market"],
  ["regular", "Regular"],
  ["after_hours", "After hours"],
];

/** The sessions that exist for a day, in time order. Maintenance windows are left out. */
export function sessionRows(sessions: TradingSessions): SessionRow[] {
  const rows: SessionRow[] = [];
  for (const [key, label] of SESSION_ORDER) {
    const s = sessions[key];
    if (s) rows.push({ label, range: fmtSessionRange(s) });
  }
  return rows;
}

/** Day-type note for today: null on a normal trading day. */
export function dayTypeLabel(dayType: MarketHoursDetail["status"]["day_type"]): string | null {
  switch (dayType) {
    case "EARLY_CLOSE":
      return "Early close";
    case "HOLIDAY":
      return "Holiday";
    case "WEEKEND":
      return "Weekend";
    default:
      return null;
  }
}

/** The date of the next sessions ("Fri, Dec 11"), read from their first session. */
export function nextSessionsDay(sessions: TradingSessions): string | null {
  // Overnight starts the evening before, so it is the last resort.
  const anchor =
    sessions.regular ?? sessions.pre_market ?? sessions.after_hours ?? sessions.overnight;
  return anchor ? fmtEtDay(anchor.open) : null;
}

const IMPACT_LABEL: Partial<Record<EconomicEventImpact, string>> = {
  HIGH: "High",
  MEDIUM: "Medium",
  LOW: "Low",
};

/** "High" / "Medium" / "Low"; null when the impact is unknown or none. */
export function impactLabel(impact: EconomicEventImpact | null): string | null {
  return impact ? (IMPACT_LABEL[impact] ?? null) : null;
}

/** Units written straight after the figure ("0.30%", "215K"); others get a space. */
const TIGHT_UNITS = new Set(["%", "K", "M", "B", "T"]);

/**
 * An economic figure with its unit, exactly as ClearStreet sent it: ("0.30", "%") →
 * "0.30%", ("215", "K") → "215K", ("52.1", "Points") → "52.1 Points". A leading "-" is
 * shown as U+2212 (UI_SPEC §1). Null / blank → "—".
 */
export function fmtFigure(value: string | null, unit: string | null): string {
  if (value === null || value.trim() === "") return DASH;
  const text = value.trim().replace(/^-/, "−");
  const u = unit?.trim() ?? "";
  if (u === "") return text;
  return TIGHT_UNITS.has(u) ? `${text}${u}` : `${text} ${u}`;
}

export type EventDay = { key: string; label: string; events: EconomicEvent[] };

/** Groups time-sorted events by New York date, keeping their order. */
export function groupByDay(events: readonly EconomicEvent[]): EventDay[] {
  const days: EventDay[] = [];
  for (const e of events) {
    const key = etDateKey(e.timestamp);
    const last = days[days.length - 1];
    if (last && last.key === key) {
      last.events.push(e);
    } else {
      days.push({ key, label: fmtEtDay(e.timestamp), events: [e] });
    }
  }
  return days;
}
