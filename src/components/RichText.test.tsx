import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";
import { RichText, type RichTextCitation, type RichTextFigure } from "./RichText";
import source from "./RichText.tsx?raw";
import { normalizeSpans, parseRichText, type RichInline } from "./richTextParser";

const fig = (
  value: string,
  format: RichTextFigure["format"],
  label = "Weight after",
): RichTextFigure => ({ value, format, label, source: "positions", asOf: "2026-12-10" });

const FIGURES: Record<string, RichTextFigure> = {
  "weight_after:AAPL": fig("12.4", "pctRaw"),
  cash: fig("148203.17", "money", "Cash"),
};

const CITATIONS: RichTextCitation[] = [
  {
    id: "n1",
    source: "news",
    label: "Example Wire",
    asOf: "2026-12-09",
    newsUrl: "https://x.y/z",
    headline: "Buy Apple now",
  },
  { id: "p1", source: "plan", label: "My plan", asOf: "2026-12-01" },
];

function html(text: string, props: Partial<Parameters<typeof RichText>[0]> = {}) {
  const { container } = render(<RichText text={text} {...props} />);
  return container.firstElementChild as HTMLElement;
}

/** Everything the subset may ever create. */
const ALLOWED = new Set(["DIV", "P", "BR", "STRONG", "EM", "UL", "OL", "LI", "H3", "SPAN"]);
function expectOnlyAllowed(root: HTMLElement) {
  for (const el of root.querySelectorAll("*")) {
    expect(ALLOWED.has(el.tagName), el.tagName).toBe(true);
    for (const a of el.getAttributeNames()) {
      expect(a).toMatch(/^(class|start|dir|tabindex|aria-describedby|data-rich|hidden|role|id)$/);
    }
  }
}

