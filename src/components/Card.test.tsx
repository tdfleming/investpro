import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Button } from "./Button";
import { Card } from "./Card";

describe("Card", () => {
  it("with title and actions: labelled region with header", () => {
    render(
      <Card title="Positions" actions={<Button size="sm">Refresh</Button>}>
        body
      </Card>,
    );
    const region = screen.getByRole("region", { name: "Positions" });
    expect(region).toHaveTextContent("body");
    expect(screen.getByRole("heading", { name: "Positions", level: 2 })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "Refresh" })).toBeInTheDocument();
  });

  it("without title or actions: no header", () => {
    const { container } = render(<Card>just body</Card>);
    expect(container.querySelector("header")).toBeNull();
    expect(screen.getByText("just body")).toBeInTheDocument();
  });

  it("flush removes body padding", () => {
    render(
      <Card title="T" flush>
        <span>edge</span>
      </Card>,
    );
    expect(screen.getByText("edge").parentElement?.className).not.toContain("p-4");
  });
});
