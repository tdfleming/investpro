// Placeholder for the Guided screens later N-tasks build (UI_SPEC §10.2–§10.15). N1-07 only
// wires the routes and navigation; each task replaces its placeholder with the real screen.

export function GuidedPlaceholder({ title }: { title: string }) {
  return (
    <section aria-labelledby="guided-placeholder-title" className="flex flex-col gap-2">
      <h1 id="guided-placeholder-title" className="text-[22px] font-bold text-text">
        {title}
      </h1>
    </section>
  );
}
