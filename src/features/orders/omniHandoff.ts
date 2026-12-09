// Omni → order ticket hand-off (SAFETY.md §6, S-13).
//
// Omni's PREFILL_ORDER NEW drafts (from `omni_action_to_drafts`) go into the ticket batch
// exactly like drafts the user added from the ticket: each is validated fresh with the
// read-only `validate_order`, and only valid drafts whose short is allowed are added.
// Nothing here previews or submits: the user still presses Preview, then Submit, and
// confirms the native dialog (whose order line ends in "· from Omni", built in Rust).

import { validateOrder } from "../../lib/ipc";
import { toAppError, type AppError, type OrderDraft } from "../../lib/types";
import { BLOCK_REASON_TEXT, shortBlocked } from "./ShortCallout";
import { useTicketStore, type BatchItem } from "./useTicketStore";

export type OmniNotAdded = { draft: OrderDraft; reason: string };

export type OmniHandoffResult = {
  added: BatchItem[];
  notAdded: OmniNotAdded[];
  /** True when the 50-order batch limit stopped the hand-off. */
  batchFull: boolean;
};

export const OMNI_BATCH_FULL = "The batch is full (50 orders). Remove some before adding more.";

function firstFieldError(fieldErrors: Record<string, string>): string {
  const first = Object.values(fieldErrors)[0];
  return first ?? "This order isn't valid.";
}

/**
 * Validates each Omni draft and appends the valid ones to the ticket batch, marked
 * `source: 'omni'` (the "From Omni" badge). Drafts already in the batch (same draftId)
 * are skipped. Never sends anything.
 */
export async function loadOmniDraftsIntoBatch(
  drafts: readonly OrderDraft[],
): Promise<OmniHandoffResult> {
  const result: OmniHandoffResult = { added: [], notAdded: [], batchFull: false };
  for (const original of drafts) {
    const draft: OrderDraft = { ...original, source: "omni" };
    const store = useTicketStore.getState();
    if (store.batch.some((b) => b.draft.draftId === draft.draftId)) continue;

    let reason: string | null = null;
    let item: BatchItem | null = null;
    try {
      const v = await validateOrder(draft);
      if (shortBlocked(v.short)) {
        const why = v.short?.blockReason
          ? BLOCK_REASON_TEXT[v.short.blockReason]
          : BLOCK_REASON_TEXT.unknown_shortability;
        reason = `Can't short ${draft.symbol}: ${why}.`;
      } else if (!v.ok) {
        reason = firstFieldError(v.fieldErrors);
      } else {
        item = { draft, planned: v.planned };
      }
    } catch (e) {
      const err: AppError = toAppError(e);
      reason = err.message;
    }

    if (item) {
      if (!useTicketStore.getState().addToBatch(item)) {
        result.batchFull = true;
        break;
      }
      result.added.push(item);
    } else {
      result.notAdded.push({ draft, reason: reason ?? "This order isn't valid." });
    }
  }
  return result;
}
