import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Callout, type CalloutTone } from "./Callout";

describe("Callout", () => {
  it.each<[CalloutTone, string]>([
    ["live", "bg-live-soft"],
    ["loss", "bg-loss-soft"],
    ["info", "bg-accent-soft"],
  ])("tone %s renders title, body and a decorative icon", (tone, cls) => {
    const { container } = render(
      <Callout tone={tone} title="This opens a short of 40 shares.">
        Easy to borrow · borrow rate 0.25%
      </Callout>,
    );
    const root = container.firstElementChild as HTMLElement;
    expect(root.className).toContain(cls);
    expect(screen.getByText("This opens a short of 40 shares.")).toBeInTheDocument();
    expect(screen.getByText("Easy to borrow · borrow rate 0.25%")).toBeInTheDocument();
    const svg = root.querySelector("svg");
    expect(svg).toHaveAttribute("aria-hidden", "true");
    // info uses a circle, live/loss a triangle
    expect(svg?.querySelector("circle") !== null).toBe(tone === "info");
  });

  it("renders without a title", () => {
    render(<Callout tone="loss">Can't short GME: it's hard to borrow.</Callout>);
    expect(screen.getByText("Can't short GME: it's hard to borrow.")).toBeInTheDocument();
  });
});
