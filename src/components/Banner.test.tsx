import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { Banner } from "./Banner";
import { Button } from "./Button";

describe("Banner", () => {
  it("loss: role=alert, not dismissible without onDismiss, inline action", () => {
    render(
      <Banner tone="loss">
        <span>
          <strong>Key expired or revoked.</strong> Live updates are paused.
        </span>
        <Button size="sm">Paste new key</Button>
      </Banner>,
    );
    const alert = screen.getByRole("alert");
    expect(alert).toHaveAttribute("data-tone", "loss");
    expect(screen.queryByRole("button", { name: "Dismiss" })).toBeNull();
    expect(screen.getByRole("button", { name: "Paste new key" })).toBeInTheDocument();
  });

  it("live: role=status and dismissible", async () => {
    const onDismiss = vi.fn();
    render(
      <Banner tone="live" onDismiss={onDismiss}>
        Your API key expires in 5 days.
      </Banner>,
    );
    expect(screen.getByRole("status")).toHaveTextContent("Your API key expires in 5 days.");
    await userEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(onDismiss).toHaveBeenCalledTimes(1);
  });

  it("info: mock build banner", () => {
    render(<Banner tone="info">Mock build: no real orders, sample data.</Banner>);
    const el = screen.getByRole("status");
    expect(el).toHaveAttribute("data-tone", "info");
    expect(el.className).toContain("bg-accent-soft");
  });
});
