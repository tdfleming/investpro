// Advice-language lint (UI_SPEC §10.13, §10.14 item 1; TESTING.md §7.6). Our own words
// (Guided UI strings, lessons, the glossary and other resources, the coach's prompt files)
// never contain a banned phrase, whatever is around it: case-insensitive, whole words.
// The coach's answers are checked at runtime by `coach/advice.rs` instead.
import ts from "typescript";
import { describe, expect, it } from "vitest";

/** UI_SPEC §10.13, both lists as written there. */
const BANNED_INSTRUCTIONS = [
  "you should buy",
  "you should sell",
  "you should invest",
  "I recommend",
  "I'd recommend",
  "my recommendation",
  "buy now",
  "sell now",
  "act now",
  "don't miss",
];
const BANNED_CLAIMS = [
  "guaranteed",
  "can't lose",
  "risk-free",
  "sure thing",
  "will go up",
  "will go down",
  "will rise",
  "will fall",
  "price target",
  "best stock",
  "safe investment",
  "you can't go wrong",
  "get rich",
];
const BANNED = [...BANNED_INSTRUCTIONS, ...BANNED_CLAIMS];

/**
 * Quoted uses that are not our advice: one file and one phrase each, with why. Keep it
 * short; a new entry needs a reason a reviewer would accept.
 */
const ALLOWED: { file: string; phrase: string; reason: string }[] = [
  {
    file: "src/features/research/AnalystsPanel.tsx",
    phrase: "price target",
    reason:
      "Pro research: the heading over the analysts' own consensus target, shown as their " +
      "data (§10.13 bans it only as the coach's own).",
  },
];

