import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { IconButton } from "./IconButton";
import { CloseIcon } from "./icons/CloseIcon";

describe("IconButton", () => {
  it("uses label as the accessible name and tooltip; icon is hidden", () => {
    const { container } = render(<IconButton label="Close panel" icon={<CloseIcon />} />);
    const btn = screen.getByRole("button", { name: "Close panel" });
    expect(btn).toHaveAttribute("title", "Close panel");
    expect(btn.className).toContain("h-8 w-8");
    expect(container.querySelector("svg")).toHaveAttribute("aria-hidden", "true");
  });

  it("clicks when enabled, not when disabled", async () => {
    const onClick = vi.fn();
    const { rerender } = render(<IconButton label="X" icon={<CloseIcon />} onClick={onClick} />);
    await userEvent.click(screen.getByRole("button", { name: "X" }));
    expect(onClick).toHaveBeenCalledTimes(1);

    rerender(<IconButton label="X" icon={<CloseIcon />} onClick={onClick} disabled />);
    await userEvent.click(screen.getByRole("button", { name: "X" }));
    expect(onClick).toHaveBeenCalledTimes(1);
  });
});
