// One line of the user's own words for the coach to turn into a search (Discover) or an alert
// (the dock). Asks only when the form is submitted.
import { useId, useState } from "react";
import { Button, Field, TextInput } from "../../components";
import type { AppError } from "../../lib/types";
import { COACH_COPY } from "./copy";

/** Rust's limit for these two routes (IPC.md "N5 decisions"). */
const MAX_CHARS = 500;

export function AskInWords({
  label,
  placeholder,
  asking,
  error,
  onAsk,
}: {
  label: string;
  placeholder: string;
  asking: boolean;
  error: AppError | null;
  onAsk: (text: string) => void;
}) {
  const id = useId();
  const [text, setText] = useState("");
  const fieldError = error?.details?.text;
  return (
    <form
      noValidate
      className="flex flex-col items-start gap-3"
      onSubmit={(e) => {
        e.preventDefault();
        if (!asking && text.trim() !== "") onAsk(text);
      }}
    >
      <Field label={label} id={`${id}-text`} error={fieldError} className="w-full">
        <TextInput
          value={text}
          maxLength={MAX_CHARS}
          placeholder={placeholder}
          autoComplete="off"
          onChange={(e) => setText(e.target.value)}
        />
      </Field>
      {error && !fieldError && (
        <p role="alert" className="text-[13px] text-loss-text">
          {error.message}
        </p>
      )}
      <div className="flex flex-wrap items-center gap-3">
        <Button type="submit" disabled={asking || text.trim() === ""}>
          {COACH_COPY.composer}
        </Button>
        {asking && (
          <p role="status" className="text-[13px] text-muted">
            {COACH_COPY.thinking}
          </p>
        )}
      </div>
    </form>
  );
}
