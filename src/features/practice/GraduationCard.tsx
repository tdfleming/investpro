// "Graduate to real money" (UI_SPEC §10.7, task N6-03): Rust's checklist (`learn_graduation`)
// with a tick and Rust's detail per item. A suggestion, never a gate: the switch button works
// whatever the list says. Rust raises the native "Use real money?" dialog; its safe button
// (`cancelled_by_user`) changes nothing and shows nothing.
import { useState } from "react";
import { Button, Card, ErrorState, Skeleton } from "../../components";
import { CheckIcon } from "../../components/icons";
import { modeSetMoney } from "../../lib/ipc";
import { toAppError } from "../../lib/types";
import { GRADUATION_COPY } from "../learn/copy";
import { useGraduation } from "../learn/queries";
import { useModeStore } from "../shell/modeStore";

export function GraduationCard() {
  const graduation = useGraduation();
  const setMode = useModeStore((s) => s.setState);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  async function switchToReal() {
    setError(null);
    setBusy(true);
    try {
      setMode(await modeSetMoney("real"));
    } catch (e) {
      const err = toAppError(e);
      if (err.kind !== "cancelled_by_user") setError(err.message);
    } finally {
      setBusy(false);
    }
  }

  return (
    <Card title={GRADUATION_COPY.title}>
      <div className="flex flex-col gap-4">
        <p className="text-[14px] text-text-2">{GRADUATION_COPY.lead}</p>
        {graduation.data ? (
          <ul className="flex flex-col gap-3" data-testid="graduation-list">
            {graduation.data.items.map((item) => (
              <li key={item.id} data-done={item.done} className="flex items-start gap-2.5">
                <span
                  className={
                    item.done
                      ? "mt-0.5 flex size-4 shrink-0 items-center justify-center text-gain"
                      : "mt-0.5 size-4 shrink-0 rounded-pill border border-line"
                  }
                >
                  {item.done && <CheckIcon size={16} />}
                </span>
                <span className="flex flex-col gap-0.5">
                  <span className="text-[14px] text-text">
                    {GRADUATION_COPY.items[item.id]}
                    <span className="sr-only">
                      {" "}
                      ({item.done ? GRADUATION_COPY.itemDone : GRADUATION_COPY.itemNotYet})
                    </span>
                  </span>
                  <span className="text-[13px] text-muted">{item.detail}</span>
                </span>
              </li>
            ))}
          </ul>
        ) : graduation.isPending ? (
          <div className="flex flex-col gap-2" data-testid="graduation-loading">
            {[0, 1, 2, 3].map((i) => (
              <Skeleton key={i} w="100%" h={20} />
            ))}
          </div>
        ) : graduation.isError ? (
          <ErrorState
            error={toAppError(graduation.error)}
            onRetry={() => void graduation.refetch()}
          />
        ) : null}
        <p className="text-[13px] text-muted">{GRADUATION_COPY.note}</p>
        {error && (
          <p role="alert" className="text-[13px] text-loss-text">
            {error}
          </p>
        )}
        <div>
          <Button disabled={busy} onClick={() => void switchToReal()}>
            {GRADUATION_COPY.switch}
          </Button>
        </div>
      </div>
    </Card>
  );
}
