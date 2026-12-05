import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it, vi } from "vitest";
import { NumberInput, type NumberInputProps } from "./NumberInput";

function Controlled(
  props: Partial<NumberInputProps> & { initial?: string; spy?: (v: string) => void },
) {
  const { initial = "", spy, ...rest } = props;
  const [v, setV] = useState(initial);
  return (
    <NumberInput
      aria-label="Qty"
      {...rest}
      value={v}
      onChange={(next) => {
        spy?.(next);
        setV(next);
      }}
    />
  );
}

describe("NumberInput", () => {
  it("keeps a string value, mono font, decimal keyboard", async () => {
    const spy = vi.fn();
    render(<Controlled spy={spy} />);
    const input = screen.getByRole("textbox", { name: "Qty" });
    expect(input).toHaveAttribute("inputmode", "decimal");
    expect(input.className).toContain("font-num");
    await userEvent.type(input, "212.4800");
    // Trailing zeros are kept exactly as typed: no number conversion.
    expect(input).toHaveValue("212.4800");
    expect(spy).toHaveBeenLastCalledWith("212.4800");
  });

  it("ignores non-numeric keystrokes", async () => {
    render(<Controlled />);
    const input = screen.getByRole("textbox");
    await userEvent.type(input, "1a2-.5.x");
    expect(input).toHaveValue("12.5");
  });

  it("integers only when maxDecimals=0", async () => {
    render(<Controlled maxDecimals={0} />);
    const input = screen.getByRole("textbox");
    expect(input).toHaveAttribute("inputmode", "numeric");
    await userEvent.type(input, "3.7");
    expect(input).toHaveValue("37");
  });

  it("limits fractional digits", async () => {
    render(<Controlled maxDecimals={2} />);
    const input = screen.getByRole("textbox");
    await userEvent.type(input, "1.2345");
    expect(input).toHaveValue("1.23");
  });

  it("allows a leading minus only when allowNegative", async () => {
    render(<Controlled allowNegative />);
    const input = screen.getByRole("textbox");
    await userEvent.type(input, "-0.5");
    expect(input).toHaveValue("-0.5");
  });

  it("disabled state", () => {
    render(<NumberInput aria-label="Qty" value="1" onChange={() => {}} disabled />);
    expect(screen.getByRole("textbox")).toBeDisabled();
  });
});
