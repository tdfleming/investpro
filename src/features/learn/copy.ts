// Learn copy (UI_SPEC §10.15, §10.7 graduation card). Strings from the spec are exact; the ones
// marked "invented" are listed in UI_SPEC's as-built notes (N6-01, N6-03).
import type { GraduationItemId, LessonTopic } from "../../lib/types";

export const LEARN_COPY = {
  title: "Learn",
  // invented: the list's lead, empty line and done mark
  lead: "Short lessons, 3 to 5 minutes each.",
  empty: "No lessons yet.",
  done: "Done",
  minutes: (n: number) => `${n} min read`,
  topics: {
    basics: "Basics",
    orders: "Placing orders",
    risk: "Risk",
    taxes: "Taxes basics",
  } satisfies Record<LessonTopic, string>,

  // Lesson page
  // invented: the way back, the quiz heading and results
  allLessons: "All lessons",
  quizTitle: "Check what you learned",
  markDone: "Mark as done",
  marking: "Checking…",
  lessonDone: "Lesson done.",
  wrong: "Needs another look.",
  failed: (n: number) =>
    n === 1 ? "1 answer needs another look." : `${n} answers need another look.`,
  askCoach: "Ask the coach about this lesson",
  /** Under a coach answer that used a lesson. */
  fromLesson: (title: string) => `From the lesson: ${title}`,
  // UI_SPEC §10.3 item 3; also used next to journal facts (invented there)
  openLesson: "Open lesson",
  openLessonLabel: (title: string) => `Open lesson: ${title}`,
} as const;

export const GRADUATION_COPY = {
  title: "Graduate to real money",
  // invented: a short lead (the checklist items are the spec's, see `items`)
  lead: "Some things to try with pretend money first.",
  items: {
    plan_accepted: "Accept your plan",
    // The spec says 5; Rust counts 3 (IPC.md N6 decisions), so the label follows Rust.
    practice_trades: "Make 5 practice trades with a reason",
    rebalance_done: "Do one rebalance",
    basics_done: "Finish the basics lessons",
  } satisfies Record<GraduationItemId, string>,
  // invented: the state read out with each item (the tick is not the only cue)
  itemDone: "Done",
  itemNotYet: "Not yet",
  note: "This is a suggestion. You decide when you're ready.",
  switch: "Switch to real money…",
} as const;
