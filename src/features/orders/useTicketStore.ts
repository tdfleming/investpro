// App state for the order ticket and the batch (docs/UI_SPEC.md §5.4, SAFETY.md §4).
//
// The batch lives here (not in the form) so it survives navigating away from /orders, and
// so other screens (instrument page Buy/Sell, option chain prices) can open the ticket
// pre-filled with `openTicket`. Nothing here talks to Rust; the components call
// `src/lib/ipc.ts`. The preview token is only ever handed back to `submit_batch`.

import { create } from "zustand";
import type {
  Instrument,
  Order,
  OrderDraft,
  PlannedOrder,
  PreviewResult,
  ReplaceChanges,
  Side,
} from "../../lib/types";

/** SAFETY.md S-14: 1–50 orders per batch, counted after splitting. */
export const MAX_BATCH = 50;

/** Preview lifetime when Rust's `expiresAt` can't be read (IPC.md: now + 60 s). */
export const PREVIEW_TTL_MS = 60_000;

export type BatchItem = {
  draft: OrderDraft;
  /** From the `validate_order` result when it was added (1 or 2 orders after a split). */
  planned: PlannedOrder[];
};

/** What another screen asks the ticket to show (UI_SPEC §5.5 "Buy"/"Sell", §5.6 chain). */
export type TicketPrefill = {
  symbol: string;
  instrumentId?: string;
  /** Full instrument when the caller already has it; otherwise the ticket fetches it. */
  instrument?: Instrument | null;
  side?: Side;
  limitPrice?: string;
};

export type PreviewStatus =
  /** Token valid: Submit can be pressed (if live trading is on). */
  | "fresh"
  /** `preview-invalidated`, 60 s passed, or an edit: "Preview expired. Preview again." */
  | "expired"
  /** Token already handed to `submit_batch` (single use). */
  | "used";

/**
 * Where the current preview came from. `resubmit`: "Send again…" on an UNKNOWN row
 * (`resubmit_unknown_order`); its orders are not the batch's drafts, so sending it must
 * not clear the batch.
 */
export type PreviewOrigin = "batch" | "resubmit";

/** Per-field `preview_batch` errors for one draft (`details` keyed "<draftId>.<field>"). */
export type DraftFieldErrors = Record<string, Record<string, string>>;

type TicketStore = {
  batch: BatchItem[];
  preview: PreviewResult | null;
  previewStatus: PreviewStatus;
  previewOrigin: PreviewOrigin;
  /** From the last failed `preview_batch`, by draftId then field; cleared on any batch change. */
  draftErrors: DraftFieldErrors;
  /** The open order the ticket is replacing (UI_SPEC §5.4 "Replace order" mode), if any. */
  replaceTarget: Order | null;
  /**
   * Values suggested by Omni (PREFILL_ORDER MODIFY, SAFETY.md §6) for the replace form.
   * They only pre-fill it: the user still previews and confirms the replace.
   */
  replaceSuggested: ReplaceChanges | null;
  /** Bumped on every openReplace so the replace form restarts from the new values. */
  replaceNonce: number;
  /** "Remove rejected" hides rejected rows; only READY orders are ever sent anyway. */
  hideRejected: boolean;
  /** Pending request from another screen; `nonce` changes on every request. */
  prefill: (TicketPrefill & { nonce: number }) | null;

  /** Appends to the batch. Returns false (and changes nothing) if it would exceed 50. */
  addToBatch: (item: BatchItem) => boolean;
  removeFromBatch: (draftId: string) => void;
  setPreview: (preview: PreviewResult, origin?: PreviewOrigin) => void;
  /**
   * Stores a preview only if the batch is still exactly `previewed` (the array that was
   * sent to `preview_batch`). If the batch changed while the preview was in flight, the
   * result is discarded and the preview stays expired. Returns whether it was stored.
   */
  setPreviewFor: (previewed: readonly BatchItem[], preview: PreviewResult) => boolean;
  /** Splits a `preview_batch` validation error's `details` onto the batch rows. */
  setDraftErrors: (details: Record<string, string> | undefined) => void;
  openReplace: (order: Order, suggested?: ReplaceChanges) => void;
  closeReplace: () => void;
  /** Marks the preview expired. With a token, only if it is the current preview's token. */
  expirePreview: (token?: string) => void;
  markPreviewUsed: () => void;
  /** Drops drafts whose every preview entry was rejected and hides rejected rows. */
  removeRejected: () => void;
  /** After a submit: the batch has been sent (or is being reconciled). */
  clearBatch: () => void;
  openTicket: (prefill: TicketPrefill) => void;
  consumePrefill: () => void;
  reset: () => void;
};

