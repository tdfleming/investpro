import { useId, useRef, type KeyboardEvent, type ReactNode } from "react";
import { cx } from "../../components/cx";

export type TabDef<T extends string> = { id: T; label: string };

export type TabsProps<T extends string> = {
  tabs: readonly TabDef<T>[];
  value: T;
  onChange: (id: T) => void;
  ariaLabel: string;
  /** The selected tab's panel (only the selected panel is rendered). */
  children: ReactNode;
  className?: string;
};

/**
 * WAI-ARIA tabs (same look and keys as the order lists): ←/→ move and select, Home/End
 * jump; only the selected tab is in the tab order. Only the selected panel is mounted, so
 * a tab's data is fetched when it is first opened.
 */
export function Tabs<T extends string>({
  tabs,
  value,
  onChange,
  ariaLabel,
  children,
  className,
}: TabsProps<T>) {
  const baseId = useId();
  const refs = useRef<Partial<Record<T, HTMLButtonElement | null>>>({});

  function onKeyDown(e: KeyboardEvent<HTMLButtonElement>, index: number) {
    let next: number | null = null;
    if (e.key === "ArrowRight") next = (index + 1) % tabs.length;
    else if (e.key === "ArrowLeft") next = (index - 1 + tabs.length) % tabs.length;
    else if (e.key === "Home") next = 0;
    else if (e.key === "End") next = tabs.length - 1;
    if (next === null) return;
    e.preventDefault();
    const t = tabs[next];
    if (!t) return;
    onChange(t.id);
    refs.current[t.id]?.focus();
  }

  return (
    <div className={cx("flex flex-col gap-4", className)}>
      <div
        role="tablist"
        aria-label={ariaLabel}
        className="flex flex-wrap items-center gap-1 border-b border-line-soft pb-2"
      >
        {tabs.map((t, i) => {
          const selected = t.id === value;
          return (
            <button
              key={t.id}
              ref={(el) => {
                refs.current[t.id] = el;
              }}
              type="button"
              role="tab"
              id={`${baseId}-tab-${t.id}`}
              aria-selected={selected}
              aria-controls={`${baseId}-panel-${t.id}`}
              tabIndex={selected ? 0 : -1}
              onClick={() => onChange(t.id)}
              onKeyDown={(e) => onKeyDown(e, i)}
              className={cx(
                "inline-flex h-8 items-center rounded-sm px-3 text-[13px] transition-colors duration-150 ease-out",
                selected
                  ? "bg-s3 font-semibold text-text"
                  : "text-text-2 hover:bg-s2 hover:text-text",
              )}
            >
              {t.label}
            </button>
          );
        })}
      </div>
      <div
        role="tabpanel"
        id={`${baseId}-panel-${value}`}
        aria-labelledby={`${baseId}-tab-${value}`}
        tabIndex={0}
        className="min-w-0"
      >
        {children}
      </div>
    </div>
  );
}
