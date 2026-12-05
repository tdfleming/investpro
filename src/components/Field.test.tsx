import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Field } from "./Field";
import { TextInput } from "./TextInput";

describe("Field", () => {
  it("labels the child input via id", () => {
    render(
      <Field label="Symbol" id="sym">
        <TextInput />
      </Field>,
    );
    const input = screen.getByLabelText("Symbol");
    expect(input).toHaveAttribute("id", "sym");
    expect(input).not.toHaveAttribute("aria-invalid");
    expect(input).not.toHaveAttribute("aria-describedby");
  });

  it("shows a hint and describes the input with it", () => {
    render(
      <Field label="Quantity" id="qty" hint="Whole contracts only">
        <TextInput />
      </Field>,
    );
    expect(screen.getByLabelText("Quantity")).toHaveAccessibleDescription("Whole contracts only");
  });

  it("shows an error in loss text and marks the input invalid", () => {
    render(
      <Field label="Limit price" id="lp" hint="USD" error="Required for limit orders.">
        <TextInput />
      </Field>,
    );
    const input = screen.getByLabelText("Limit price");
    expect(input).toHaveAttribute("aria-invalid", "true");
    expect(input).toHaveAccessibleDescription("USD Required for limit orders.");
    expect(screen.getByText("Required for limit orders.").className).toContain("text-loss-text");
  });
});