/** Number of API orders in the batch (a split draft counts twice). */
export function batchOrderCount(batch: readonly BatchItem[]): number {
  return batch.reduce((n, item) => n + Math.max(1, item.planned.length), 0);
}

let nonce = 0;

/**
 * `details` keyed "<draftId>.<field>" → `{ draftId: { field: message } }`. Keys without a
 * draft id prefix are ignored (the error message is shown as a whole anyway).
 */
export function splitDraftErrors(details: Record<string, string> | undefined): DraftFieldErrors {
  const out: DraftFieldErrors = {};
  for (const [key, message] of Object.entries(details ?? {})) {
    const dot = key.indexOf(".");
    if (dot <= 0 || dot === key.length - 1) continue;
    const draftId = key.slice(0, dot);
    const field = key.slice(dot + 1);
    out[draftId] = { ...out[draftId], [field]: message };
  }
  return out;
}

const INITIAL = {
  batch: [] as BatchItem[],
  preview: null,
  previewStatus: "expired" as PreviewStatus,
  previewOrigin: "batch" as PreviewOrigin,
  draftErrors: {} as DraftFieldErrors,
  replaceTarget: null as Order | null,
  replaceSuggested: null as ReplaceChanges | null,
  replaceNonce: 0,
  hideRejected: false,
  prefill: null,
};

export const useTicketStore = create<TicketStore>((set, get) => ({
  ...INITIAL,

  addToBatch: (item) => {
    const { batch } = get();
    if (batchOrderCount(batch) + Math.max(1, item.planned.length) > MAX_BATCH) return false;
    // Any change to the batch makes an existing preview meaningless.
    set({
      batch: [...batch, item],
      preview: null,
      previewStatus: "expired",
      hideRejected: false,
      draftErrors: {},
    });
    return true;
  },

  removeFromBatch: (draftId) =>
    set((s) => ({
      batch: s.batch.filter((b) => b.draft.draftId !== draftId),
      preview: null,
      previewStatus: "expired",
      hideRejected: false,
      draftErrors: {},
    })),

  setPreview: (preview, origin = "batch") =>
    set({
      preview,
      previewStatus: "fresh",
      previewOrigin: origin,
      hideRejected: false,
      draftErrors: {},
    }),

  setDraftErrors: (details) => set({ draftErrors: splitDraftErrors(details) }),

  openReplace: (order, suggested) =>
    set((s) => ({
      replaceTarget: order,
      replaceSuggested: suggested ?? null,
      replaceNonce: s.replaceNonce + 1,
    })),

  closeReplace: () => set({ replaceTarget: null, replaceSuggested: null }),

  setPreviewFor: (previewed, preview) => {
    // Every batch change replaces the array, so identity means "unchanged".
    if (get().batch !== previewed) {
      set({ preview: null, previewStatus: "expired", hideRejected: false });
      return false;
    }
    set({
      preview,
      previewStatus: "fresh",
      previewOrigin: "batch",
      hideRejected: false,
      draftErrors: {},
    });
    return true;
  },

  expirePreview: (token) =>
    set((s) => {
      if (!s.preview || s.previewStatus !== "fresh") return {};
      if (token !== undefined && token !== s.preview.token) return {};
      return { previewStatus: "expired" };
    }),

  markPreviewUsed: () => set((s) => (s.preview ? { previewStatus: "used" } : {})),

  removeRejected: () =>
    set((s) => {
      if (!s.preview) return {};
      const entries = s.preview.entries;
      const allRejected = (draftId: string) => {
        const mine = entries.filter((e) => e.draftId === draftId);
        return mine.length > 0 && mine.every((e) => !e.ok);
      };
      // The token stays valid: Rust only sends READY orders (SAFETY.md §4 step 3), so
      // dropping rejected rows from view and from the next preview changes nothing sent.
      return {
        batch: s.batch.filter((b) => !allRejected(b.draft.draftId)),
        hideRejected: true,
      };
    }),

  clearBatch: () => set({ batch: [], hideRejected: false, draftErrors: {} }),

  openTicket: (prefill) => {
    nonce += 1;
    set({ prefill: { ...prefill, nonce } });
  },

  consumePrefill: () => set({ prefill: null }),

  reset: () => set({ ...INITIAL }),
}));
