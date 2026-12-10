import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { PracticeBadge } from "./PracticeBadge";

describe("PracticeBadge", () => {
  it("shows PRACTICE with the full accessible label", () => {
    render(<PracticeBadge />);
    const el = screen.getByRole("img", {
      name: "Practice money: nothing is sent to ClearStreet",
    });
    expect(el).toHaveTextContent("PRACTICE");
  });

  it("uses only the practice tokens", () => {
    render(<PracticeBadge className="ml-1" />);
    const el = screen.getByRole("img");
    for (const cls of [
      "bg-practice-soft",
      "border-practice-line",
      "text-practice",
      "rounded-pill",
      "font-bold",
      "tracking-[0.06em]",
      "ml-1",
    ]) {
      expect(el.className).toContain(cls);
    }
  });
});
