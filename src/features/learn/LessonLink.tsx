// "Open lesson" where an idea comes up (UI_SPEC §10.15). Which lesson is the glossary's call
// (`GlossaryTerm.lessonId`), so no lesson id is written here; nothing shows until a term
// links a lesson that is in the app.
import { useNavigate } from "react-router-dom";
import { Button, type ButtonProps } from "../../components";
import { LEARN_COPY } from "./copy";
import { lessonPath, useLessonForTerm } from "./queries";

export function LessonLink({
  termId,
  ...button
}: { termId: string | null } & Pick<ButtonProps, "variant" | "size" | "className">) {
  const navigate = useNavigate();
  const lesson = useLessonForTerm(termId);
  if (!lesson) return null;
  return (
    <Button
      size="sm"
      {...button}
      aria-label={LEARN_COPY.openLessonLabel(lesson.title)}
      onClick={() => navigate(lessonPath(lesson.id))}
    >
      {LEARN_COPY.openLesson}
    </Button>
  );
}
