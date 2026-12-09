import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import type { ShortAnalysis } from "../../lib/types";
import {
  BLOCK_REASON_TEXT,
  ShortCallout,
  blockedShortMessage,
  shortBlocked,
  shortFactsLine,
} from "./ShortCallout";

function analysis(over: Partial<ShortAnalysis> = {}): ShortAnalysis {
  return {
    heldLong: "0",
    openSellQty: "0",
    shortQty: "10",
    closeQty: "0",
    allowed: true,
    shortableAttribute: "EASY_TO_BORROW",
    rule201: false,
    borrowRate: "0.3",
    ...over,
  };
}

const R201_TRUE = "Rule 201 active: the short may be rejected at or below the bid.";
const R201_NULL = "Rule 201 status unknown: the order may be rejected at or below the bid.";
const R201_FALSE = "Rule 201 not active.";

describe("ShortCallout (UI_SPEC §5.4 item 9)", () => {
  it("renders nothing without a short, or for a sell that only closes", () => {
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
    expect(box).not.toHaveAttribute("role", "alert");
    expect(box).toHaveTextContent("This opens a short of 10 shares.");
    expect(box).toHaveTextContent(`Easy to borrow · borrow rate 0.30% · ${R201_FALSE}`);
    expect(box).not.toHaveTextContent("You hold");
  });

  it("adding to an existing short (nothing to close) reads the same, without the split", () => {
    render(<ShortCallout short={analysis({ shortQty: "100" })} symbol="XLE" />);
    const box = screen.getByTestId("short-callout");
    expect(box).toHaveTextContent("This opens a short of 100 shares.");
    expect(box).not.toHaveTextContent("split");
  });

  it("split: names both orders", () => {
    render(
      <ShortCallout
        short={analysis({ heldLong: "40", closeQty: "40", shortQty: "60", rule201: true })}
        symbol="XLE"
      />,
    );
    const box = screen.getByTestId("short-callout");
    expect(box).toHaveTextContent("This opens a short of 60 shares.");
    expect(box).toHaveTextContent(
      "You hold 40, so this is split into two orders: SELL 40 · CLOSE and SELL 60 · OPEN.",
    );
    expect(box).toHaveTextContent(`Easy to borrow · borrow rate 0.30% · ${R201_TRUE}`);
  });

  it("split with fractional quantities keeps them exact", () => {
    render(
      <ShortCallout
        short={analysis({ heldLong: "10.5", closeQty: "10.5", shortQty: "1.5" })}
        symbol="XLE"
      />,
    );
    expect(screen.getByTestId("short-callout")).toHaveTextContent(
      "You hold 10.5, so this is split into two orders: SELL 10.5 · CLOSE and SELL 1.5 · OPEN.",
    );
  });

  it.each([
    [true, R201_TRUE],
    [null, R201_NULL],
    [false, R201_FALSE],
  ] as const)("Rule 201 %s: its line (true and null both warn, neither blocks)", (r, line) => {
    const short = analysis({ rule201: r });
    expect(shortBlocked(short)).toBe(false);
    render(<ShortCallout short={short} symbol="XLE" />);
    const box = screen.getByTestId("short-callout");
    expect(box).toHaveAttribute("data-tone", "live");
    expect(box).toHaveTextContent(`Easy to borrow · borrow rate 0.30% · ${line}`);
  });

  it("without a borrow rate the rate part is left out", () => {
    const short = analysis({ borrowRate: undefined, rule201: null });
    expect(shortFactsLine(short)).toBe(`Easy to borrow · ${R201_NULL}`);
    render(<ShortCallout short={short} symbol="XLE" />);
    const box = screen.getByTestId("short-callout");
    expect(box).toHaveTextContent(`Easy to borrow · ${R201_NULL}`);
    expect(box).not.toHaveTextContent("borrow rate");
  });

  it("formats the borrow rate like the instrument page, never as a number", () => {
    expect(shortFactsLine(analysis({ borrowRate: "3.7012" }))).toBe(
      `Easy to borrow · borrow rate 3.7012% · ${R201_FALSE}`,
    );
    expect(shortFactsLine(analysis({ borrowRate: "12" }))).toBe(
      `Easy to borrow · borrow rate 12.00% · ${R201_FALSE}`,
    );
    // Garbage from the wire is left out rather than shown.
    expect(shortFactsLine(analysis({ borrowRate: "n/a" }))).toBe(`Easy to borrow · ${R201_FALSE}`);
  });

  it.each([
    ["hard_to_borrow", "Can't short XLE: it's hard to borrow (locates aren't supported)."],
    ["not_shortable", "Can't short XLE: it isn't shortable."],
    ["short_prohibited", "Can't short XLE: short selling is prohibited for it."],
    ["cash_account", "Can't short XLE: this is a cash account."],
    ["unknown_shortability", "Can't short XLE: its shortability is unknown."],
    ["shorts_disabled", "Can't short XLE: short selling is turned off in this build."],
    ["option_writing", "Can't sell XLE to open: writing options isn't supported in InvestPro."],
  ] as const)("blocked %s: red callout", (reason, text) => {
    const short = analysis({ allowed: false, blockReason: reason });
    expect(shortBlocked(short)).toBe(true);
    expect(blockedShortMessage(short, "XLE")).toBe(text);
    render(<ShortCallout short={short} symbol="XLE" />);
    const box = screen.getByRole("alert");
    expect(box).toHaveAttribute("data-tone", "loss");
    expect(box).toHaveTextContent(text);
    expect(BLOCK_REASON_TEXT[reason]).toBeTruthy();
  });

  it("blocked without a reason still blocks, as unknown shortability", () => {
    const short = analysis({ allowed: false });
    expect(shortBlocked(short)).toBe(true);
    render(<ShortCallout short={short} symbol="XLE" />);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "Can't short XLE: its shortability is unknown.",
    );
  });

  it("option writing keeps the OSI symbol exact and monospaced", () => {
    const osi = "TSLA  270115C00250000";
    const short = analysis({
      allowed: false,
      blockReason: "option_writing",
      heldLong: "1",
      closeQty: "1",
      shortQty: "2",
      shortableAttribute: "NOT_SHORTABLE",
    });
    expect(blockedShortMessage(short, osi)).toBe(
      "Can't sell TSLA  270115C00250000 to open: writing options isn't supported in InvestPro.",
    );
    render(<ShortCallout short={short} symbol={osi} />);
    const box = screen.getByRole("alert");
    expect(box).not.toHaveTextContent("split");
    const sym = screen.getByText(osi, { normalizer: (s) => s });
    expect(sym.textContent).toBe(osi);
    expect(sym).toHaveClass("whitespace-pre");
    expect(sym).toHaveClass("font-num");
  });

  it("keeps a stock symbol in mono in the blocked text too", () => {
    render(
      <ShortCallout
        short={analysis({ allowed: false, blockReason: "cash_account" })}
        symbol="GME"
      />,
    );
    expect(screen.getByText("GME")).toHaveClass("whitespace-pre");
  });
});
