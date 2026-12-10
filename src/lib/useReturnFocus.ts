import { useEffect, useState } from "react";

/**
 * UI_SPEC §9 (P7-05): for panels that open in place (inline forms, Replace order mode).
 * Remembers the element that had focus when the component first rendered (the button that
 * opened it) and gives focus back to it on unmount, if it is still on screen. Without this,
 * closing the panel drops keyboard focus to the top of the page.
 */
export function useReturnFocus(): void {
  const [opener] = useState(() =>
    typeof document !== "undefined" && document.activeElement instanceof HTMLElement
      ? document.activeElement
      : null,
  );
  useEffect(
    () => () => {
      // Only when focus was lost with the panel; never pull it from where the user moved it.
      const active = document.activeElement;
      const lost = active === null || active === document.body;
      if (lost && opener && opener !== document.body && opener.isConnected) opener.focus();
    },
    [opener],
  );
}
