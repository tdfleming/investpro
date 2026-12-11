// The coach's chat (docs/UI_SPEC.md §10.9): questions right, answers left. While an answer
// streams it is shown as plain text and isn't read out; the end is announced once.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useLocation } from "react-router-dom";
import { ErrorState, RichText, Segmented, Skeleton } from "../../components";
import { fmtMoney } from "../../lib/format";
import { toAppError } from "../../lib/types";
import { AlertInWords } from "../alerts/AlertInWords";
import { Composer } from "../omni/Composer";
import { CapReached } from "./CoachGate";
import { Answer, CoachOff, Disclaimer, TurnEnd, Working } from "./CoachParts";
import { isRunning, useCoachStore, type CoachTask, type CoachTurn } from "./coachStore";
import { COACH_COPY } from "./copy";
import { askCoach, useCoachStatus } from "./queries";
import { coachContext } from "./screenContext";
import { nearLimit } from "./spend";
import { Suggestions } from "./Suggestions";

const TASKS: readonly { value: CoachTask; label: string }[] = [
  { value: "ask", label: COACH_COPY.askTask },
  { value: "alert", label: COACH_COPY.alertTask },
];
const MAX_CHARS = 4000;
/** Closer to the end than this counts as "at the end" (keeps following the answer). */
const FOLLOW_PX = 48;

function Turn({ turn }: { turn: CoachTurn }) {
  return (
    <div className="flex flex-col gap-3" data-testid="coach-turn" aria-busy={isRunning(turn)}>
      <div className="flex justify-end">
        <p
          className="max-w-[85%] rounded-[12px_12px_4px_12px] bg-omni-bubble px-3 py-2 text-[14px] break-words whitespace-pre-wrap text-text"
          data-testid="coach-question"
        >
          {turn.question}
        </p>
      </div>
      {turn.answer ? (
        <Answer answer={turn.answer} />
      ) : (
        turn.text !== "" && (
          <>
            <RichText text={turn.text} streaming />
            {!isRunning(turn) && <Disclaimer />}
          </>
        )
      )}
      {isRunning(turn) && <Working turn={turn} />}
      <TurnEnd turn={turn} />
    </div>
  );
}

function Messages({ turns }: { turns: CoachTurn[] }) {
  const box = useRef<HTMLDivElement>(null);
  const follow = useRef(true);
  const count = turns.length;

  // A new question always scrolls to the end; a growing answer only while the user is there.
  useEffect(() => {
    follow.current = true;
  }, [count]);
  useEffect(() => {
    const el = box.current;
    if (el && follow.current) el.scrollTop = el.scrollHeight;
  }, [turns]);

  return (
    <div
      ref={box}
      role="log"
      // Off: a live region would read every streamed sentence. `announce()` says when it ends.
      aria-live="off"
      aria-label={COACH_COPY.conversation}
      tabIndex={0}
      onScroll={(e) => {
        const el = e.currentTarget;
        follow.current = el.scrollHeight - el.scrollTop - el.clientHeight < FOLLOW_PX;
      }}
      className="flex min-h-0 flex-1 flex-col gap-5 overflow-y-auto p-4"
    >
      {turns.length === 0 && <p className="text-[13px] text-muted">{COACH_COPY.notSetUp}</p>}
      {turns.map((t) => (
        <Turn key={t.id} turn={t} />
      ))}
    </div>
  );
}

export function CoachPanel() {
  const status = useCoachStatus().data;
  const task = useCoachStore((s) => s.task);
  const selectTask = useCoachStore((s) => s.selectTask);
  return (
    <>
      {status?.enabled && status.build === "mock" && (
        <p
          data-testid="fake-coach"
          className="border-b border-line bg-s2 px-4 py-2 text-[12px] text-live"
        >
          {COACH_COPY.fakeCoach}
        </p>
      )}
      {/* Always there: saved alerts run, and can be turned off, without the coach. */}
      <div className="shrink-0 border-b border-line px-4 py-2">
        <Segmented ariaLabel={COACH_COPY.task} options={TASKS} value={task} onChange={selectTask} />
      </div>
      {task === "alert" ? <AlertInWords /> : <AskTask />}
    </>
  );
}

function AskTask() {
  const status = useCoachStatus();
  if (status.isPending) {
    return (
      <div className="flex flex-col gap-2 p-4" aria-busy="true">
        <Skeleton w="80%" h={20} />
        <Skeleton w="50%" h={20} />
      </div>
    );
  }
  if (!status.data) {
    return (
      <div className="p-4">
        <ErrorState error={toAppError(status.error)} onRetry={() => void status.refetch()} />
      </div>
    );
  }
  if (!status.data.enabled) {
    return (
      <div className="p-4" data-testid="coach-not-set-up">
        <CoachOff text={COACH_COPY.notSetUp} variant="primary" />
      </div>
    );
  }
  const { spent, cap, capReached } = status.data;
  return <Chat spent={spent} cap={cap} capReached={capReached} />;
}

function Chat({ spent, cap, capReached }: { spent: string; cap: string; capReached: boolean }) {
  const queryClient = useQueryClient();
  const { pathname } = useLocation();
  const turns = useCoachStore((s) => s.turns);
  const focusSeq = useCoachStore((s) => s.focusSeq);
  const textareaRef = useRef<HTMLTextAreaElement>(null);
  const busy = turns.some((t) => t.kind === "ask" && isRunning(t));
  const limitText = COACH_COPY.capReached(fmtMoney(cap));

  useEffect(() => {
    textareaRef.current?.focus();
  }, [focusSeq]);

  function ask(text: string) {
    void askCoach(queryClient, text, coachContext(queryClient, pathname));
  }

  return (
    <>
      <Messages turns={turns} />
      {capReached ? (
        <div className="border-t border-line p-3">
          <CapReached cap={cap} />
        </div>
      ) : (
        !busy && (
          <Suggestions
            onAsk={(q) => {
              ask(q);
              // The chip goes away while the coach answers: keep focus in the dock.
              textareaRef.current?.focus();
            }}
          />
        )
      )}
      <Composer
        textareaRef={textareaRef}
        disabled={busy || capReached}
        disabledReason={capReached ? limitText : COACH_COPY.stillAnswering}
        onSend={ask}
        label={COACH_COPY.composer}
        placeholder={COACH_COPY.composer}
        sendLabel={COACH_COPY.send}
        limit={{ max: MAX_CHARS, message: COACH_COPY.tooLong }}
        footer={
          <span className="flex flex-col gap-1 text-[12px]">
            <span className={nearLimit(spent, cap) ? "text-live" : undefined}>
              {COACH_COPY.spend(fmtMoney(spent), fmtMoney(cap))}
            </span>
            <span>{COACH_COPY.disclaimer}</span>
          </span>
        }
      />
    </>
  );
}