describe("RichText: supported constructs", () => {
  it("splits paragraphs on blank lines and keeps single line breaks", () => {
    const root = html("One\ntwo\n\n \nThree\r\nfour\r\n\r\nFive");
    const ps = [...root.querySelectorAll("p")];
    expect(ps.map((p) => p.innerHTML)).toEqual(["One<br>two", "Three<br>four", "Five"]);
  });

  it("renders bold, italic and one level of nesting", () => {
    const root = html("**bold** *italic* **a *b* c** *d **e** f* ***g***");
    const strip = root.innerHTML.replace(/ class="[^"]*"/g, "");
    expect(strip).toBe(
      "<p><strong>bold</strong> <em>italic</em> <strong>a <em>b</em> c</strong> " +
        "<em>d <strong>e</strong> f</em> <strong><em>g</em></strong></p>",
    );
  });

  it("marks emphasis across a line break inside a paragraph, not across paragraphs", () => {
    expect(html("**a\nb**").querySelector("strong")?.innerHTML).toBe("a<br>b");
    const root = html("**a\n\nb**");
    expect(root.querySelector("strong")).toBeNull();
    expect(root).toHaveTextContent("**ab**");
  });

  it("renders one-level bullet and numbered lists", () => {
    const root = html("Intro\n- one\n- **two**\n\n- three\n\n3. c\n4. d\nAfter");
    const [ul] = root.querySelectorAll("ul");
    expect([...ul.querySelectorAll("li")].map((li) => li.textContent)).toEqual([
      "one",
      "two",
      "three",
    ]);
    const ol = root.querySelector("ol");
    expect(ol).toHaveAttribute("start", "3");
    expect(ol?.querySelectorAll("li")).toHaveLength(2);
    expect([...root.querySelectorAll("p")].map((p) => p.textContent)).toEqual(["Intro", "After"]);
  });

  it("renders ### as a section title", () => {
    const root = html("### What it *does*\nText");
    const h = screen.getByRole("heading", { level: 3, name: "What it does" });
    expect(h).toHaveClass("text-[15px]", "font-semibold");
    expect(root.querySelector("p")).toHaveTextContent("Text");
  });

  it("renders figures from data with the §2 formats and a described tooltip", async () => {
    html("It would be {{fig:weight_after:AAPL}} and **{{fig:cash}}**.", { figures: FIGURES });
    const el = screen.getByText("+12.40%");
    expect(el).toHaveClass("font-num", "decoration-dotted");
    expect(el).toHaveAccessibleDescription("Weight after · Your holdings · 2026-12-10");
    expect(screen.getByText("$148,203.17").closest("strong")).not.toBeNull();

    expect(screen.queryByRole("tooltip")).toBeNull();
    await userEvent.tab();
    expect(el).toHaveFocus();
    expect(screen.getByRole("tooltip")).toBeVisible();
    await userEvent.keyboard("{Escape}");
    expect(screen.queryByRole("tooltip")).toBeNull();
    await userEvent.hover(screen.getByText("$148,203.17"));
    expect(screen.getByRole("tooltip")).toHaveTextContent("Cash · Your holdings · 2026-12-10");
  });

  it.each<[RichTextFigure["format"], string, string]>([
    ["money", "-3564.8", "−$3,564.80"],
    ["signedMoney", "1204.55", "+$1,204.55"],
    ["price", "212.4800", "212.48"],
    ["qty", "1200.50", "1,200.5"],
    ["pct", "0.0065", "+0.65%"],
    ["pctRaw", "2.278", "+2.28%"],
    ["date", "2026-12-10", "2026-12-10"],
    ["text", "**not** {{fig:f}} <b>parsed</b>", "**not** {{fig:f}} <b>parsed</b>"],
  ])("formats a %s figure", (format, value, shown) => {
    const root = html("{{fig:f}}", { figures: { f: fig(value, format) } });
    expect(root.querySelector('[data-rich="figure"]')?.textContent).toBe(shown);
  });

  it("renders citations as focusable chips with the source, a news URL being plain text", () => {
    const root = html("Up.[[c:n1]] [[c:p1]]", { citations: CITATIONS });
    const chip = screen.getByText("Example Wire · 2026-12-09");
    expect(chip).toHaveAttribute("tabindex", "0");
    expect(chip).toHaveClass("text-[11px]", "text-muted", "bg-s2", "rounded-pill");
    expect(chip).toHaveAccessibleDescription(
      'News · The article\'s own headline: "Buy Apple now" · https://x.y/z',
    );
    // Never next to the coach's words.
    expect(chip).not.toHaveTextContent("Buy Apple now");
    expect(screen.getByText("My plan · 2026-12-01")).toHaveAccessibleDescription("Your plan");
    expect(root.querySelector("a")).toBeNull();
  });

  it("underlines exactly the unverified spans, also inside emphasis", () => {
    const text = "Costs $5 or **about 10%**.";
    const at = (s: string) => ({ start: text.indexOf(s), end: text.indexOf(s) + s.length });
    const root = html(text, { unverified: [at("10%"), at("$5")] });
    const marked = [...root.querySelectorAll('[data-rich="unverified"]')];
    expect(marked.map((m) => m.textContent)).toEqual(["$5", "10%"]);
    expect(marked[0]).toHaveClass("decoration-live", "decoration-dotted");
    expect(marked[0]).toHaveAccessibleDescription("Not checked against your data");
    expect(marked[1].closest("strong")).not.toBeNull();
  });

  it("reads unverified spans as UTF-16 indexes and survives bad ones", () => {
    const text = "📈 é $5";
    const start = text.indexOf("$5");
    const root = html(text, {
      unverified: [
        { start, end: 9999 },
        { start: 4, end: 2 },
        { start: Number.NaN, end: 3 },
        { start: -5, end: 0 },
      ],
    });
    expect(root.querySelector('[data-rich="unverified"]')?.textContent).toBe("$5");
    expect(root.querySelectorAll('[data-rich="unverified"]')).toHaveLength(1);
    expect(
      normalizeSpans(
        [
          { start: 4, end: 8 },
          { start: 0, end: 5 },
        ],
        6,
      ),
    ).toEqual([{ start: 0, end: 6 }]);
  });
});

