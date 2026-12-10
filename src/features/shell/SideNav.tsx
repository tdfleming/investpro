import { useEffect } from "react";
import { NavLink, useNavigate } from "react-router-dom";
import { modalOpen } from "../../lib/keyboard";

type NavItem = {
  label: string;
  to: string;
};

/** In order: ⌘1…⌘8 / Ctrl+1…8 open them (UI_SPEC §8). */
export const PRIMARY_ITEMS: readonly NavItem[] = [
  { label: "Portfolio", to: "/portfolio" },
  { label: "Orders", to: "/orders" },
  { label: "Markets", to: "/markets" },
  { label: "Watchlists", to: "/watchlists" },
  { label: "Screeners", to: "/screeners" },
  { label: "Options", to: "/options" },
  { label: "Research", to: "/research" },
  { label: "Alerts", to: "/alerts" },
];

const SECONDARY_ITEMS: readonly NavItem[] = [{ label: "Settings", to: "/settings" }];

function navLinkClass({ isActive }: { isActive: boolean }): string {
  return [
    "flex h-9 items-center rounded-sm px-3 text-[14px] transition-colors",
    isActive
      ? "bg-s3 font-semibold text-text"
      : "font-normal text-text-2 hover:bg-s2 hover:text-text",
  ].join(" ");
}

/**
 * ⌘1…⌘8 / Ctrl+1…8 open the side nav items in order (UI_SPEC §8). A modifier shortcut, so it
 * works from inside inputs too (like ⌘K), but not while an in-window modal dialog is open.
 */
export function useNavShortcuts(): void {
  const navigate = useNavigate();
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (!(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey || e.defaultPrevented) return;
      if (!/^[1-8]$/.test(e.key)) return;
      if (modalOpen()) return;
      const item = PRIMARY_ITEMS[Number.parseInt(e.key, 10) - 1];
      if (!item) return;
      e.preventDefault();
      navigate(item.to);
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [navigate]);
}

export function SideNav() {
  useNavShortcuts();
  return (
    <nav
      aria-label="Primary"
      className="flex w-[212px] shrink-0 flex-col border-r border-line bg-bg-side px-2.5 py-3"
    >
      <ul className="flex flex-col gap-0.5">
        {PRIMARY_ITEMS.map((item, i) => (
          <li key={item.to}>
            <NavLink
              to={item.to}
              className={navLinkClass}
              aria-keyshortcuts={`Meta+${i + 1} Control+${i + 1}`}
            >
              {item.label}
            </NavLink>
          </li>
        ))}
      </ul>

      <div className="my-3 border-t border-line-soft" role="separator" />

      <ul className="flex flex-col gap-0.5">
        {SECONDARY_ITEMS.map((item) => (
          <li key={item.to}>
            <NavLink to={item.to} className={navLinkClass}>
              {item.label}
            </NavLink>
          </li>
        ))}
      </ul>
    </nav>
  );
}
