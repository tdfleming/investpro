// The Anthropic key inputs, shared by the consent screen and Settings → Coach (UI_SPEC §10.10).
// The key and passphrase live only in this hook's state: never a store, a query or mutation
// cache (both keep what they're given), a log or storage. They are cleared on success and when
// the screen goes away.
import { useCallback, useEffect, useId, useRef, useState } from "react";
import { Field, NumberInput, TextInput } from "../../components";
import { coachSetKey } from "../../lib/ipc";
import { toAppError, type CoachStatus } from "../../lib/types";
import { COACH_COPY } from "./copy";

/** Rust's message for `validation` with `details`; the detail says more. */
const GENERIC = "Some fields need attention.";

export type KeyForm = ReturnType<typeof useKeyForm>;

export function useKeyForm() {
  const [key, setKey] = useState("");
  const [passphrase, setPassphrase] = useState("");
  /** Linux without a keychain: Rust asks for the passphrase (`details.passphrase`). */
  const [needsPassphrase, setNeedsPassphrase] = useState(false);
  const [keyError, setKeyError] = useState<string | null>(null);
  const [passphraseError, setPassphraseError] = useState<string | null>(null);
  /** A new object on every failure, so the field at fault gets focus each time. */
  const [failed, setFailed] = useState<{ field: "key" | "passphrase" } | null>(null);

  const clear = useCallback(() => {
    setKey("");
    setPassphrase("");
    setKeyError(null);
    setPassphraseError(null);
  }, []);
  useEffect(() => clear, [clear]);

  const empty = key.trim() === "";

  /** The new status, or null when it failed (the reason is shown on a field). */
  async function save(): Promise<CoachStatus | null> {
    setKeyError(null);
    setPassphraseError(null);
    if (empty) {
      setKeyError(COACH_COPY.keyEmpty);
      setFailed({ field: "key" });
      return null;
    }
    try {
      const status = await coachSetKey(key, needsPassphrase ? passphrase : undefined);
      clear();
      return status;
    } catch (e) {
      const error = toAppError(e);
      // `retryInSeconds`: too many wrong passphrases, wait.
      const ask =
        error.details?.passphrase ??
        (error.details?.retryInSeconds === undefined ? undefined : error.message);
      if (ask !== undefined) {
        setNeedsPassphrase(true);
        setPassphraseError(error.message === GENERIC ? ask : error.message);
      } else {
        setKeyError(error.details?.key ?? error.message);
      }
      setFailed({ field: ask === undefined ? "key" : "passphrase" });
      return null;
    }
  }

  return {
    key,
    setKey,
    passphrase,
    setPassphrase,
    needsPassphrase,
    keyError,
    passphraseError,
    failed,
    empty,
    save,
    clear,
  };
}

export function KeyFields({ form, disabled }: { form: KeyForm; disabled: boolean }) {
  const uid = useId();
  const keyRef = useRef<HTMLInputElement>(null);
  const passphraseRef = useRef<HTMLInputElement>(null);
  // The passphrase box is there by now: it appears once Rust has asked for it.
  useEffect(() => {
    if (form.failed) (form.failed.field === "key" ? keyRef : passphraseRef).current?.focus();
  }, [form.failed]);
  return (
    <div className="flex flex-col gap-4">
      <Field
        label={COACH_COPY.keyLabel}
        id={`${uid}-key`}
        hint={form.needsPassphrase ? COACH_COPY.keyFileHint : COACH_COPY.keyHint}
        error={form.keyError ?? undefined}
      >
        <TextInput
          ref={keyRef}
          type="password"
          autoComplete="off"
          spellCheck={false}
          className="font-num"
          value={form.key}
          readOnly={disabled}
          onChange={(e) => form.setKey(e.target.value)}
        />
      </Field>
      {form.needsPassphrase && (
        <Field
          label={COACH_COPY.passphrase}
          id={`${uid}-passphrase`}
          hint={COACH_COPY.passphraseHint}
          error={form.passphraseError ?? undefined}
        >
          <TextInput
            ref={passphraseRef}
            type="password"
            autoComplete="off"
            value={form.passphrase}
            readOnly={disabled}
            onChange={(e) => form.setPassphrase(e.target.value)}
          />
        </Field>
      )}
    </div>
  );
}

/** "Monthly limit" in dollars, kept as typed. */
export function LimitField({
  value,
  onChange,
  error,
  disabled,
}: {
  value: string;
  onChange: (value: string) => void;
  error: string | null;
  disabled: boolean;
}) {
  const id = useId();
  const describedBy = error ? `${id}-hint ${id}-error` : `${id}-hint`;
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-[12px] font-semibold text-muted">
        {COACH_COPY.limitLabel}
        <span className="sr-only"> (dollars)</span>
      </label>
      <div className="relative w-[160px]">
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
          maxDecimals={2}
          readOnly={disabled}
          aria-invalid={error ? true : undefined}
          aria-describedby={describedBy}
          className="pl-6"
        />
      </div>
      <p id={`${id}-hint`} className="text-[12px] text-muted">
        {COACH_COPY.limitHint}
      </p>
      {error && (
        <p id={`${id}-error`} role="alert" className="text-[12px] font-medium text-loss-text">
          {error}
        </p>
      )}
    </div>
  );
}
