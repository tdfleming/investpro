import {
  Fragment,
  memo,
  useEffect,
  useId,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type ReactNode,
} from "react";
import { fmtMoney, fmtPct, fmtPctRaw, fmtPrice, fmtQty, fmtSignedMoney } from "../lib/format";
import type { Citation, CitationSource, Figure } from "../lib/types";
import { cx } from "./cx";
import { parseRichText, type RichInline, type RichSpan } from "./richTextParser";

const SOURCE_LABEL: Record<CitationSource, string> = {
  positions: "Your holdings",
  balances: "Your balances",
  plan: "Your plan",
  profile: "Your About you answers",
  quote: "Market quote",
  fundamentals: "Company data",
  news: "News",
  transcript: "Earnings call transcript",
  analysts: "Analyst ratings",
  events: "Company events",
  journal: "Your journal",
  lesson: "Lesson",
  glossary: "Glossary",
  portfolio_history: "Your portfolio history",
  paper: "Your practice account",
};

/** The IPC types (IPC.md `commands/coach.rs`), under the component's own names. */
export type RichTextSource = CitationSource;
export type RichTextFigure = Figure;
export type RichTextCitation = Citation;

export type RichTextProps = {
  /** Restricted markdown (UI_SPEC §10.12). Untrusted: anything else in it is literal text. */
  text: string;
  /** `CoachAnswer.figures`, for `{{fig:<id>}}`. Unknown ids render nothing. */
  figures?: Readonly<Record<string, RichTextFigure>>;
  /** `CoachAnswer.citations`, for `[[c:<id>]]`. Unknown ids render nothing. */
  citations?: readonly RichTextCitation[];
  /** `CoachAnswer.unverified`: spans of `text` in UTF-16 code units (string indexes). */
  unverified?: readonly RichSpan[];
  /** While the answer is still arriving: show `text` raw, without parsing it. */
  streaming?: boolean;
  className?: string;
};

const UNVERIFIED_TIP = "Not checked against your data";

const pad = (n: number) => String(n).padStart(2, "0");

/** "2026-12-10" stays as it is (no time zone shift); a timestamp becomes the local date. */
function dateText(iso: string): string {
  if (/^\d{4}-\d{2}-\d{2}$/.test(iso)) return iso;
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return iso;
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}`;
}

/** As `dateText`, plus the local time for a timestamp: "2026-12-10 14:30". */
function asOfText(iso: string): string {
  const date = dateText(iso);
  if (date === iso) return iso;
  const d = new Date(iso);
  return `${date} ${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

function figureText({ value, format }: RichTextFigure): string {
  switch (format) {
    case "money":
      return fmtMoney(value);
    case "signedMoney":
      return fmtSignedMoney(value);
    case "price":
      return fmtPrice(value);
    case "qty":
      return fmtQty(value);
    case "pct":
      return fmtPct(value);
    case "pctRaw":
      return fmtPctRaw(value);
    case "date":
      return dateText(value);
    case "text":
      return value;
  }
}

const EDGE_PX = 8;

/** The right edge (px) of what can be seen around `el`: its nearest scroll box or the window. */
function visibleRight(el: HTMLElement): number {
  for (let p = el.parentElement; p; p = p.parentElement) {
    if (getComputedStyle(p).overflowX !== "visible") {
      return Math.min(p.getBoundingClientRect().left + p.clientWidth, window.innerWidth);
    }
  }
  return window.innerWidth;
}

type TipProps = {
  tip: string;
  kind: "figure" | "citation" | "unverified";
  className: string;
  children: ReactNode;
};

/** Focusable text with a tooltip on hover and focus; Esc closes it (same pattern as `Term`). */
function Tip({ tip, kind, className, children }: TipProps) {
  const tipId = useId();
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const [dismissed, setDismissed] = useState(false);
  const open = (hovered || focused) && !dismissed;
  const tipRef = useRef<HTMLSpanElement>(null);

  // Near the right edge (the dock is narrow), move the tooltip left so it isn't cut off.
  useLayoutEffect(() => {
    const el = tipRef.current;
    if (!el) return;
    el.style.translate = "";
    if (!open) return;
    const over = el.getBoundingClientRect().right - (visibleRight(el) - EDGE_PX);
    if (over > 0) el.style.translate = `-${Math.ceil(over)}px 0`;
  }, [open, tip]);

  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") setDismissed(true);
    };
    document.addEventListener("keydown", onKey);
    return () => document.removeEventListener("keydown", onKey);
  }, [open]);

  return (
    <span
      className="relative"
      onMouseEnter={() => {
        setHovered(true);
        setDismissed(false);
      }}
      onMouseLeave={() => setHovered(false)}
      onFocus={() => {
        setFocused(true);
        setDismissed(false);
      }}
      onBlur={() => setFocused(false)}
    >
      {/* `dir` isolates the value, so bidi control characters in the model's text around it
          can't reorder its digits. */}
      <span dir="ltr" tabIndex={0} aria-describedby={tipId} data-rich={kind} className={className}>
        {children}
      </span>
      <span
        ref={tipRef}
        hidden={!open}
        role="tooltip"
        id={tipId}
        className="absolute top-full left-0 z-50 mt-1 w-max max-w-[320px] rounded-md border border-line bg-s3 p-3 text-left font-ui text-[13px] leading-snug font-normal break-words whitespace-normal text-text not-italic"
      >
        {tip}
      </span>
    </span>
  );
}

