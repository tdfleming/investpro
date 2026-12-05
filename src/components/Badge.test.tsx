import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Badge, type BadgeTone } from "./Badge";

describe("Badge", () => {
  it.each<[BadgeTone, string]>([
    ["info", "bg-accent-soft text-accent-text"],
    ["gain", "bg-gain-soft text-gain"],
    ["loss", "bg-loss-soft text-loss-text"],
    ["live", "bg-live-soft text-live"],
    ["neutral", "bg-s3 text-text-2"],
    ["outline", "border border-line text-text-2"],
  ])("tone %s", (tone, cls) => {
    render(<Badge tone={tone}>EASY TO BORROW</Badge>);
    const el = screen.getByText("EASY TO BORROW");
    expect(el).toHaveAttribute("data-tone", tone);
    expect(el.className).toContain(cls);
    expect(el.className).toContain("rounded-pill");
  });
});
