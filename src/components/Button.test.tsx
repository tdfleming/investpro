import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { Button, type ButtonSize, type ButtonVariant } from "./Button";

describe("Button", () => {
  it("defaults to secondary / md / type=button", () => {
    render(<Button>Save</Button>);
    const btn = screen.getByRole("button", { name: "Save" });
    expect(btn).toHaveAttribute("type", "button");
    expect(btn).toHaveAttribute("data-variant", "secondary");
    expect(btn.className).toContain("h-10");
  });

  it.each<[ButtonVariant, string]>([
    ["primary", "bg-accent"],
    ["secondary", "bg-s2"],
    ["ghost", "bg-transparent"],
    ["danger", "bg-danger"],
  ])("variant %s uses %s", (variant, cls) => {
    render(<Button variant={variant}>X</Button>);
    expect(screen.getByRole("button").className).toContain(cls);
  });

  it.each<[ButtonSize, string]>([
    ["sm", "h-8"],
    ["md", "h-10"],
    ["lg", "h-11"],
  ])("size %s is %s", (size, cls) => {
    render(<Button size={size}>X</Button>);
    expect(screen.getByRole("button").className).toContain(cls);
  });

  it("calls onClick when enabled", async () => {
    const onClick = vi.fn();
    render(<Button onClick={onClick}>Go</Button>);
    await userEvent.click(screen.getByRole("button", { name: "Go" }));
    expect(onClick).toHaveBeenCalledTimes(1);
  });

  it("does not call onClick when disabled", async () => {
    const onClick = vi.fn();
    render(
      <Button disabled onClick={onClick}>
        Go
      </Button>,
    );
    const btn = screen.getByRole("button", { name: "Go" });
    expect(btn).toBeDisabled();
    await userEvent.click(btn);
    expect(onClick).not.toHaveBeenCalled();
  });

  it("can be a submit button", () => {
    render(<Button type="submit">Send</Button>);
    expect(screen.getByRole("button")).toHaveAttribute("type", "submit");
  });
});
