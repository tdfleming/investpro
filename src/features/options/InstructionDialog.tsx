// Option instruction dialog (UI_SPEC §5.7, IPC.md `submit_option_instruction`, SAFETY.md §5).
//
// An in-window dialog for one held long contract: the contract (exact OSI symbol, mono,
// `white-space: pre`, read-only), the type (Exercise / Do not exercise / Contrary exercise)
// and a quantity (≤ held). "Review instruction…" only hands the request to Rust, which
// checks live trading and fresh positions, raises the native confirm and sends one
// instruction (never retried). A rejection is shown at once in a red callout (it is also
// kept in the Instructions list). Quantities stay strings (CLAUDE.md rule 3).
import { zodResolver } from "@hookform/resolvers/zod";
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Controller, useForm } from "react-hook-form";
import { Button, Callout, Field, NumberInput } from "../../components";
import { announce } from "../../lib/announce";
import { errorTone } from "../../lib/errors";
import { submitOptionInstruction } from "../../lib/ipc";
import { toAppError, type AppError, type InstructionResult, type Position } from "../../lib/types";
import { useSelectedAccountId } from "../orders/useOrderData";
import { instructionsKey } from "./instructionQueries";
import {
  contractsText,
  heldAvailable,
  INSTRUCTION_TYPES,
  instructionSchema,
  TYPE_LABEL,
  type InstructionFormValues,
} from "./instructionSchema";

export const DIALOG_TITLE = "Option instruction";
export const REVIEW_LABEL = "Review instruction…";
export const CONFIRM_NOTE =
  "Nothing is sent until you confirm in the system dialog. Live trading must be on.";
export const ACCEPTED_TITLE = "Instruction sent.";
export const REJECTED_TITLE = "ClearStreet rejected this instruction.";
export const REJECTED_KEPT = "It is kept in the Instructions list on the Orders page.";
export const UNKNOWN_TITLE = "Outcome unknown.";
export const UNKNOWN_TEXT =
  "ClearStreet didn't confirm this instruction and it isn't in ClearStreet's list. It may or may not have been received. It is listed as UNKNOWN on the Orders page. Check with ClearStreet before sending another. Nothing was retried.";
export const CANCELLED_TEXT = "Cancelled. Nothing was sent.";

const FOCUSABLE = 'button:not([disabled]), input:not([disabled]), [tabindex]:not([tabindex="-1"])';

export type InstructionDialogProps = {
  /** A held long option position (`isInstructable`). */
  position: Position;
  onClose: () => void;
};

