import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Price } from "./Price";

describe("Price", () => {
  it("trims to min 2 decimals, mono", () => {
    render(<Price value="212.4800" />);
    expect(screen.getByText("212.48").className).toContain("font-num");
  });

  it("keeps up to 4 non-zero decimals", () => {
    render(<Price value="0.0525" />);
    expect(screen.getByText("0.0525")).toBeInTheDocument();
  });

  it("shows a dash for invalid input", () => {
    render(<Price value="n/a" />);
    expect(screen.getByText("—")).toBeInTheDocument();
  });
});
