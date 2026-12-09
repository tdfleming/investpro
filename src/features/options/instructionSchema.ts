// Option instruction form rules (UI_SPEC §5.7). Mirrors `validate_request` / `check_held`
// in src-tauri/src/safety/instruction.rs with the same messages; Rust is authoritative and
// checks again against fresh positions. Quantities stay strings (CLAUDE.md rule 3).

import { z } from "zod";
import { compareDecimal } from "../../lib/decimal";
import type { InstructionType, Position } from "../../lib/types";

export const INSTRUCTION_TYPES = [
  "EXERCISE",
  "DO_NOT_EXERCISE",
  "CONTRARY_EXERCISE",
] as const satisfies readonly InstructionType[];

export const TYPE_LABEL: Record<InstructionType, string> = {
  EXERCISE: "Exercise",
  DO_NOT_EXERCISE: "Do not exercise",
  CONTRARY_EXERCISE: "Contrary exercise",
};

export const MSG = {
  type: "Choose Exercise, Do not exercise or Contrary exercise.",
  qtyPositive: "Enter a quantity greater than 0.",
  qtyWhole: "Options trade in whole contracts.",
} as const;

/** "1 contract" / "3 contracts" (the count is shown as given, never parsed). */
export function contractsText(n: string): string {
  return compareDecimal(n, "1") === 0 ? `${n} contract` : `${n} contracts`;
}

/** Same text as Rust's `check_held` when the quantity is too large. */
export function tooManyMessage(held: string): string {
  if (compareDecimal(held, "0") !== 1) {
    return "None of these contracts are available to instruct (for example, they're in open orders).";
  }
  return `You hold ${contractsText(held)} available to instruct. Enter ${held} or fewer.`;
}

/** A long option position with a positive quantity: the only kind that can be instructed. */
export function isInstructable(p: Position): boolean {
  return (
    p.instrument_type === "OPTION" &&
    p.position_type === "LONG" &&
    compareDecimal(p.quantity, "0") === 1
  );
}

/** Contracts available to instruct: the smaller of quantity and available quantity (≥ 0). */
export function heldAvailable(p: Position): string {
  const smaller =
    compareDecimal(p.quantity, p.available_quantity) === 1 ? p.available_quantity : p.quantity;
  return compareDecimal(smaller, "0") === 1 ? smaller.trim() : "0";
}

export type InstructionFormValues = {
  instructionType: InstructionType;
  quantity: string;
};

/** Form schema for a position with `held` contracts available. */
export function instructionSchema(held: string) {
  return z.object({
    instructionType: z.enum(INSTRUCTION_TYPES, { message: MSG.type }),
    quantity: z.string().superRefine((value, ctx) => {
      const v = value.trim();
      if (compareDecimal(v, "0") !== 1) {
        ctx.addIssue({ code: "custom", message: MSG.qtyPositive });
      } else if (!/^\d+$/.test(v)) {
        ctx.addIssue({ code: "custom", message: MSG.qtyWhole });
      } else if (compareDecimal(v, held) === 1) {
        ctx.addIssue({ code: "custom", message: tooManyMessage(held) });
      }
    }),
  });
}
