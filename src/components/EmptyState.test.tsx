import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Button } from "./Button";
import { EmptyState } from "./EmptyState";

const TEXT = "No positions yet. Search for a symbol to place your first order.";

describe("EmptyState", () => {
  it("text only", () => {
    render(<EmptyState text={TEXT} />);
    expect(screen.getByText(TEXT)).toBeInTheDocument();
    expect(screen.queryByRole("button")).toBeNull();
  });

  it("text with one action", () => {
    render(<EmptyState text={TEXT} action={<Button variant="primary">Search</Button>} />);
    expect(screen.getByRole("button", { name: "Search" })).toBeInTheDocument();
  });
});
