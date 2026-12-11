import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../lib/ipc";
import { createQueryClient } from "../lib/queryClient";
import type { GlossaryTerm } from "../lib/types";
import { Term, type TermProps } from "./Term";

vi.mock("../lib/ipc", () => ({ learnGlossary: vi.fn() }));
const learnGlossary = vi.mocked(ipc.learnGlossary);

const SHORT = "A small piece of ownership in one company.";
const GLOSSARY: GlossaryTerm[] = [
  { id: "stock", term: "Stock", short: SHORT, long: "Longer text." },
  {
    id: "index-fund",
    term: "Index fund",
    short: "A fund that follows a market index.",
    long: "Longer text.",
    lessonId: "what-is-a-fund",
  },
];

function renderTerm(props: Partial<TermProps> = {}, text = "stock") {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <p>
        Buy a{" "}
        <Term termId="stock" {...props}>
          {text}
        </Term>{" "}
        today. <button type="button">Elsewhere</button>
      </p>
    </QueryClientProvider>,
  );
}

async function findTerm(name = "stock") {
  await screen.findByText(name);
  // Wait for the glossary to load (the plain fallback has no tabindex).
  await vi.waitFor(() => expect(screen.getByText(name)).toHaveAttribute("tabindex", "0"));
  return screen.getByText(name);
}

const tooltip = () => screen.getByRole("tooltip", { hidden: true });

describe("Term", () => {
  beforeEach(() => {
    learnGlossary.mockReset().mockResolvedValue(GLOSSARY);
  });

  it("is a focusable, dotted-underlined term described by its short definition", async () => {
    renderTerm();
    const term = await findTerm();
    expect(term.className).toContain("underline");
    expect(term.className).toContain("decoration-dotted");
    expect(term.className).toContain("decoration-muted");
    expect(term.className).toContain("decoration-1");
    expect(term).not.toHaveAttribute("role");
    // Screen readers get the definition even before it is shown.
    expect(term).toHaveAttribute("aria-describedby", tooltip().id);
    expect(term).toHaveAccessibleDescription(SHORT);
    expect(tooltip()).not.toBeVisible();
    expect(learnGlossary).toHaveBeenCalledTimes(1);
  });

  it("uses tokens for the popup: --s3 background, 320 px max width", async () => {
    renderTerm();
    await findTerm();
    const popup = tooltip().parentElement as HTMLElement;
    expect(popup.className).toContain("bg-s3");
    expect(popup.className).toContain("max-w-[320px]");
    expect(popup.className).not.toMatch(/#[0-9a-f]{3,6}/i);
  });

  it("shows the definition on hover and hides it when the pointer leaves", async () => {
    const user = userEvent.setup();
    renderTerm();
    const term = await findTerm();
    await user.hover(term);
    expect(tooltip()).toBeVisible();
    expect(tooltip()).toHaveTextContent(SHORT);
    await user.unhover(term);
    expect(tooltip()).not.toBeVisible();
  });

  it("shows the definition on keyboard focus, Esc closes it, blur hides it", async () => {
    const user = userEvent.setup();
    renderTerm();
    const term = await findTerm();
    await user.tab();
    expect(term).toHaveFocus();
    expect(tooltip()).toBeVisible();
    await user.keyboard("{Escape}");
    expect(tooltip()).not.toBeVisible();
    expect(term).toHaveFocus();
    // Focusing again re-opens it.
    await user.tab();
    await user.tab({ shift: true });
    expect(term).toHaveFocus();
    expect(tooltip()).toBeVisible();
    await user.tab();
    expect(screen.getByRole("button", { name: "Elsewhere" })).toHaveFocus();
    expect(tooltip()).not.toBeVisible();
  });

  it("Esc also closes a hover tooltip", async () => {
    const user = userEvent.setup();
    renderTerm();
    const term = await findTerm();
    await user.hover(term);
    expect(tooltip()).toBeVisible();
    await user.keyboard("{Escape}");
    expect(tooltip()).not.toBeVisible();
  });

  it("defaults the text to the glossary's term name", async () => {
    render(
      <QueryClientProvider client={createQueryClient()}>
        <Term termId="index-fund" />
      </QueryClientProvider>,
    );
    expect(await findTerm("Index fund")).toHaveAccessibleDescription(
      "A fund that follows a market index.",
    );
  });

  it("renders unknown ids as plain text that isn't a tab stop", async () => {
    renderTerm({ termId: "nope" }, "nope");
    await vi.waitFor(() => expect(learnGlossary).toHaveBeenCalled());
    const el = screen.getByText("nope");
    expect(el).not.toHaveAttribute("tabindex");
    expect(screen.queryByRole("tooltip", { hidden: true })).toBeNull();
  });

  it("offers Read more (linked lesson) and Ask the coach only when wired, keyboard reachable", async () => {
    const user = userEvent.setup();
    const onReadMore = vi.fn();
    const onAskCoach = vi.fn();
    render(
      <QueryClientProvider client={createQueryClient()}>
        <Term termId="index-fund" onReadMore={onReadMore} onAskCoach={onAskCoach} />
      </QueryClientProvider>,
    );
    await findTerm("Index fund");
    await user.tab();
    await user.tab();
    const readMore = screen.getByRole("button", { name: "Read more" });
    expect(readMore).toHaveFocus();
    expect(tooltip()).toBeVisible();
    await user.click(readMore);
    expect(onReadMore).toHaveBeenCalledWith("what-is-a-fund");
    await user.click(screen.getByRole("button", { name: "Ask the coach about this" }));
    expect(onAskCoach).toHaveBeenCalledWith("index-fund", "Index fund");
  });

  it("has no actions when the term has no lesson and the coach is off", async () => {
    const user = userEvent.setup();
    renderTerm({ onReadMore: vi.fn() });
    const term = await findTerm();
    await user.hover(term);
    expect(screen.queryByRole("button", { name: "Read more" })).toBeNull();
    expect(screen.queryByRole("button", { name: "Ask the coach about this" })).toBeNull();
  });
});
