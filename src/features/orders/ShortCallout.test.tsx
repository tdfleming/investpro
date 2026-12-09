import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { ShortAnalysis } from "../../lib/types";
import { BLOCK_REASON_TEXT, ShortCallout, shortBlocked } from "./ShortCallout";

function analysis(over: Partial<ShortAnalysis> = {}): ShortAnalysis {
  return {
    heldLong: "0",
    openSellQty: "0",
    shortQty: "10",
    closeQty: "0",
    allowed: true,
    shortableAttribute: "EASY_TO_BORROW",
    rule201: false,
    borrowRate: "0.30",
    ...over,
  };
}

describe("ShortCallout (UI_SPEC §5.4 item 9)", () => {
  it("renders nothing without a short", () => {
    const { container } = render(<ShortCallout short={null} symbol="XLE" />);
    expect(container).toBeEmptyDOMElement();
    const { container: c2 } = render(
      <ShortCallout short={analysis({ shortQty: "0", closeQty: "40" })} symbol="XLE" />,
    );
    expect(c2).toBeEmptyDOMElement();
  });

  it("allowed short: amber callout with exact text", () => {
    render(<ShortCallout short={analysis()} symbol="XLE" />);
    const box = screen.getByTestId("short-callout");
    expect(box).toHaveAttribute("data-tone", "live");
    expect(box).toHaveTextContent("This opens a short of 10 shares.");
    expect(box).toHaveTextContent("Easy to borrow · borrow rate 0.30% · Rule 201 not active.");
  });

  it("split: names both orders", () => {
    render(
      <ShortCallout
        short={analysis({ heldLong: "40", closeQty: "40", shortQty: "60", rule201: true })}
        symbol="XLE"
      />,
    );
    const box = screen.getByTestId("short-callout");
    expect(box).toHaveTextContent(
      "You hold 40, so this is split into two orders: SELL 40 · CLOSE and SELL 60 · OPEN.",
    );
    expect(box).toHaveTextContent(
      "Rule 201 active: the short may be rejected at or below the bid.",
    );
  });

  it("Rule 201 unknown warns too", () => {
    render(<ShortCallout short={analysis({ rule201: null })} symbol="XLE" />);
    expect(screen.getByTestId("short-callout")).toHaveTextContent(
      "Rule 201 status unknown: the order may be rejected at or below the bid.",
    );
  });

  it.each([
    ["shorts_disabled", "Can't short XLE: short selling arrives in Phase 6."],
    ["unknown_shortability", "Can't short XLE: its shortability is unknown."],
    ["hard_to_borrow", "Can't short XLE: it's hard to borrow (locates aren't supported)."],
    ["not_shortable", "Can't short XLE: it isn't shortable."],
    ["short_prohibited", "Can't short XLE: short selling is prohibited for it."],
    ["cash_account", "Can't short XLE: this is a cash account."],
  ] as const)("blocked %s: red callout", (reason, text) => {
    const short = analysis({ allowed: false, blockReason: reason });
    expect(shortBlocked(short)).toBe(true);
    render(<ShortCallout short={short} symbol="XLE" />);
    const box = screen.getByRole("alert");
    expect(box).toHaveAttribute("data-tone", "loss");
    expect(box).toHaveTextContent(text);
    expect(BLOCK_REASON_TEXT[reason]).toBeTruthy();
  });

  it("keeps an OSI symbol exact in the blocked text", () => {
    const osi = "TSLA  250117C00190000";
    render(
      <ShortCallout
        short={analysis({ allowed: false, blockReason: "shorts_disabled" })}
        symbol={osi}
      />,
    );
    const sym = screen.getByText(osi, { normalizer: (s) => s });
    expect(sym.textContent).toBe(osi);
    expect(sym).toHaveClass("whitespace-pre");
  });
});
