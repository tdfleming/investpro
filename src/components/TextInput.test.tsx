import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { describe, expect, it } from "vitest";
import { TextInput } from "./TextInput";

function Controlled() {
  const [v, setV] = useState("");
  return <TextInput aria-label="Name" value={v} onChange={(e) => setV(e.target.value)} />;
}

describe("TextInput", () => {
  it("renders a text input by default and accepts typing", async () => {
    render(<Controlled />);
    const input = screen.getByRole("textbox", { name: "Name" });
    expect(input).toHaveAttribute("type", "text");
    await userEvent.type(input, "AAPL");
    expect(input).toHaveValue("AAPL");
  });

  it("supports password type", () => {
    render(<TextInput type="password" aria-label="API key" />);
    expect(screen.getByLabelText("API key")).toHaveAttribute("type", "password");
  });

  it("disabled state", () => {
    render(<TextInput aria-label="X" disabled />);
    expect(screen.getByRole("textbox")).toBeDisabled();
  });

  it("invalid state uses the loss border", () => {
    render(<TextInput aria-label="X" aria-invalid />);
    const input = screen.getByRole("textbox");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input.className).toContain("aria-[invalid=true]:border-loss");
  });
});
