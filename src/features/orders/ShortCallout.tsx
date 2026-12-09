// Short callout under the ticket (UI_SPEC §5.4 item 9, SAFETY.md S-7/S-9). It shows what
// Rust's `validate_order` said in `ValidationResult.short`; the UI decides nothing itself.

import { Callout } from "../../components";
import { fmtPrice, fmtQty } from "../../lib/format";
import type { ShortAnalysis, ShortBlockReason } from "../../lib/types";
import { decimalSign, parseDecimalInput } from "./decimalInput";

/** The `{reason}` of a blocked short, exact (UI_SPEC §5.4 item 9 + IPC.md). */
export const BLOCK_REASON_TEXT: Record<ShortBlockReason, string> = {
  hard_to_borrow: "it's hard to borrow (locates aren't supported)",
  not_shortable: "it isn't shortable",
  short_prohibited: "short selling is prohibited for it",
  cash_account: "this is a cash account",
  unknown_shortability: "its shortability is unknown",
  shorts_disabled: "short selling is turned off in this build",
  option_writing: "writing options isn't supported in InvestPro",
};

/** Fallback when Rust blocks without a reason we know: still blocked, never "allowed". */
const UNKNOWN_REASON: ShortBlockReason = "unknown_shortability";

function reasonOf(short: ShortAnalysis | null): ShortBlockReason {
  return short?.blockReason ?? UNKNOWN_REASON;
}

/**
 * The blocked sentence as plain text (same as Rust's `BlockReason::message`):
 * "Can't short {SYM}: {reason}." or, for option writing,
 * "Can't sell {OSI} to open: writing options isn't supported in InvestPro."
 */
export function blockedShortMessage(short: ShortAnalysis | null, symbol: string): string {
  const reason = reasonOf(short);
  const text = BLOCK_REASON_TEXT[reason];
  return reason === "option_writing"
    ? `Can't sell ${symbol} to open: ${text}.`
    : `Can't short ${symbol}: ${text}.`;
}

export function rule201Line(rule201: boolean | null): string {
  if (rule201 === true) return "Rule 201 active: the short may be rejected at or below the bid.";
  if (rule201 === false) return "Rule 201 not active.";
  return "Rule 201 status unknown: the order may be rejected at or below the bid.";
}

export function borrowLabel(attr: ShortAnalysis["shortableAttribute"]): string {
  switch (attr) {
    case "EASY_TO_BORROW":
      return "Easy to borrow";
    case "HARD_TO_BORROW":
      return "Hard to borrow";
    case "NOT_SHORTABLE":
      return "Not shortable";
    default:
      return "Shortability unknown";
  }
}

/**
 * "{Easy to borrow} · borrow rate {r}% · {Rule 201 line}". The rate is Rust's percent
 * string, formatted like the instrument page's borrow line (never parsed to a number);
 * without one the rate part is left out.
 */
export function shortFactsLine(short: ShortAnalysis): string {
  const rate = short.borrowRate ? fmtPrice(short.borrowRate) : null;
  const parts = [borrowLabel(short.shortableAttribute)];
  if (rate && rate !== "—") parts.push(`borrow rate ${rate}%`);
  parts.push(rule201Line(short.rule201));
  return parts.join(" · ");
}

function positive(value: string): boolean {
  const d = parseDecimalInput(value);
  return d !== null && decimalSign(d) > 0;
}

/** True when this analysis means the draft opens (or adds to) a short. */
export function opensShort(short: ShortAnalysis | null): short is ShortAnalysis {
  return short !== null && positive(short.shortQty);
}

/** True when Rust blocked the short: the ticket must disable Preview and Add to batch. */
export function shortBlocked(short: ShortAnalysis | null): boolean {
  return short !== null && !short.allowed && (positive(short.shortQty) || !!short.blockReason);
}

function Mono({ children }: { children: string }) {
  return <span className="font-num whitespace-pre tabular-nums">{children}</span>;
}

/** The blocked sentence with the symbol in mono, kept exact (OSI padding included). */
export function BlockedShortText({
  short,
  symbol,
}: {
  short: ShortAnalysis | null;
  symbol: string;
}) {
  const reason = reasonOf(short);
  const text = BLOCK_REASON_TEXT[reason];
  return reason === "option_writing" ? (
    <>
      Can't sell <Mono>{symbol}</Mono> to open: {text}.
    </>
  ) : (
    <>
      Can't short <Mono>{symbol}</Mono>: {text}.
    </>
  );
}

export type ShortCalloutProps = {
  short: ShortAnalysis | null;
  /** Ticker or OSI symbol, shown exactly. */
  symbol: string;
};

export function ShortCallout({ short, symbol }: ShortCalloutProps) {
  if (!short) return null;

  if (shortBlocked(short)) {
    return (
      <Callout tone="loss" role="alert" data-testid="short-callout">
        <span className="font-semibold">
          <BlockedShortText short={short} symbol={symbol} />
        </span>
      </Callout>
    );
  }

  if (!opensShort(short)) return null;

  const n = fmtQty(short.shortQty);
  const h = fmtQty(short.closeQty);
  const split = positive(short.closeQty);
  return (
    <Callout tone="live" data-testid="short-callout" title={<>This opens a short of {n} shares.</>}>
      {split && (
        <p>
          You hold {h}, so this is split into two orders: <Mono>{`SELL ${h} · CLOSE`}</Mono> and{" "}
          <Mono>{`SELL ${n} · OPEN`}</Mono>.
        </p>
      )}
      <p>{shortFactsLine(short)}</p>
    </Callout>
  );
}
