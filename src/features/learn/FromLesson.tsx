// Under a coach answer that used a lesson (UI_SPEC §10.15): "From the lesson: {title}". The
// answer's `lesson` citations carry the lesson's title as their label (Rust `get_lesson`);
// a title that matches a lesson in the app links to it.
import { Link } from "react-router-dom";
import type { Citation } from "../../lib/types";
import { LEARN_COPY } from "./copy";
import { lessonPath, useLessons } from "./queries";

export function FromLesson({ citations }: { citations: readonly Citation[] }) {
  const titles = [...new Set(citations.filter((c) => c.source === "lesson").map((c) => c.label))];
  const lessons = useLessons(titles.length > 0);
  if (titles.length === 0) return null;
  return (
    <ul className="flex flex-col gap-1 text-[13px] text-text-2" data-testid="from-lesson">
      {titles.map((title) => {
        const lesson = lessons.data?.find((l) => l.title === title);
        return (
          <li key={title}>
            {lesson ? (
              <Link to={lessonPath(lesson.id)} className="text-accent-text hover:underline">
                {LEARN_COPY.fromLesson(title)}
              </Link>
            ) : (
              LEARN_COPY.fromLesson(title)
            )}
          </li>
        );
      })}
    </ul>
  );
}
