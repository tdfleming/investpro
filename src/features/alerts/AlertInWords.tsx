// "Set an alert" in the coach dock (docs/UI_SPEC.md §10.9, N5-04): the user's words become a
// "SUGGESTED ALERT"; "Review alert" opens the normal alert form prefilled, and only its
// "Save alert" saves anything. "Your alerts" below works without the coach.
import { useQueryClient } from "@tanstack/react-query";
import { useRef, useState } from "react";
import { Button, Callout } from "../../components";
import { announce } from "../../lib/announce";
import { coachNlAlert } from "../../lib/ipc";
import type { AlertRule, AlertRuleInput } from "../../lib/types";
import { AskInWords } from "../coach/AskInWords";
import { CoachGate } from "../coach/CoachGate";
import { COACH_COPY } from "../coach/copy";
import { createSuggestion } from "../coach/suggestion";
import { SuggestionCard } from "../coach/SuggestionCard";
import { AlertForm } from "./AlertForm";
import { useModeStore } from "../shell/modeStore";
import { conditionText, isPnlKind, PNL_REAL_ACCOUNT, repeatText, subjectText } from "./alertFormat";
import { YourAlerts } from "./YourAlerts";

export const ALERT_COPY = {
  label: "Describe your alert",
  placeholder: "tell me if Apple drops below $180",
  title: "SUGGESTED ALERT",
  review: "Review alert",
  saved: (rule: string) => `Alert saved: ${rule}`,
} as const;

/** "AAPL · Price below 180.00 · Once". */
export function ruleText(rule: AlertRuleInput): string {
  return `${subjectText(rule)} · ${conditionText(rule)} · ${repeatText(rule)}`;
}

export const alertSuggestion = createSuggestion((text: string) => coachNlAlert(text));

export function AlertInWords() {
  const queryClient = useQueryClient();
  const { asking, proposal, error } = alertSuggestion.useStore();
  const [reviewing, setReviewing] = useState<string | null>(null);
  const [saved, setSaved] = useState<AlertRule | null>(null);
  const practice = useModeStore((s) => s.state?.money === "practice");

  const box = useRef<HTMLDivElement>(null);

  function close(rule?: AlertRule) {
    setReviewing(null);
    // "Review alert" went away when the form opened, so focus can't go back to it.
    box.current?.focus();
    if (!rule) return;
    setSaved(rule);
    announce(ALERT_COPY.saved(ruleText(rule)));
    alertSuggestion.clear();
  }

  return (
    <div
      ref={box}
      role="group"
      aria-label={COACH_COPY.alertTask}
      tabIndex={-1}
      className="flex min-h-0 flex-1 flex-col gap-4 overflow-y-auto p-4 outline-none"
    >
      <CoachGate off={COACH_COPY.notSetUp}>
        <AskInWords
          label={ALERT_COPY.label}
          placeholder={ALERT_COPY.placeholder}
          asking={asking}
          error={error}
          onAsk={(text) => {
            setSaved(null);
            setReviewing(null);
            void alertSuggestion.ask(queryClient, text);
          }}
        />
      </CoachGate>

      {saved && <Callout tone="info" title={ALERT_COPY.saved(ruleText(saved))} />}

      {proposal && reviewing === proposal.proposalId ? (
        <AlertForm narrow suggested={proposal.rule} onDone={close} />
      ) : (
        proposal && (
          <SuggestionCard
            title={ALERT_COPY.title}
            actions={
              <>
                <Button variant="primary" onClick={() => setReviewing(proposal.proposalId)}>
                  {ALERT_COPY.review}
                </Button>
                <Button variant="ghost" onClick={alertSuggestion.clear}>
                  {COACH_COPY.dismiss}
                </Button>
              </>
            }
          >
            <p className="font-num text-[13px] whitespace-pre-wrap text-text">
              {ruleText(proposal.rule)}
            </p>
            {/* ClearStreet's name, so a wrong company is easy to notice. */}
            {proposal.name !== proposal.rule.symbol && (
              <p className="text-[13px] text-text-2" data-testid="instrument-name">
                {proposal.name}
              </p>
            )}
            <p className="text-[14px] text-text-2">{proposal.explanation}</p>
            {practice && isPnlKind(proposal.rule.kind) && (
              <p className="text-[13px] text-live">{PNL_REAL_ACCOUNT}</p>
            )}
          </SuggestionCard>
        )
      )}
      {!proposal && <p className="text-[12px] text-muted">{COACH_COPY.disclaimer}</p>}
      <YourAlerts onDeleted={(rule) => setSaved((now) => (now?.id === rule.id ? null : now))} />
    </div>
  );
}
