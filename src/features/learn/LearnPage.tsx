// Learn (`/learn`, UI_SPEC §10.15, task N6-01): the shipped lessons grouped by topic, with a
// done mark. Local reads only (`learn_lessons`); nothing here calls the coach.
import { Link } from "react-router-dom";
import { Badge, Card, EmptyState, ErrorState, Skeleton } from "../../components";
import { CheckIcon } from "../../components/icons";
import { toAppError, type LessonSummary, type LessonTopic } from "../../lib/types";
import { LEARN_COPY } from "./copy";
import { lessonPath, useLessons } from "./queries";

const TOPICS: readonly LessonTopic[] = ["basics", "orders", "risk", "taxes"];

export function DoneMark() {
  return (
    <Badge tone="gain" className="gap-1" data-testid="lesson-done">
      <CheckIcon size={12} />
      {LEARN_COPY.done}
    </Badge>
  );
}

export function LearnPage() {
  const lessons = useLessons();

  return (
    <section aria-labelledby="learn-title" className="flex max-w-[720px] flex-col gap-6">
      <header className="flex flex-col gap-2">
        <h1 id="learn-title" className="text-[22px] font-bold text-text">
          {LEARN_COPY.title}
        </h1>
        <p className="text-[14px] text-text-2">{LEARN_COPY.lead}</p>
      </header>

      {lessons.data ? (
        lessons.data.length === 0 ? (
          <Card>
            <EmptyState text={LEARN_COPY.empty} />
          </Card>
        ) : (
          TOPICS.map((topic) => {
            const rows = lessons.data.filter((l) => l.topic === topic);
            return rows.length === 0 ? null : (
              <Card key={topic} title={LEARN_COPY.topics[topic]} flush>
                <ul className="flex flex-col">
                  {rows.map((l) => (
                    <LessonRow key={l.id} lesson={l} />
                  ))}
                </ul>
              </Card>
            );
          })
        )
      ) : lessons.isPending ? (
        <div className="flex flex-col gap-3" data-testid="learn-loading">
          {[0, 1, 2].map((i) => (
            <Skeleton key={i} w="100%" h={56} />
          ))}
        </div>
      ) : lessons.isError ? (
        <ErrorState error={toAppError(lessons.error)} onRetry={() => void lessons.refetch()} />
      ) : null}
    </section>
  );
}

function LessonRow({ lesson }: { lesson: LessonSummary }) {
  return (
    <li className="flex items-center justify-between gap-4 border-b border-line-soft px-4 py-3 last:border-b-0">
      <div className="flex min-w-0 flex-col gap-0.5">
        <Link
          to={lessonPath(lesson.id)}
          className="text-[14px] font-medium text-accent-text hover:underline"
        >
          {lesson.title}
        </Link>
        <span className="text-[12px] text-muted">{LEARN_COPY.minutes(lesson.minutes)}</span>
      </div>
      {lesson.done && <DoneMark />}
    </li>
  );
}
