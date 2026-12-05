import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { isStale, LastUpdated } from "./LastUpdated";

const NOW = new Date("2025-10-15T14:00:00Z").getTime();

describe("isStale", () => {
  it("stale only past 3× the interval", () => {
    expect(isStale(new Date(NOW - 6_000).toISOString(), 2_000, NOW)).toBe(false);
    expect(isStale(new Date(NOW - 6_001).toISOString(), 2_000, NOW)).toBe(true);
    expect(isStale("not a date", 2_000, NOW)).toBe(true);
  });
});

describe("LastUpdated", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    vi.setSystemTime(NOW);
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it("fresh: muted text with age", () => {
    render(
      <LastUpdated at={new Date(NOW - 2_000).toISOString()} intervalMs={3_000} label="Quotes" />,
    );
    const el = screen.getByText("Quotes · 2s ago");
    expect(el).toHaveAttribute("data-stale", "false");
    expect(el.className).toContain("text-muted");
  });

  it("stale: amber and reads 'Quotes stale · 41s'", () => {
    render(
      <LastUpdated at={new Date(NOW - 41_000).toISOString()} intervalMs={3_000} label="Quotes" />,
    );
    const el = screen.getByText("Quotes stale · 41s");
    expect(el).toHaveAttribute("data-stale", "true");
    expect(el.className).toContain("text-live");
  });

  it("turns stale as time passes", () => {
    render(<LastUpdated at={new Date(NOW).toISOString()} intervalMs={2_000} />);
    expect(screen.getByText("Updated · 0s ago")).toBeInTheDocument();
    act(() => {
      vi.advanceTimersByTime(7_000);
    });
    expect(screen.getByText("Updated stale · 7s")).toHaveAttribute("data-stale", "true");
  });

  it("invalid timestamp shows a dash and is stale", () => {
    render(<LastUpdated at="" intervalMs={2_000} />);
    expect(screen.getByText("Updated stale · —")).toBeInTheDocument();
  });
});
