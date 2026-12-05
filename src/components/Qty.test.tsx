import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Qty } from "./Qty";

describe("Qty", () => {
  it("whole quantity with thousands commas, mono", () => {
    render(<Qty value="1200" />);
    expect(screen.getByText("1,200").className).toContain("font-num");
  });

  it("fractional quantity without trailing zeros", () => {
    render(<Qty value="0.5000" />);
    expect(screen.getByText("0.5")).toBeInTheDocument();
  });

  it("short (negative) quantity with U+2212", () => {
    render(<Qty value="-40" />);
    expect(screen.getByText("−40")).toBeInTheDocument();
  });
});
