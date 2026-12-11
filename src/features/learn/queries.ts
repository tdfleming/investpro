// Lessons and the graduation checklist (IPC.md `commands/learn.rs`, N6). Local reads only: no
// API call, no cost. Lesson content is static; only `done` changes (`learn_mark_done`).
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useGlossary } from "../../components";
import { learnGraduation, learnLesson, learnLessons, learnMarkDone } from "../../lib/ipc";
import type { LessonSummary } from "../../lib/types";

export const learnKeys = {
  lessons: ["learn", "lessons"] as const,
  lesson: (id: string) => ["learn", "lesson", id] as const,
  graduation: ["learn", "graduation"] as const,
};

export const lessonPath = (id: string) => `/learn/${encodeURIComponent(id)}`;

export function useLessons(enabled = true) {
  return useQuery({ queryKey: learnKeys.lessons, queryFn: () => learnLessons(), enabled });
}

export function useLesson(id: string) {
  return useQuery({ queryKey: learnKeys.lesson(id), queryFn: () => learnLesson(id) });
}

export function useGraduation() {
  return useQuery({ queryKey: learnKeys.graduation, queryFn: () => learnGraduation() });
}

/** Marks a lesson done (when every answer is right) and refreshes what shows progress. */
export function useMarkDone(id: string) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: (answers: Record<string, string>) => learnMarkDone(id, answers),
    onSuccess: (result) => {
      if (!result.done) return;
      void queryClient.invalidateQueries({ queryKey: learnKeys.lessons });
      void queryClient.invalidateQueries({ queryKey: learnKeys.lesson(id) });
      void queryClient.invalidateQueries({ queryKey: learnKeys.graduation });
    },
  });
}

/**
 * The lesson a glossary term links (`GlossaryTerm.lessonId`), with its title; null when it links
 * none or the lesson isn't in the app. Lessons are read only once some term links one.
 */
export function useLessonForTerm(termId: string | null): LessonSummary | null {
  const glossary = useGlossary();
  const lessonId = termId ? glossary.data?.find((t) => t.id === termId)?.lessonId : undefined;
  const lessons = useLessons(lessonId !== undefined);
  return (lessonId && lessons.data?.find((l) => l.id === lessonId)) || null;
}
