// Discover copy (docs/UI_SPEC.md §10.4). Strings marked "invented" aren't in the spec; they are
// listed in its as-built note.
import { fmtMoney } from "../../lib/format";

export const DISCOVER_COPY = {
  title: "Discover",
  lead: "Ideas to look into, based on your plan. Nothing here is a recommendation.",
  ideas: "Starter ideas",
  why: "Why these filters",
  seeList: "See the list",
  /** Invented. */
  seeListOf: (title: string) => `See the list: ${title}`,
  /** Invented. */
  unavailable: "ClearStreet's search can't run this idea right now.",
  funds: "Core: broad funds",
  /** Invented: this idea runs no search. */
  fundsWhy: "InvestPro's own list of broad funds. No search is run.",
  /** Invented. */
  fundsPartial: "Some funds couldn't be found at ClearStreet and are left out.",
  known: "Companies you already know",
  /** Invented. */
  knownWhy: "Search by name or ticker. The company page explains what it does.",
  knownSearch: "Type a company you use",

  wordsTitle: "Ask in your own words",
  wordsLabel: "Describe what you're looking for",
  wordsPlaceholder: "profitable US tech companies that pay a dividend",
  /** Invented. */
  wordsOff:
    "The coach can turn your own words into a search. You check the filters before it runs.",
  suggestedTitle: "SUGGESTED SEARCH",
  readAs: "Here's how the coach read that:",
  dropped: "These parts couldn't be used:",
  run: "Run search",
  change: "Change filters",
  remove: "Remove",
  removeFilter: (line: string) => `Remove: ${line}`,
  /** Invented. */
  noFilters: "There are no filters left, so there is nothing to search for.",
  /** Invented. */
  wordsResults: "Your search",
  /** Invented. */
  filters: "Filters",

  /** Invented. */
  searching: "Searching…",
  /** Invented. */
  noMatches: "No companies match these filters.",
  /** Invented. */
  showing: (shown: number, total: number | undefined) =>
    total !== undefined && total > shown ? `Showing ${shown} of ${total}.` : `Showing ${shown}.`,
  footer: "Results come from ClearStreet's screener. Check the company page before you trade.",
  /** Invented. */
  open: (name: string) => `${name}, open company page`,

  fits: "Fits",
  overLimit: (amount: string) =>
    `Would be over your limit at ${fmtMoney(amount).replace(/\.00$/, "")}`,
  single: "Single company",
  /** Invented: a broad fund while the plan or the portfolio value isn't known. */
  broad: "Broad fund",
} as const;
