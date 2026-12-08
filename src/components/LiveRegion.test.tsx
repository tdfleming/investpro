import { act, render, screen } from "@testing-library/react";
import { beforeEach, describe, expect, it } from "vitest";
import { announce, useAnnounceStore } from "../lib/announce";
import { LiveRegion } from "./LiveRegion";

describe("LiveRegion", () => {
  beforeEach(() => {
    useAnnounceStore.setState({ message: "", seq: 0 });
  });

  it("is one polite, atomic, visually hidden status region showing the last announcement", () => {
    render(<LiveRegion />);
    const region = screen.getByRole("status");
    expect(region).toHaveAttribute("aria-live", "polite");
    expect(region).toHaveAttribute("aria-atomic", "true");
    expect(region.className).toContain("sr-only");
    expect(region.textContent).toBe("");

    act(() => announce("BUY 10 AAPL LMT 48.00: filled."));
    expect(region.textContent).toBe("BUY 10 AAPL LMT 48.00: filled.");

    act(() => announce("   "));
    expect(region.textContent).toBe("BUY 10 AAPL LMT 48.00: filled.");
    expect(useAnnounceStore.getState().seq).toBe(1);

    act(() => announce("BUY 10 AAPL LMT 48.00: filled."));
    expect(useAnnounceStore.getState().seq).toBe(2);
  });
});
