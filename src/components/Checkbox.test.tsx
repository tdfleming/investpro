import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { Checkbox } from "./Checkbox";

describe("Checkbox", () => {
  it("unchecked → checked via its label", async () => {
    const onChange = vi.fn();
    render(<Checkbox label="Extended hours" onChange={onChange} />);
    const box = screen.getByRole("checkbox", { name: "Extended hours" });
    expect(box).not.toBeChecked();
    await userEvent.click(screen.getByText("Extended hours"));
    expect(box).toBeChecked();
    expect(onChange).toHaveBeenCalledTimes(1);
  });

  it("controlled checked state", () => {
    render(<Checkbox label="Alerts" checked onChange={() => {}} />);
    expect(screen.getByRole("checkbox", { name: "Alerts" })).toBeChecked();
  });

  it("disabled state with tooltip", async () => {
    const onChange = vi.fn();
    const { container } = render(
      <Checkbox
        label="Extended hours"
        disabled
        title="Not available for VWAP"
        onChange={onChange}
      />,
    );
    const box = screen.getByRole("checkbox", { name: "Extended hours" });
    expect(box).toBeDisabled();
    expect(container.firstElementChild).toHaveAttribute("title", "Not available for VWAP");
    await userEvent.click(box);
    expect(onChange).not.toHaveBeenCalled();
  });
});
