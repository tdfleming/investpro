// Holdings and rebalance copy (docs/UI_SPEC.md §10.5, §10.9). Strings marked "invented"
// aren't in the spec; they are listed in its as-built note.
export const HOLDINGS_COPY = {
  title: "Holdings",
  mixTitle: "Mix",
  rebalance: "Rebalance…",
  /** Invented. */
  rebalanceHint: "The coach suggests orders that bring you closer to your own plan.",
  /** Invented. */
  rebalanceOff:
    "The coach can suggest orders that bring you closer to your own plan. Nothing is sent until you confirm.",
  /** Invented. */
  asking: "The coach is comparing your holdings with your plan. It can take a minute.",
  suggestedTitle: "SUGGESTED REBALANCE",
  /** Invented. */
  suggestedOrders: "Suggested orders",
  reviewOrders: "Review orders",
  /** Invented. */
  opening: "Getting the orders…",
  reviewTitle: "Rebalance review",
  notAdded: (symbol: string, message: string) => `Not added: ${symbol} — ${message}`,
  /** Invented. */
  nothingToReview: "None of these orders can be placed right now.",
  /** Invented. */
  previewList: "Orders",
  /** Invented: the label of an order's facts in the review (M2). */
  factsFor: (symbol: string) => `What to know about ${symbol}`,
  /** Invented: a refusal kept for the user after they left the review (L4). */
  notSent: "Nothing was sent.",
  send: (n: number) => `Send ${n} ${n === 1 ? "order" : "orders"}…`,
  /** Invented. */
  close: "Close",
  /** Invented: after an error that doesn't say what was sent. */
  uncertain: "Some of these orders may have been sent. Check your holdings before you go on.",
  /** Invented. */
  sending: "Your orders are being sent…",
  /** Invented. */
  resultsTitle: "Rebalance results",
  done: "Done",
  revisit: "Revisit why you bought it",
  /** Invented (N6-02). */
  revisitAsking: "The coach is reading why you bought it. It can take a minute.",
  /** Invented (N6-02): the accessible name of the part under a row. */
  revisitFor: (name: string) => `Why you bought ${name}`,
} as const;
