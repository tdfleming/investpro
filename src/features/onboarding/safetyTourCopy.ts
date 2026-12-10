// Safety tour copy (docs/UI_SPEC.md §6.4 is the source of truth; keep the two identical).
// Every sentence describes how the app behaves today (SAFETY.md S-2..S-4, S-7, S-12, S-13,
// §7; UI_SPEC §4, §6.1, §6.3, §8). Change the spec first, then this file.

export const TOUR_LABEL = "Safety tour";
export const SKIP_LABEL = "Skip tour";
export const BACK_LABEL = "Back";
export const NEXT_LABEL = "Next";
export const DONE_LABEL = "Done";
export const REOPEN_NOTE = "You can open this tour again from Settings.";

/** Which top-bar control the step shows a (non-interactive) picture of. */
export type TourVisual = "live-off" | "cancel-all" | null;

export type TourStep = {
  title: string;
  paragraphs: readonly string[];
  visual: TourVisual;
};

export const TOUR_STEPS: readonly TourStep[] = [
  {
    title: "Live trading starts off",
    visual: "live-off",
    paragraphs: [
      "While the top-bar switch reads LIVE TRADING OFF, nothing can be submitted: no new orders, no replaces and no option instructions. You can still look around and preview orders.",
      "It is off every time InvestPro starts. To turn it on, click the switch and press Turn on in the system dialog. Click it again to turn it off; that needs no confirmation.",
      "It also turns itself off when your key expires, is removed or is locked, when you switch accounts or paste a new key, and when you close the window to the tray.",
    ],
  },
  {
    title: "Every order is previewed first",
    visual: null,
    paragraphs: [
      "Add orders to the ticket and press Preview batch. ClearStreet checks them and InvestPro shows the estimated cost or proceeds and your buying power after. Preview never sends anything.",
      "Only the orders in the preview can be submitted, and a preview lasts 60 seconds. If you change the batch, or the account or connection changes, preview again.",
      "Short sales are checked before the preview: selling short is allowed only in a margin account, for easy-to-borrow stocks that aren't restricted from shorting, and writing options is blocked.",
    ],
  },
  {
    title: "You confirm every action in a system dialog",
    visual: null,
    paragraphs: [
      "Submit, replace, cancel, cancel all and option instructions each open a system dialog that lists exactly what will be sent. Nothing goes to ClearStreet until you press the confirm button, for example “Send 2 orders” or “Cancel order”. Any other choice sends nothing.",
      "No keyboard shortcut submits an order, turns on live trading or cancels all. Omni suggestions only fill in the ticket or open a screen; they go through the same preview and confirmation.",
      "Order changes are never retried automatically. If ClearStreet's answer doesn't arrive, InvestPro says so and checks the order's status with ClearStreet (unconfirmed new orders show as UNKNOWN); you decide what to do next.",
    ],
  },
  {
    title: "Cancel all is your kill switch",
    visual: "cancel-all",
    paragraphs: [
      "Cancel all (n) in the top bar cancels every open order in the selected account; n is how many are open. It is greyed out when nothing is open.",
      "It works even when live trading is off. You still confirm in a system dialog first. Filled shares are not reversed.",
      "To cancel one order, use Cancel on its row on the Orders page. To stop new orders from being sent, switch live trading off.",
    ],
  },
];

/** "Step 2 of 4" */
export function stepLabel(index: number, total: number = TOUR_STEPS.length): string {
  return `Step ${index + 1} of ${total}`;
}

// Settings → Safety card.
export const SETTINGS_CARD_TITLE = "Safety";
export const SETTINGS_TEXT =
  "A short tour of live trading, previews, confirmations and Cancel all.";
export const SETTINGS_BUTTON = "Show safety tour";