/**
 * A citation chip: "{label} · {date}", with the source in its tooltip (UI_SPEC §10.12). A news
 * headline is the publisher's words: it is only in the tooltip, and marked as such.
 */
export function CitationChip({ citation: c }: { citation: Citation }) {
  const details = [
    SOURCE_LABEL[c.source],
    c.headline && `The article's own headline: "${c.headline}"`,
    c.newsUrl,
  ];
  return (
    <Tip
      kind="citation"
      tip={details.filter(Boolean).join(" · ")}
      className="cursor-help rounded-pill bg-s2 box-decoration-clone px-1.5 py-0.5 text-[11px] font-normal text-muted not-italic"
    >
      {`${c.label} · ${dateText(c.asOf)}`}
    </Tip>
  );
}

type Refs = {
  figures: ReadonlyMap<string, RichTextFigure>;
  citations: ReadonlyMap<string, RichTextCitation>;
};

/** One inline node, or `null` when it shows nothing (an unknown id, empty emphasis). */
function renderNode(n: RichInline, key: number, refs: Refs): ReactNode {
  switch (n.kind) {
    case "text":
      return n.unverified ? (
        <Tip
          key={key}
          kind="unverified"
          tip={UNVERIFIED_TIP}
          className="cursor-help underline decoration-live decoration-dotted underline-offset-2"
        >
          {n.text}
        </Tip>
      ) : (
        <Fragment key={key}>{n.text}</Fragment>
      );
    case "break":
      return <br key={key} />;
    case "figure": {
      const f = refs.figures.get(n.id);
      if (!f) return null;
      return (
        <Tip
          key={key}
          kind="figure"
          tip={`${f.label} · ${SOURCE_LABEL[f.source]} · ${asOfText(f.asOf)}`}
          className="cursor-help font-num tabular-nums underline decoration-muted decoration-dotted underline-offset-2"
        >
          {figureText(f)}
        </Tip>
      );
    }
    case "citation": {
      const c = refs.citations.get(n.id);
      if (!c) return null;
      return <CitationChip key={key} citation={c} />;
    }
    case "bold":
    case "italic": {
      const children = renderInline(n.children, refs);
      if (children.length === 0) return null;
      return n.kind === "bold" ? (
        <strong key={key} className="font-semibold">
          {children}
        </strong>
      ) : (
        <em key={key}>{children}</em>
      );
    }
  }
}

/** Nodes that show nothing are left out, so a caller can tell when a block is empty. */
function renderInline(nodes: readonly RichInline[], refs: Refs): ReactNode[] {
  return nodes.map((n, i) => renderNode(n, i, refs)).filter((n) => n !== null);
}

function renderItems(items: readonly RichInline[][], refs: Refs): ReactNode[] {
  return items.map((item, i) => <li key={i}>{renderInline(item, refs)}</li>);
}

/**
 * UI_SPEC §10.12 restricted renderer for coach answers, plan summaries and lessons. The text
 * is untrusted model output: only the listed constructs become elements, everything else
 * (links, images, HTML, code, tables) is shown as typed, escaped by React.
 */
export const RichText = memo(function RichText({
  text,
  figures,
  citations,
  unverified,
  streaming = false,
  className,
}: RichTextProps) {
  const blocks = useMemo(
    () => (streaming ? [] : parseRichText(text, unverified)),
    [text, unverified, streaming],
  );
  // Maps, so an id such as "constructor" can't find anything that isn't in the data.
  const refs = useMemo<Refs>(
    () => ({
      figures: new Map(Object.entries(figures ?? {})),
      citations: new Map((citations ?? []).map((c) => [c.id, c])),
    }),
    [figures, citations],
  );

  const box = "min-w-0 text-[14px] leading-6 break-words text-text";
  if (streaming) {
    return <div className={cx(box, "whitespace-pre-wrap", className)}>{text}</div>;
  }

  return (
    <div className={cx(box, "flex flex-col gap-3", className)}>
      {blocks.map((b, key) => {
        if (b.kind === "bullets") {
          return (
            <ul key={key} className="flex list-disc flex-col gap-1 pl-5">
              {renderItems(b.items, refs)}
            </ul>
          );
        }
        if (b.kind === "numbers") {
          return (
            <ol key={key} start={b.start} className="flex list-decimal flex-col gap-1 pl-7">
              {renderItems(b.items, refs)}
            </ol>
          );
        }
        const children = renderInline(b.children, refs);
        if (children.length === 0) return null;
        return b.kind === "heading" ? (
          <h3 key={key} className="text-[15px] font-semibold">
            {children}
          </h3>
        ) : (
          <p key={key}>{children}</p>
        );
      })}
    </div>
  );
});