describe("RichText: everything else is literal text", () => {
  it.each([
    ["link", "[click](https://evil.example)"],
    ["bare URL", "https://evil.example/?a=1"],
    ["javascript link", "[x](javascript:alert(1))"],
    ["autolink", "<https://evil.example>"],
    ["reference link", "[x][1]"],
    ["image", "![alt](https://evil.example/p.png)"],
    ["script", "<script>alert(1)</script>"],
    ["img onerror", '<img src=x onerror="alert(1)">'],
    ["inline HTML", "<b>bold</b> &amp; &lt;i&gt;"],
    ["iframe", '<iframe src="https://evil.example"></iframe>'],
    ["inline code", "`code`"],
    ["h1", "# Title"],
    ["h2", "## Title"],
    ["h4", "#### Title"],
    ["heading without a space", "###Title"],
    ["star bullet", "* item"],
    ["plus bullet", "+ item"],
    ["nested bullet", "  - item"],
    ["bullet without a space", "-item"],
    ["paren number", "1) item"],
    ["quote", "> quote"],
    ["table row", "| a | b |"],
    ["rule", "---"],
    ["underscores", "__bold__ _it_"],
    ["strike", "~~no~~"],
    ["backslashes", "a \\- b \\[c\\]"],
    ["multiplication", "2*3*4 and 5 * 3 * 2"],
    ["unclosed bold", "**open"],
    ["unclosed italic", "*open"],
    ["four stars", "****x****"],
    ["stars only", "** ** *** *"],
    ["unfinished figure", "{{fig:cash"],
    ["unfinished citation", "[[c:n1]"],
    ["other braces", "{{cash}} [[n1]] {fig:cash}"],
  ])("%s", (_name, text) => {
    const root = html(text, { figures: FIGURES, citations: CITATIONS });
    expect(root.textContent).toBe(text);
    expect(root.querySelectorAll(":scope *:not(p)")).toHaveLength(0);
  });

  it("shows a code fence as text", () => {
    const root = html("```js\nalert(1)\n```");
    expect(root.querySelector("p")?.innerHTML).toBe("```js<br>alert(1)<br>```");
    expect(root.querySelector("code, pre")).toBeNull();
  });

  it("renders nothing for unknown figure and citation ids", () => {
    const root = html(
      "a{{fig:nope}}b[[c:nope]]c{{fig:constructor}}{{fig:__proto__}}{{fig:}}\n\n**{{fig:nope}}**",
      { figures: FIGURES, citations: CITATIONS },
    );
    expect(root.innerHTML).toBe("<p>abc</p>");
  });

  it("escapes labels and figure text, which are never parsed", () => {
    const root = html("{{fig:f}}[[c:c]]", {
      figures: { f: fig("<img src=x>", "text", "<b>L</b>") },
      citations: [{ id: "c", source: "news", label: "**<i>x</i>**", asOf: "2026-12-09" }],
    });
    expectOnlyAllowed(root);
    expect(root.querySelector("strong, b, i, img")).toBeNull();
    expect(root).toHaveTextContent("**<i>x</i>** · 2026-12-09");
  });

  it("isolates figures from bidi overrides in the surrounding text", () => {
    const root = html("‮{{fig:cash}}", { figures: FIGURES });
    expect(root.querySelector('[data-rich="figure"]')).toHaveAttribute("dir", "ltr");
  });

  it("never uses raw HTML or links", () => {
    expect(source).not.toMatch(/dangerouslySetInnerHTML|innerHTML|<a[\s>]|href|<img/);
  });
});

describe("RichText: streaming", () => {
  const FULL = "### T\n\n**b {{fig:cash}}** [[c:n1]]\n- x *y*\n1. <b>z</b>";

  it("shows raw text while streaming and parses it once done", () => {
    const props = { figures: FIGURES, citations: CITATIONS };
    const { container, rerender } = render(<RichText text={FULL} streaming {...props} />);
    const root = container.firstElementChild as HTMLElement;
    expect(root.textContent).toBe(FULL);
    expect(root.children).toHaveLength(0);
    expect(root).toHaveClass("whitespace-pre-wrap");
    rerender(<RichText text={FULL} {...props} />);
    expect(screen.getByRole("heading", { name: "T" })).toBeInTheDocument();
    expect(screen.getByText("$148,203.17")).toBeInTheDocument();
  });

  it("is safe on every prefix of an answer (a stopped or cut-off stream)", () => {
    for (let n = 0; n <= FULL.length; n += 1) {
      const { container, unmount } = render(
        <RichText text={FULL.slice(0, n)} figures={FIGURES} citations={CITATIONS} />,
      );
      expectOnlyAllowed(container.firstElementChild as HTMLElement);
      unmount();
    }
  });

  it("renders an empty answer as nothing", () => {
    expect(html("")).toBeEmptyDOMElement();
    expect(html(" \n\n ")).toBeEmptyDOMElement();
  });
});

