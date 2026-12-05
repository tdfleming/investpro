import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Money } from "./Money";

describe("Money", () => {
  it("formats positive values in mono", () => {
    render(<Money value="148203.17" />);
    const el = screen.getByText("$148,203.17");
    expect(el.className).toContain("font-num");
    expect(el.className).toContain("tabular-nums");
  });

  it("formats negative values with U+2212", () => {
    render(<Money value="-3564.8" />);
    expect(screen.getByText("−$3,564.80")).toBeInTheDocument();
  });

  it("shows a dash for invalid input", () => {
    render(<Money value="" />);
    expect(screen.getByText("—")).toBeInTheDocument();
  });
});
