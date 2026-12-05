import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { Segmented } from "./Segmented";

type Range = "1D" | "1W" | "1M" | "YTD";
const RANGES = [
  { value: "1D" as const, label: "1D" },
  { value: "1W" as const, label: "1W" },
  { value: "1M" as const, label: "1M" },
  { value: "YTD" as const, label: "YTD", disabled: true, title: "Coming soon" },
];

describe("Segmented", () => {
  it("is a labelled group with aria-pressed on the selected option", () => {
    render(<Segmented<Range> options={RANGES} value="1W" onChange={() => {}} ariaLabel="Range" />);
    expect(screen.getByRole("group", { name: "Range" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: "1W" })).toHaveAttribute("aria-pressed", "true");
    expect(screen.getByRole("button", { name: "1D" })).toHaveAttribute("aria-pressed", "false");
  });

  it("calls onChange with the clicked value, not for the selected one", async () => {
    const onChange = vi.fn();
    render(<Segmented<Range> options={RANGES} value="1D" onChange={onChange} ariaLabel="Range" />);
    await userEvent.click(screen.getByRole("button", { name: "1M" }));
    expect(onChange).toHaveBeenCalledWith("1M");
    await userEvent.click(screen.getByRole("button", { name: "1D" }));
    expect(onChange).toHaveBeenCalledTimes(1);
  });

  it("disabled option stays visible with a tooltip and can't be chosen", async () => {
    const onChange = vi.fn();
    render(<Segmented<Range> options={RANGES} value="1D" onChange={onChange} ariaLabel="Range" />);
    const ytd = screen.getByRole("button", { name: "YTD" });
    expect(ytd).toBeDisabled();
    expect(ytd).toHaveAttribute("title", "Coming soon");
    await userEvent.click(ytd);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("toned options: selected Buy is gain, selected Sell is loss", () => {
    const sides = [
      { value: "BUY" as const, label: "Buy", tone: "gain" as const },
      { value: "SELL" as const, label: "Sell", tone: "loss" as const },
    ];
    const { rerender } = render(
      <Segmented options={sides} value="BUY" onChange={() => {}} ariaLabel="Side" />,
    );
    expect(screen.getByRole("button", { name: "Buy" }).className).toContain("text-gain");
    rerender(<Segmented options={sides} value="SELL" onChange={() => {}} ariaLabel="Side" />);
    expect(screen.getByRole("button", { name: "Sell" }).className).toContain("text-loss-text");
  });
});