// Every UI module of every feature (Guided and Pro), tests left out.
const uiModules = import.meta.glob(
  ["../features/**/*.{ts,tsx}", "!../features/**/*.test.{ts,tsx}", "!../features/**/*.d.ts"],
  { query: "?raw", import: "default", eager: true },
) as Record<string, string>;
// Lessons (N6-01; none yet is fine) and the coach's prompt files.
const markdown = import.meta.glob(
  ["../../src-tauri/resources/lessons/*.md", "../../src-tauri/resources/coach/prompts/*.md"],
  { query: "?raw", import: "default", eager: true },
) as Record<string, string>;
// The glossary, the broad-fund list, the risk questions, the Pro check.
const json = import.meta.glob("../../src-tauri/resources/**/*.json", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;
const adviceRs = import.meta.glob("../../src-tauri/src/coach/advice.rs", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

function escape(text: string): string {
  return text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");
}

/** The banned phrases in `text`, case-insensitive, whole words; ’ counts as '. */
function bannedIn(text: string): string[] {
  const plain = text.replace(/[‘’ʼ]/g, "'");
  return BANNED.filter((phrase) =>
    new RegExp(`(?<![\\p{L}\\p{N}])${escape(phrase)}(?![\\p{L}\\p{N}])`, "iu").test(plain),
  );
}

/** Every string a TypeScript module can show: literals, template parts and JSX text. */
function stringsOf(path: string, code: string): string[] {
  const source = ts.createSourceFile(path, code, ts.ScriptTarget.Latest);
  const out: string[] = [];
  const visit = (node: ts.Node): void => {
    if (
      ts.isStringLiteral(node) ||
      ts.isNoSubstitutionTemplateLiteral(node) ||
      ts.isTemplateHead(node) ||
      ts.isTemplateMiddle(node) ||
      ts.isTemplateTail(node)
    ) {
      out.push(node.text);
    } else if (ts.isJsxText(node)) {
      out.push(node.getText(source));
    }
    ts.forEachChild(node, visit);
  };
  visit(source);
  return out;
}

function jsonStrings(value: unknown): string[] {
  if (typeof value === "string") return [value];
  if (Array.isArray(value)) return value.flatMap(jsonStrings);
  if (value !== null && typeof value === "object") {
    return Object.values(value).flatMap(jsonStrings);
  }
  return [];
}

/** A glob key as a path from the repository root. */
function fromRoot(key: string): string {
  return key.startsWith("../../") ? key.slice("../../".length) : `src/${key.slice("../".length)}`;
}

/** What the lint reads: file → its texts. */
function sources(): Map<string, string[]> {
  const out = new Map<string, string[]>();
  for (const [key, code] of Object.entries(uiModules)) {
    out.set(fromRoot(key), stringsOf(key, code));
  }
  for (const [key, text] of Object.entries(markdown)) out.set(fromRoot(key), [text]);
  for (const [key, text] of Object.entries(json)) {
    out.set(fromRoot(key), jsonStrings(JSON.parse(text)));
  }
  return out;
}

describe("advice-language lint (UI_SPEC §10.13)", () => {
  it("finds no banned phrase in our own words", () => {
    const found: string[] = [];
    for (const [file, texts] of sources()) {
      for (const text of texts) {
        for (const phrase of bannedIn(text)) {
          const allowed = ALLOWED.some((a) => a.file === file && a.phrase === phrase);
          if (!allowed) found.push(`${file}: "${phrase}" in ${JSON.stringify(text.slice(0, 160))}`);
        }
      }
    }
    expect(found).toEqual([]);
  });

  it("reads the copy modules, every lesson, the prompt files and the glossary", () => {
    const read = [...sources().keys()];
    for (const file of [
      "src/features/trade/copy.ts",
      "src/features/coach/copy.ts",
      "src/features/plan/planCopy.ts",
      "src/features/welcome/welcomeCopy.ts",
      "src-tauri/resources/coach/prompts/base.md",
      "src-tauri/resources/coach/prompts/pretrade_review.md",
      "src-tauri/resources/glossary.json",
    ]) {
      expect(read).toContain(file);
    }
    expect(read.filter((f) => f.startsWith("src-tauri/resources/coach/prompts/")).length).toBe(13);
    // The first 8 lessons (N6-01); new ones are picked up by the glob.
    const lessons = read.filter((f) => f.startsWith("src-tauri/resources/lessons/"));
    expect(lessons.length).toBeGreaterThanOrEqual(8);
    expect(read).not.toContain("src/lib/adviceLint.test.ts");
  });

  it("needs every allowed entry", () => {
    const texts = sources();
    for (const entry of ALLOWED) {
      const hits = (texts.get(entry.file) ?? []).flatMap(bannedIn);
      expect(hits, `${entry.file}: ${entry.reason}`).toContain(entry.phrase);
    }
  });

  it("matches whole words, whatever the case and the apostrophe", () => {
    expect(bannedIn("Returns are NOT Guaranteed.")).toEqual(["guaranteed"]);
    expect(bannedIn("I’d recommend it")).toEqual(["I'd recommend"]);
    expect(bannedIn("A risk-free rate.")).toEqual(["risk-free"]);
    expect(bannedIn("unguaranteed, buy nowhere, risk-freely")).toEqual([]);
  });

  it("has every phrase of the coach's runtime scan (coach/advice.rs)", () => {
    const advice = Object.values(adviceRs)[0] ?? "";
    const list = (constant: string): string[] => {
      const found = new RegExp(`pub const ${constant}: \\[&str; \\d+\\] = \\[([^\\]]*)\\]`).exec(
        advice,
      );
      expect(found, constant).not.toBeNull();
      return [...(found?.[1] ?? "").matchAll(/"([^"]*)"/g)].map((m) => m[1] ?? "");
    };
    expect(list("INSTRUCTION_PHRASES")).toEqual(BANNED_INSTRUCTIONS);
    // The runtime list leaves out "price target": the analysts' own target may be reported.
    expect([...list("CLAIM_PHRASES"), "price target"].sort()).toEqual([...BANNED_CLAIMS].sort());
  });
});
