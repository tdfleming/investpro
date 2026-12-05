import { useId, type HTMLAttributes, type ReactNode } from "react";
import { cx } from "./cx";

export type CardProps = Omit<HTMLAttributes<HTMLElement>, "title"> & {
  /** Section title (15 / 600). Also the card's accessible name. */
  title?: ReactNode;
  /** Header-right controls (buttons, Segmented, LastUpdated…). */
  actions?: ReactNode;
  /** Remove body padding (e.g. a DataTable that runs edge to edge). */
  flush?: boolean;
};

/** UI_SPEC §7 Card: `--s1` panel, `--line` border, `--r-md` radius. */
export function Card({ title, actions, flush = false, children, className, ...rest }: CardProps) {
  const titleId = useId();
  const hasHeader = title !== undefined || actions !== undefined;
  return (
    <section
      aria-labelledby={title !== undefined ? titleId : undefined}
      className={cx("flex min-w-0 flex-col rounded-md border border-line bg-s1", className)}
      {...rest}
    >
      {hasHeader && (
        <header className="flex min-h-12 items-center justify-between gap-3 border-b border-line-soft px-4 py-2">
          {title !== undefined ? (
            <h2 id={titleId} className="text-[15px] font-semibold text-text">
              {title}
            </h2>
          ) : (
            <span />
          )}
          {actions && <div className="flex shrink-0 items-center gap-2">{actions}</div>}
        </header>
      )}
      <div className={cx("min-w-0 flex-1", !flush && "p-4")}>{children}</div>
    </section>
  );
}
