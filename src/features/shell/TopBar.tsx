import { useEffect, useRef } from "react";
import logoUrl from "../../assets/logo.svg";
import { SearchBox } from "../market/SearchBox";
import { useOmniStore } from "../omni/omniStore";
import { CancelAllButton } from "../orders/CancelAllButton";
import { AccountPicker } from "./AccountPicker";
import { LiveToggle } from "./LiveToggle";
import { MarketStatus } from "./MarketStatus";
import { ModeChip, PracticeChip, RealMoneyChip } from "./ModeChips";
import { useGuidedPractice } from "./modeStore";

/** "✦" icon button; focus comes back here when the dock closes. */
function OmniToggle() {
  const open = useOmniStore((s) => s.open);
  const toggle = useOmniStore((s) => s.toggle);
  const ref = useRef<HTMLButtonElement>(null);
  const wasOpen = useRef(open);
  useEffect(() => {
    const dock = document.getElementById("omni-dock");
    if (wasOpen.current && !open && (!dock || !dock.isConnected)) {
      const active = document.activeElement;
      if (active === null || active === document.body) ref.current?.focus();
    }
    wasOpen.current = open;
  }, [open]);
  return (
    <button
      ref={ref}
      type="button"
      aria-label="Open Omni AI"
      aria-expanded={open}
      aria-controls="omni-dock"
      title="Omni AI (⌘J / Ctrl+J)"
      onClick={toggle}
      className={
        open
          ? "flex h-8 w-8 items-center justify-center rounded-sm border border-accent bg-accent-soft text-[14px] text-accent-text"
          : "flex h-8 w-8 items-center justify-center rounded-sm border border-line bg-s2 text-[14px] text-accent-text hover:bg-s3"
      }
    >
      <span aria-hidden="true">✦</span>
    </button>
  );
}

export function TopBar() {
  const practice = useGuidedPractice();
  return (
    <header className="flex h-[52px] shrink-0 items-center justify-between gap-3 border-b border-line bg-s1 px-3">
      <div className="flex min-w-0 items-center gap-3">
        {/* Brand mark (UI_SPEC §4) */}
        <div className="flex shrink-0 items-center gap-2">
          <img src={logoUrl} alt="" width={26} height={26} className="h-[26px] w-[26px]" />
          <span className="text-[17px] leading-none font-extrabold tracking-[-0.02em]">
            <span className="text-text">Invest</span>
            <span className="text-accent-text">Pro</span>
          </span>
        </div>

        {/* Account picker: hidden when there is only one account (UI_SPEC §4) */}
        <AccountPicker />

        {/* Symbol search, ⌘K / Ctrl+K (UI_SPEC §4, task P2-02) */}
        <SearchBox />
      </div>

      <div className="flex shrink-0 items-center gap-2.5">
        <MarketStatus />

        {/* Guided / Pro → Settings → Mode (UI_SPEC §10.1) */}
        <ModeChip />

        {/* Guided real money (UI_SPEC §10.1), left of the live toggle */}
        <RealMoneyChip />

        {/* Practice money (UI_SPEC §10.1): the PRACTICE badge, and no live toggle */}
        <PracticeChip />

        {/* Live trading toggle (UI_SPEC §6.1); hidden with practice money (§10.1) */}
        {!practice && <LiveToggle />}

        {/* Cancel all kill switch with the open-order count (UI_SPEC §4; Rust raises the native dialog) */}
        <CancelAllButton />

        {/* Omni AI dock toggle (UI_SPEC §4, §5.8; ⌘J / Ctrl+J) */}
        <OmniToggle />
      </div>
    </header>
  );
}
