// Research tabs and URLs (UI_SPEC §5.6): `/research/:id?tab=…`.
import type { TabDef } from "./Tabs";

export type ResearchTab =
  | "fundamentals"
  | "income"
  | "balance"
  | "cashflow"
  | "analysts"
  | "transcripts"
  | "events"
  | "news";

export const RESEARCH_TABS: readonly TabDef<ResearchTab>[] = [
  { id: "fundamentals", label: "Fundamentals" },
  { id: "income", label: "Income statement" },
  { id: "balance", label: "Balance sheet" },
  { id: "cashflow", label: "Cash flow" },
  { id: "analysts", label: "Analysts" },
  { id: "transcripts", label: "Transcripts" },
  { id: "events", label: "Events" },
  { id: "news", label: "News" },
];

export function isTab(v: string | null): v is ResearchTab {
  return RESEARCH_TABS.some((t) => t.id === v);
}

/** `/research/{id}` (Fundamentals) or `/research/{id}?tab=…`. */
export const researchPath = (instrumentId: string, tab?: ResearchTab) =>
  `/research/${encodeURIComponent(instrumentId)}${tab && tab !== "fundamentals" ? `?tab=${tab}` : ""}`;
