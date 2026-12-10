import { useEffect, useMemo } from "react";
import { NavLink, useNavigate } from "react-router-dom";
import { modalOpen, navShortcutIndex } from "../../lib/keyboard";
import { useGuidedPractice, useMode } from "./modeStore";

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

/** Guided side nav (UI_SPEC §10.3), above the divider. */
export const GUIDED_PRIMARY_ITEMS: readonly NavItem[] = [
  { label: "Today", to: "/today" },
  { label: "Discover", to: "/discover" },
  { label: "Holdings", to: "/holdings" },
  { label: "Trade", to: "/trade" },
  { label: "Journal", to: "/journal" },
  { label: "Learn", to: "/learn" },
];

/** Guided side nav below the divider: Practice only while money is practice. */
export function guidedSecondaryItems(practice: boolean): readonly NavItem[] {
  return practice ? [{ label: "Practice", to: "/practice" }, ...SECONDARY_ITEMS] : SECONDARY_ITEMS;
}

/** Guided: ⌘1…⌘7 follow the whole nav order, divider ignored (UI_SPEC §10.3). */
export const GUIDED_SHORTCUT_COUNT = 7;
/** Pro: ⌘1…⌘8 open the primary items (UI_SPEC §8). */
export const PRO_SHORTCUT_COUNT = 8;

function navLinkClass({ isActive }: { isActive: boolean }): string {
  return [
    "flex h-9 items-center rounded-sm px-3 text-[14px] transition-colors",
    isActive
      ? "bg-s3 font-semibold text-text"
      : "font-normal text-text-2 hover:bg-s2 hover:text-text",
  ].join(" ");
}

/**
 * ⌘1…⌘N / Ctrl+1…N open `items` in order (UI_SPEC §8; Guided §10.3). A modifier shortcut,
 * so it works from inside inputs too (like ⌘K), but not while an in-window modal dialog is
 * open.
 */
export function useNavShortcuts(items: readonly NavItem[] = PRIMARY_ITEMS): void {
  const navigate = useNavigate();
  useEffect(() => {
    function onKey(e: KeyboardEvent) {
      if (e.defaultPrevented) return;
      const index = navShortcutIndex(e, items.length);
      if (index === null) return;
      if (modalOpen()) return;
      const item = items[index];
      if (!item) return;
      e.preventDefault();
      navigate(item.to);
    }
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [navigate, items]);
}

function shortcutFor(index: number, count: number): string | undefined {
  return index < count ? `Meta+${index + 1} Control+${index + 1}` : undefined;
}

export function SideNav() {
  const mode = useMode();
  const practice = useGuidedPractice();
  const guided = mode === "guided";
  const primary = guided ? GUIDED_PRIMARY_ITEMS : PRIMARY_ITEMS;
  const secondary = guided ? guidedSecondaryItems(practice) : SECONDARY_ITEMS;
  const shortcutItems = useMemo(
    () =>
      guided
        ? [...GUIDED_PRIMARY_ITEMS, ...guidedSecondaryItems(practice)].slice(
            0,
            GUIDED_SHORTCUT_COUNT,
          )
        : PRIMARY_ITEMS.slice(0, PRO_SHORTCUT_COUNT),
    [guided, practice],
  );
  useNavShortcuts(shortcutItems);
  const count = shortcutItems.length;
  return (
    <nav
      aria-label="Primary"
      className="flex w-[212px] shrink-0 flex-col border-r border-line bg-bg-side px-2.5 py-3"
    >
      <ul className="flex flex-col gap-0.5">
        {primary.map((item, i) => (
          <li key={item.to}>
            <NavLink
              to={item.to}
              className={navLinkClass}
              aria-keyshortcuts={shortcutFor(i, count)}
            >
              {item.label}
            </NavLink>
          </li>
        ))}
      </ul>

      <div className="my-3 border-t border-line-soft" role="separator" />

      <ul className="flex flex-col gap-0.5">
        {secondary.map((item, i) => (
          <li key={item.to}>
            <NavLink
              to={item.to}
              className={navLinkClass}
              aria-keyshortcuts={guided ? shortcutFor(primary.length + i, count) : undefined}
            >
              {item.label}
            </NavLink>
          </li>
        ))}
      </ul>
    </nav>
  );
}