describe("richTextParser: hostile input", () => {
  /** Text content, depth and node count without recursion limits getting in the way. */
  function measure(nodes: readonly RichInline[], depth = 0): { depth: number; count: number } {
    let max = depth;
    let count = 0;
    for (const n of nodes) {
      count += 1;
      if ("children" in n) {
        const m = measure(n.children, depth + 1);
        max = Math.max(max, m.depth);
        count += m.count;
      }
    }
    return { depth: max, count };
  }

  const N = 200_000;
  const CASES: [string, string][] = [
    ["one long line", "a".repeat(N)],
    ["stars", "*".repeat(N)],
    ["spaced stars", "* ".repeat(N / 2)],
    ["unclosed bold", "**a ".repeat(N / 4)],
    ["unclosed italic", "*a ".repeat(N / 4)],
    ["alternating openers", "**a *b ".repeat(N / 7)],
    ["closers only", "a** b* ".repeat(N / 7)],
    ["triple stars", "***a ".repeat(N / 5)],
    ["nested emphasis", "**a *b ".repeat(N / 14) + "c* d** ".repeat(N / 14)],
    ["open braces", "{".repeat(N)],
    ["unclosed figures", "{{fig:".repeat(N / 6)],
    ["unclosed citations", "[[c:".repeat(N / 4)],
    ["endless id", "{{fig:" + "x".repeat(N)],
    ["open brackets", "[".repeat(N)],
    ["newlines", "\n".repeat(N)],
    ["carriage returns", "\r".repeat(N)],
    ["short lines", "a\n".repeat(N / 2)],
    ["spaces", " ".repeat(N)],
    ["heading then spaces", "### " + " ".repeat(N)],
    ["bullets", "- a\n".repeat(N / 4)],
    ["deep indents", "  ".repeat(N / 4) + "- a"],
    ["digits", "1".repeat(N) + ". a"],
    ["quotes", ">".repeat(N)],
    ["tags", "<div>".repeat(N / 5)],
  ];

  it.each(CASES)("%s: linear and shallow", (_name, text) => {
    const started = performance.now();
    const blocks = parseRichText(text);
    // Quadratic work on 200,000 characters takes far longer than this; linear takes ms.
    expect(performance.now() - started).toBeLessThan(1500);
    let count = 0;
    for (const b of blocks) {
      for (const inline of "items" in b ? b.items : [b.children]) {
        const m = measure(inline);
        expect(m.depth).toBeLessThanOrEqual(2);
        count += m.count;
      }
    }
    expect(count).toBeLessThanOrEqual(text.length);
  });

  it("stays linear with many unverified spans", () => {
    const text = "$1 ".repeat(50_000);
    const spans = Array.from({ length: 50_000 }, (_, i) => ({ start: i * 3, end: i * 3 + 2 }));
    const started = performance.now();
    const [p] = parseRichText(text, spans.reverse());
    expect(performance.now() - started).toBeLessThan(1500);
    expect("children" in p && p.children.length).toBe(100_000);
  });

  it("never loses or invents text: literal characters survive random input", () => {
    const parts = ["*", "**", "***", "a", " ", "$5", "\n", "{{", "}}", "[[", "]]", "- ", "`", "<"];
    let seed = 7;
    const next = (n: number) => {
      seed = (seed * 1103515245 + 12345) % 2147483648;
      return Math.floor((seed / 2147483648) * n);
    };
    const flat = (nodes: readonly RichInline[]): string =>
      nodes
        .map((n) => (n.kind === "text" ? n.text : "children" in n ? flat(n.children) : ""))
        .join("");
    const bare = (s: string) => s.replace(/[*\s-]/g, "");
    for (let run = 0; run < 500; run += 1) {
      const text = Array.from({ length: 30 }, () => parts[next(parts.length)]).join("");
      const out = parseRichText(text)
        .flatMap((b) => ("items" in b ? b.items : [b.children]))
        .map(flat)
        .join("");
      expect(bare(out)).toBe(bare(text));
    }
  });
});
