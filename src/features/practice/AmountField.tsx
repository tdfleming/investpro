// "Choose your practice amount" (UI_SPEC §10.2 step 4, §10.7 reset): whole dollars,
// 1,000–1,000,000, default $10,000. The value stays a string (CLAUDE.md rule 3).
// Like `Field`, plus a "$" prefix inside the input (Field takes one child only).
import { NumberInput } from "../../components";
import { PRACTICE_COPY } from "./copy";

export type AmountFieldProps = {
  id: string;
  value: string;
  onChange: (value: string) => void;
  /** The UI check's or Rust's (`details.startingCash`) message. */
  error?: string;
  disabled?: boolean;
};

export function AmountField({ id, value, onChange, error, disabled }: AmountFieldProps) {
  const hintId = `${id}-hint`;
  const errorId = `${id}-error`;
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-[12px] font-semibold text-muted">
        {PRACTICE_COPY.amount.label}
        <span className="sr-only"> (dollars)</span>
      </label>
      <div className="relative w-[220px]">
        <span
          aria-hidden="true"
          className="pointer-events-none absolute inset-y-0 left-3 flex items-center font-num text-[13px] text-muted"
        >
          $
        </span>
        <NumberInput
          id={id}
          value={value}
          onChange={onChange}
          maxDecimals={0}
          disabled={disabled}
          aria-invalid={error ? true : undefined}
          aria-describedby={error ? `${hintId} ${errorId}` : hintId}
          className="pl-6"
        />
      </div>
      <p id={hintId} className="text-[12px] text-muted">
        {PRACTICE_COPY.amount.hint}
      </p>
      {error && (
        <p id={errorId} className="text-[12px] font-medium text-loss-text">
          {error}
        </p>
      )}
    </div>
  );
}
