/*
 * Parser for the UI_SPEC §10.12 restricted subset. The input is untrusted model output, so:
 *   - it only ever yields the node kinds below; anything else stays literal text;
 *   - it is a left-to-right pass with bounded look-ahead and a stack of at most two open
 *     emphasis markers (one bold, one italic), so time and output are linear in the input;
 *   - emphasis nests at most one level (italic in bold, or bold in italic); nothing recurses.
 */

/** A slice `[start, end)` of the source, in UTF-16 code units (JavaScript string indexes). */
export type RichSpan = { start: number; end: number };

export type RichInline =
  | { kind: "text"; text: string; unverified: boolean }
  | { kind: "break" }
  | { kind: "figure"; id: string }
  | { kind: "citation"; id: string }
  | { kind: "bold" | "italic"; children: RichInline[] };

export type RichBlock =
  | { kind: "paragraph" | "heading"; children: RichInline[] }
  | { kind: "bullets"; items: RichInline[][] }
  | { kind: "numbers"; start: number; items: RichInline[][] };

type Mark = "bold" | "italic";
/** `role` stays undefined for a marker that never paired up: it is literal text. */
type Marker = { start: number; end: number; mark: Mark; role?: "open" | "close" };
type Token = { start: number; end: number; node: RichInline };

const HEADING = /^### +(?=\S)/;
const BULLET = /^- +(?=\S)/;
const NUMBER = /^(\d{1,9})\. +(?=\S)/;

// Ids are bounded and can't contain their own delimiters, so a failed match costs O(1).
const FIGURE = /\{\{fig:([^{}\r\n]{0,128})\}\}/y;
const CITATION = /\[\[c:([^[\]\r\n]{0,128})\]\]/y;

const MARK_SIZE: Record<Mark, number> = { bold: 2, italic: 1 };

const isWordChar = (c: string | undefined) => c !== undefined && /[A-Za-z0-9]/.test(c);
const isSpace = (c: string | undefined) => c === undefined || /\s/.test(c);

/** Drops unusable spans, then sorts and merges the rest. */
export function normalizeSpans(spans: readonly RichSpan[], length: number): RichSpan[] {
  const usable = spans
    .filter((s) => Number.isInteger(s.start) && Number.isInteger(s.end))
    .map((s) => ({ start: Math.max(0, s.start), end: Math.min(length, s.end) }))
    .filter((s) => s.start < s.end)
    .sort((a, b) => a.start - b.start);
  const out: RichSpan[] = [];
  for (const s of usable) {
    const last = out[out.length - 1];
    if (last && s.start <= last.end) last.end = Math.max(last.end, s.end);
    else out.push(s);
  }
  return out;
}

function openMark(stack: Marker[], start: number, mark: Mark): Marker {
  // A newer opener of the same kind wins; the older one stays literal.
  const i = stack.findIndex((m) => m.mark === mark);
  if (i >= 0) stack.splice(i, 1);
  const marker: Marker = { start, end: start + MARK_SIZE[mark], mark };
  stack.push(marker);
  return marker;
}

function closeMark(stack: Marker[], start: number, mark: Mark): Marker | null {
  const i = stack.findIndex((m) => m.mark === mark);
  if (i < 0) return null;
  stack[i].role = "open";
  stack.length = i; // an unclosed marker inside it stays literal
  return { start, end: start + MARK_SIZE[mark], mark, role: "close" };
}

/**
 * The markers a run of asterisks `src[at, end)` opens or closes. `stack` holds the open
 * markers, outermost first, never more than one of each kind.
 */
function readStars(
  src: string,
  at: number,
  end: number,
  from: number,
  to: number,
  stack: Marker[],
): Marker[] {
  const before = at > from ? src[at - 1] : undefined;
  const after = end < to ? src[end] : undefined;
  // Markers hug their text and sit at a word edge, so "5 * 3" and "2*3*4" stay as typed.
  const canOpen = !isSpace(after) && !isWordChar(before);
  const canClose = !isSpace(before) && !isWordChar(after);

  if (end - at === 3) {
    if (canClose && stack.length === 2) {
      const [outer, inner] = stack;
      return [
        closeMark(stack, at, inner.mark),
        closeMark(stack, at + MARK_SIZE[inner.mark], outer.mark),
      ].filter((m) => m !== null);
    }
    if (canOpen && stack.length === 0) {
      return [openMark(stack, at, "bold"), openMark(stack, at + 2, "italic")];
    }
    return [];
  }
  if (end - at > 3) return [];
  const mark: Mark = end - at === 2 ? "bold" : "italic";
  const closed = canClose ? closeMark(stack, at, mark) : null;
  if (closed) return [closed];
  return canOpen ? [openMark(stack, at, mark)] : [];
}

