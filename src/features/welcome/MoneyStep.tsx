// Welcome step 4, "Start with practice money?" (UI_SPEC §10.2, task N2-03). Practice is
// pre-selected (D-N6). Rust owns the money: "Real money" calls `mode_set_money('real')`,
// which raises the native "Use real money?" dialog (§10.11); its safe button
// (`cancelled_by_user`) leaves the user here with nothing reported. Practice keeps practice
// money (and switches back with no dialog if money is somehow real).
//
// Not built yet: the "Choose your practice amount" input and `paper_create_account` (the
// paper commands, N2-02, don't exist yet), so practice starts with Rust's default account.
import { useId, useState } from "react";
import { Button } from "../../components";
import { cx } from "../../components/cx";
import { modeSetMoney } from "../../lib/ipc";
import { toAppError, type Money } from "../../lib/types";
import { useModeStore } from "../shell/modeStore";
import { WELCOME_COPY } from "./welcomeCopy";

const CHOICES: readonly { value: Money; title: string; body: string }[] = [
  { value: "practice", title: WELCOME_COPY.practiceTitle, body: WELCOME_COPY.practiceBody },
  { value: "real", title: WELCOME_COPY.realTitle, body: WELCOME_COPY.realBody },
];

export function MoneyStep({ labelledBy, onDone }: { labelledBy: string; onDone: () => void }) {
  const base = useId();
  const [choice, setChoice] = useState<Money>("practice");
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function finish() {
    setError(null);
    const current = useModeStore.getState().state?.money;
    // Practice with practice money already: nothing to ask Rust.
    if (choice === "practice" && current === "practice") {
      onDone();
      return;
    }
    setBusy(true);
    try {
      useModeStore.getState().setState(await modeSetMoney(choice));
      onDone();
    } catch (e) {
      const err = toAppError(e);
      // The safe dialog button ("Keep practising"): nothing changed, nothing to report.
      if (err.kind !== "cancelled_by_user") setError(err.message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="flex flex-col gap-4">
      <fieldset aria-labelledby={labelledBy} className="grid gap-3 sm:grid-cols-2">
        {CHOICES.map((c) => {
          const id = `${base}-${c.value}`;
          const selected = choice === c.value;
          return (
            <label
              key={c.value}
              htmlFor={id}
              className={cx(
                "flex cursor-pointer gap-3 rounded-md border p-4 transition-colors",
                selected ? "border-accent bg-accent-soft" : "border-line bg-s1 hover:bg-s2",
              )}
            >
              <input
                id={id}
                type="radio"
                name={`${base}-money`}
                value={c.value}
                checked={selected}
                onChange={() => setChoice(c.value)}
                aria-labelledby={`${id}-title`}
                aria-describedby={`${id}-body`}
                className="mt-0.5 h-4 w-4 shrink-0 accent-accent"
              />
              <span className="flex flex-col gap-1">
                <span id={`${id}-title`} className="text-[14px] font-semibold text-text">
                  {c.title}
                </span>
                <span id={`${id}-body`} className="text-[13px] leading-5 text-text-2">
                  {c.body}
                </span>
              </span>
            </label>
          );
        })}
      </fieldset>
      {error && (
        <p role="alert" className="text-[13px] text-loss-text">
          {error}
        </p>
      )}
      <div>
        <Button variant="primary" size="lg" disabled={busy} onClick={() => void finish()}>
          {WELCOME_COPY.finish}
        </Button>
      </div>
    </div>
  );
}