export function InstructionDialog({ position, onClose }: InstructionDialogProps) {
  const uid = useId();
  const titleId = `${uid}-title`;
  const panel = useRef<HTMLDivElement>(null);
  const queryClient = useQueryClient();
  const accountId = useSelectedAccountId();
  const held = heldAvailable(position);
  const schema = useMemo(() => instructionSchema(held), [held]);
  const form = useForm<InstructionFormValues>({
    defaultValues: { instructionType: "EXERCISE", quantity: held === "0" ? "" : held },
    resolver: zodResolver(schema),
  });
  const { errors, isSubmitting } = form.formState;
  const [result, setResult] = useState<InstructionResult | null>(null);
  const [error, setError] = useState<AppError | null>(null);
  const [cancelled, setCancelled] = useState(false);
  // Set synchronously when a send starts, so a second submit in the same frame (double
  // click, Enter + click) can't start another one before React disables the button. Rust
  // refuses a second concurrent instruction too ("An instruction is already being sent.").
  const sending = useRef(false);
  // Once something may have been sent, the form can't send again from this dialog.
  const done = result !== null && result.status !== "rejected";

  // Focus the first control on open; give focus back to the opener on close.
  useEffect(() => {
    const opener = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    panel.current?.querySelector<HTMLElement>("input:checked, input, button")?.focus();
    return () => opener?.focus();
  }, []);

  function onKeyDown(e: KeyboardEvent<HTMLDivElement>) {
    if (e.key === "Escape" && !isSubmitting) {
      e.preventDefault();
      onClose();
      return;
    }
    if (e.key !== "Tab" || !panel.current) return;
    // Keep keyboard focus inside the dialog.
    const items = Array.from(panel.current.querySelectorAll<HTMLElement>(FOCUSABLE));
    const first = items[0];
    const last = items[items.length - 1];
    if (!first || !last) return;
    if (e.shiftKey && document.activeElement === first) {
      e.preventDefault();
      last.focus();
    } else if (!e.shiftKey && document.activeElement === last) {
      e.preventDefault();
      first.focus();
    }
  }

  async function onSubmit(values: InstructionFormValues) {
    if (sending.current) return;
    sending.current = true;
    setResult(null);
    setError(null);
    setCancelled(false);
    try {
      const r = await submitOptionInstruction({
        instrumentId: position.instrument_id,
        osiSymbol: position.symbol,
        instructionType: values.instructionType,
        quantity: values.quantity.trim(),
      });
      setResult(r);
      if (r.status === "accepted") announce(`Instruction sent for ${position.symbol}.`);
      else if (r.status === "rejected") announce(REJECTED_TITLE);
      else announce(UNKNOWN_TITLE);
    } catch (e) {
      const err = toAppError(e);
      if (err.kind === "cancelled_by_user") {
        setCancelled(true);
        return;
      }
      const details = err.details ?? {};
      let shown = false;
      for (const [key, message] of Object.entries(details)) {
        if (key === "quantity" || key === "instructionType") {
          form.setError(key, { message });
          shown = true;
        }
      }
      if (!shown) setError(err);
    } finally {
      sending.current = false;
      void queryClient.invalidateQueries({ queryKey: instructionsKey(accountId) });
    }
  }

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-bg/80 p-4">
      <div
        ref={panel}
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        onKeyDown={onKeyDown}
        className="flex w-full max-w-[460px] flex-col gap-4 rounded-lg border border-line bg-s1 p-5"
      >
        <h2 id={titleId} className="text-[17px] font-semibold text-text">
          {DIALOG_TITLE}
        </h2>
        <form
          aria-label={DIALOG_TITLE}
          noValidate
          onSubmit={(e) => void form.handleSubmit(onSubmit)(e)}
          className="flex flex-col gap-4"
        >
          <div className="flex flex-col gap-1.5">
            <span className="text-[12px] font-semibold text-muted">Contract</span>
            {/* Exact OSI symbol, spaces kept (CLAUDE.md rule 6). Read-only. */}
            <span
              data-testid="instruction-osi"
              className="font-num text-[14px] text-text"
              style={{ whiteSpace: "pre" }}
            >
              {position.symbol}
            </span>
            <span className="text-[12px] text-muted">Held: {contractsText(held)} available</span>
          </div>

          <fieldset className="flex flex-col gap-2">
            <legend className="mb-1.5 text-[12px] font-semibold text-muted">Instruction</legend>
            {INSTRUCTION_TYPES.map((t) => (
              <label key={t} className="flex items-center gap-2 text-[14px] text-text">
                <input
                  type="radio"
                  value={t}
                  disabled={done || isSubmitting}
                  className="h-4 w-4 shrink-0 accent-accent disabled:cursor-not-allowed"
                  {...form.register("instructionType")}
                />
                {TYPE_LABEL[t]}
              </label>
            ))}
            {errors.instructionType?.message && (
              <p className="text-[12px] font-medium text-loss-text">
                {errors.instructionType.message}
              </p>
            )}
          </fieldset>

          <Controller
            control={form.control}
            name="quantity"
            render={({ field }) => (
              <Field
                label="Quantity (contracts)"
                id={`${uid}-qty`}
                error={errors.quantity?.message}
                hint={`At most ${held}.`}
              >
                <NumberInput
                  value={field.value}
                  onChange={field.onChange}
                  onBlur={field.onBlur}
                  name={field.name}
                  ref={field.ref}
                  maxDecimals={0}
                  disabled={done || isSubmitting}
                />
              </Field>
            )}
          />

          <p className="text-[12px] text-muted">{CONFIRM_NOTE}</p>

          {result?.status === "accepted" && (
            <Callout tone="info" title={ACCEPTED_TITLE} role="status">
              <span>
                ClearStreet status: {result.instruction?.status ?? "SENT"}. It is listed under
                Option instructions on the Orders page.
              </span>
            </Callout>
          )}
          {result?.status === "rejected" && (
            <Callout tone="loss" title={REJECTED_TITLE} role="alert">
              <span>{result.rejection?.description}</span>
              {result.rejection?.reason && (
                <span className="font-num text-[12px]">{result.rejection.reason}</span>
              )}
              <span>{REJECTED_KEPT}</span>
            </Callout>
          )}
          {result?.status === "unknown" && (
            <Callout tone="live" title={UNKNOWN_TITLE} role="alert">
              <span>{UNKNOWN_TEXT}</span>
            </Callout>
          )}
          {error && (
            <Callout tone={errorTone(error)} role="alert">
              <span>{error.message}</span>
              {error.requestId && (
                <span className="text-[12px]">
                  Request ID: <span className="font-num select-all">{error.requestId}</span>
                </span>
              )}
            </Callout>
          )}
          {cancelled && (
            <p role="status" className="text-[13px] text-muted">
              {CANCELLED_TEXT}
            </p>
          )}

          <div className="flex justify-end gap-2">
            <Button onClick={onClose} disabled={isSubmitting}>
              Close
            </Button>
            <Button type="submit" variant="primary" disabled={done || isSubmitting}>
              {isSubmitting ? "Waiting for confirmation…" : REVIEW_LABEL}
            </Button>
          </div>
        </form>
      </div>
    </div>
  );
}