/** Unverified spans plus the position reached in them (text is visited in source order). */
type SpanCursor = { spans: readonly RichSpan[]; i: number };

/** Adds `src[from, to)` as text, split where an unverified span starts or ends. */
function pushText(out: RichInline[], src: string, from: number, to: number, cursor: SpanCursor) {
  let at = from;
  while (at < to) {
    while (cursor.i < cursor.spans.length && cursor.spans[cursor.i].end <= at) cursor.i += 1;
    const span: RichSpan | undefined = cursor.spans[cursor.i];
    const unverified = span !== undefined && span.start <= at;
    const end = span === undefined ? to : Math.min(to, unverified ? span.end : span.start);
    out.push({ kind: "text", text: src.slice(at, end), unverified });
    at = end;
  }
}

function parseInline(src: string, from: number, to: number, cursor: SpanCursor): RichInline[] {
  // Pass 1: find the tokens and pair up the emphasis markers.
  const found: (Marker | Token)[] = [];
  const stack: Marker[] = [];
  let i = from;
  while (i < to) {
    const c = src[i];
    if (c === "*") {
      let end = i + 1;
      while (end < to && src[end] === "*") end += 1;
      found.push(...readStars(src, i, end, from, to, stack));
      i = end;
      continue;
    }
    if (c === "\n" || (c === "\r" && src[i + 1] === "\n" && i + 1 < to)) {
      const end = c === "\n" ? i + 1 : i + 2;
      found.push({ start: i, end, node: { kind: "break" } });
      i = end;
      continue;
    }
    if (c === "{" || c === "[") {
      const re = c === "{" ? FIGURE : CITATION;
      re.lastIndex = i;
      const m = re.exec(src);
      // An id can't hold a line break, so a match never runs past the block.
      if (m) {
        const end = i + m[0].length;
        found.push({
          start: i,
          end,
          node: { kind: c === "{" ? "figure" : "citation", id: m[1] },
        });
        i = end;
        continue;
      }
    }
    i += 1;
  }

  // Pass 2: build the tree (at most two deep).
  const root: RichInline[] = [];
  const open: RichInline[][] = [root];
  let at = from;
  for (const f of found) {
    if ("mark" in f && f.role === undefined) continue;
    const parent = open[open.length - 1];
    pushText(parent, src, at, f.start, cursor);
    at = f.end;
    if ("node" in f) {
      parent.push(f.node);
    } else if (f.role === "open") {
      const children: RichInline[] = [];
      parent.push({ kind: f.mark, children });
      open.push(children);
    } else {
      open.pop();
    }
  }
  pushText(root, src, at, to, cursor);
  return root;
}

/** Parses `src` into blocks. `unverified` are the C-5 spans of `src`, in UTF-16 code units. */
export function parseRichText(src: string, unverified: readonly RichSpan[] = []): RichBlock[] {
  const cursor: SpanCursor = { spans: normalizeSpans(unverified, src.length), i: 0 };
  const blocks: RichBlock[] = [];
  let paraStart = -1;
  let paraEnd = -1;

  const endParagraph = () => {
    if (paraStart < 0) return;
    blocks.push({ kind: "paragraph", children: parseInline(src, paraStart, paraEnd, cursor) });
    paraStart = -1;
  };

  let at = 0;
  while (at < src.length) {
    const nl = src.indexOf("\n", at);
    const next = nl < 0 ? src.length : nl + 1;
    let end = nl < 0 ? src.length : nl;
    if (end > at && src[end - 1] === "\r") end -= 1;
    const line = src.slice(at, end);

    const heading = HEADING.exec(line);
    const bullet = BULLET.exec(line);
    const number = NUMBER.exec(line);
    const prefix = heading ?? bullet ?? number;
    if (prefix) {
      endParagraph();
      const children = parseInline(src, at + prefix[0].length, end, cursor);
      const last: RichBlock | undefined = blocks[blocks.length - 1];
      // Items separated only by blank lines are still one list.
      if (heading) blocks.push({ kind: "heading", children });
      else if (bullet) {
        if (last?.kind === "bullets") last.items.push(children);
        else blocks.push({ kind: "bullets", items: [children] });
      } else if (number) {
        if (last?.kind === "numbers") last.items.push(children);
        else
          blocks.push({
            kind: "numbers",
            start: Number.parseInt(number[1], 10),
            items: [children],
          });
      }
    } else if (line.trim() === "") {
      endParagraph();
    } else {
      if (paraStart < 0) paraStart = at;
      paraEnd = end;
    }
    at = next;
  }
  endParagraph();
  return blocks;
}
