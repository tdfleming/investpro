// Order ticket (docs/UI_SPEC.md §5.4, SAFETY.md §2/§4).
//
// - react-hook-form holds the values; the zod schema (./schema.ts) gives instant feedback
//   and gates "Add to batch" / "Preview batch".
// - Every change is sent to Rust `validate_order` (debounced 250 ms). Rust is
//   authoritative: when its answer matches what's on screen, its field errors and short
//   analysis replace the zod ones.
// - Nothing here can send an order. "Preview batch" calls `preview_batch` (sends nothing);
//   Submit lives in BatchPreview and only passes Rust's token back.
// - Prices and quantities stay strings end to end (CLAUDE.md rule 3). Symbols, including
//   padded OSI option symbols, are never trimmed (rule 6).

import { useEffect, useId, useRef, useState, type KeyboardEvent } from "react";
import { useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import {
  useForm,
  useWatch,
  type FieldErrors,
  type PathValue,
  type Resolver,
} from "react-hook-form";
import {
  Button,
  Callout,
  Card,
  Checkbox,
  Field,
  LastUpdated,
  Money,
  NumberInput,
  Price,
  Segmented,
  Select,
  TextInput,
  type SelectOption,
} from "../../components";
import { errorTone } from "../../lib/errors";
import { balancesKey } from "../../lib/events";
import { fmtQty } from "../../lib/format";
import { getBalances, getInstrument, previewBatch, validateOrder } from "../../lib/ipc";
import { settingsKey, useSettings } from "../../lib/settings";
import {
  toAppError,
  type AppError,
  type Instrument,
  type InstrumentCore,
  type OrderDraft,
  type OrderType,
  type Settings,
  type Side,
  type Strategy,
  type Tif,
  type TrailingOffsetType,
  type ValidationResult,
} from "../../lib/types";
import { useQuote } from "../../lib/useQuotes";
import { instrumentKey } from "../market/InstrumentPage";
import { SearchBox } from "../market/SearchBox";
import { useSessionStore } from "../shell/sessionStore";
import { intervalFor } from "../shell/pollerStatus";
import { estimateOrder } from "./estimate";
import { looksLikeOsi, orderDraftSchema, stripUnusedFields, validateDraft } from "./schema";
import { ShortCallout, shortBlocked } from "./ShortCallout";
import {
  extendedHoursDisabledReason,
  ORDER_TYPES,
  STRATEGIES,
  TIFS,
  isVwapTwap,
  orderTypeOptions,
  strategyOptions,
  tifOptions,
  usesLimitOffset,
  usesLimitPrice,
  usesStopPrice,
  usesTrailing,
} from "./ticketOptions";
import { batchOrderCount, MAX_BATCH, useTicketStore, type BatchItem } from "./useTicketStore";

/** IPC.md `validate_order`: "Called on every ticket change (debounce 250 ms)". */
export const VALIDATE_DEBOUNCE_MS = 250;

export const PREVIEW_NOTE = "Preview never sends. Submitting opens a system confirmation dialog.";
export const BATCH_FULL = "Batches are limited to 50 orders."; // SAFETY.md S-14

/** Form values. Enum fields only ever hold values the controls offer. */
export type TicketValues = {
  draftId: string;
  symbol: string;
  instrumentId?: string;
  side: Side;
  quantity: string;
  orderType: OrderType;
  limitPrice: string;
  stopPrice: string;
  trailingOffset: string;
  trailingOffsetType: TrailingOffsetType;
  limitOffset: string;
  timeInForce: Tif;
  expiresAt: string;
  strategy: Strategy;
  dmaDestination: string;
  strategyStartAt: string;
  strategyEndAt: string;
  extendedHours: boolean;
  source: "ticket" | "omni";
};

type FieldName = keyof TicketValues;

/** Fields that show their own error under the control. Any other error key is listed. */
const FIELD_ERROR_KEYS = new Set<string>([
  "symbol",
  "side",
  "quantity",
  "orderType",
  "limitPrice",
  "stopPrice",
  "trailingOffset",
  "limitOffset",
  "timeInForce",
  "expiresAt",
  "strategy",
  "dmaDestination",
  "extendedHours",
]);

function newDraftId(): string {
  return crypto.randomUUID();
}

/** Settings → Trading defaults a new ticket starts with (UI_SPEC §5.10, task P8-03). */
export type TicketDefaults = { orderType: OrderType; timeInForce: Tif };

/** UI_SPEC §5.4 defaults (Limit, Day), used until settings are loaded. */
export const BUILT_IN_DEFAULTS: TicketDefaults = { orderType: "LIMIT", timeInForce: "DAY" };

/**
 * The user's default order type and TIF, if they are values the ticket offers (else the
 * built-in ones). They only pre-fill the form: every draft is still validated by Rust.
 */
export function ticketDefaults(settings: Settings | undefined): TicketDefaults {
  if (!settings) return BUILT_IN_DEFAULTS;
  const orderType = ORDER_TYPES.some((o) => o.value === settings.defaultOrderType)
    ? settings.defaultOrderType
    : BUILT_IN_DEFAULTS.orderType;
  const timeInForce = TIFS.some((t) => t.value === settings.defaultTif)
    ? settings.defaultTif
    : BUILT_IN_DEFAULTS.timeInForce;
  return { orderType, timeInForce };
}

export function emptyTicket(
  keep: Partial<TicketValues> = {},
  defaults: TicketDefaults = BUILT_IN_DEFAULTS,
): TicketValues {
  return {
    draftId: keep.draftId ?? newDraftId(),
    symbol: "",
    instrumentId: undefined,
    side: "BUY",
    quantity: "",
    orderType: defaults.orderType,
    limitPrice: "",
    stopPrice: "",
    trailingOffset: "",
    trailingOffsetType: "PRICE",
    limitOffset: "",
    timeInForce: defaults.timeInForce,
    expiresAt: "",
    strategy: "SOR",
    dmaDestination: "",
    strategyStartAt: "",
    strategyEndAt: "",
    extendedHours: false,
    source: "ticket",
    ...keep,
  };
}

/** The draft Rust sees: unused fields stripped (V-9), everything else exactly as typed. */
export function toDraft(v: TicketValues): OrderDraft {
  return stripUnusedFields({
    draftId: v.draftId,
    symbol: v.symbol,
    instrumentId: v.instrumentId,
    side: v.side,
    quantity: v.quantity,
    orderType: v.orderType,
    limitPrice: v.limitPrice,
    stopPrice: v.stopPrice,
    trailingOffset: v.trailingOffset,
    trailingOffsetType: v.trailingOffsetType,
    limitOffset: v.limitOffset,
    timeInForce: v.timeInForce,
    expiresAt: v.expiresAt,
    strategy: v.strategy,
    dmaDestination: v.dmaDestination,
    strategyStartAt: v.strategyStartAt,
    strategyEndAt: v.strategyEndAt,
    extendedHours: v.extendedHours,
    source: v.source,
  });
}

/** Stable comparison key: a Rust result counts only for the draft it was computed for. */
function draftKey(d: OrderDraft): string {
  return JSON.stringify(d);
}

// ---- date helpers (timestamps only; never prices) -------------------------------------

const pad = (n: number) => String(n).padStart(2, "0");

function toIsoUtc(d: Date): string {
  return d.toISOString().replace(/\.\d{3}Z$/, "Z");
}

/** `<input type="datetime-local">` value (local time) → ISO UTC, or "" if blank/invalid. */
export function localDateTimeToIso(local: string): string {
  if (local.trim() === "") return "";
  const d = new Date(local);
  return Number.isNaN(d.getTime()) ? "" : toIsoUtc(d);
}

function isoToLocalDateTime(iso: string): string {
  if (iso === "") return "";
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "";
  return `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())}T${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** `<input type="time">` value (today, local) → ISO UTC, or "" if blank/invalid. */
export function localTimeToIso(time: string, today: Date = new Date()): string {
  const m = /^(\d{2}):(\d{2})$/.exec(time);
  if (!m) return "";
  const d = new Date(today);
  d.setHours(Number(m[1]), Number(m[2]), 0, 0); // clock time, not a price
  return toIsoUtc(d);
}

function isoToLocalTime(iso: string): string {
  if (iso === "") return "";
  const d = new Date(iso);
  return Number.isNaN(d.getTime()) ? "" : `${pad(d.getHours())}:${pad(d.getMinutes())}`;
}

/** The typed value for `raw` if it is one of `list` and its option isn't disabled. */
function pickEnabled<T extends string>(
  list: readonly { value: T }[],
  options: readonly SelectOption[],
  raw: string,
): T | undefined {
  const opt = options.find((o) => o.value === raw);
  if (!opt || opt.disabled) return undefined;
  return list.find((o) => o.value === raw)?.value;
}

/**
 * react-hook-form resolver over the zod schema (./schema.ts). The instrument comes from
 * the query cache at validation time, so the context is never stale. Output is a typed
 * `OrderDraft`.
 */
function zodTicketResolver(queryClient: QueryClient): Resolver<TicketValues, unknown, OrderDraft> {
  return (values) => {
    const id = values.instrumentId ?? "";
    const instrument =
      id !== "" ? (queryClient.getQueryData<Instrument>(instrumentKey(id)) ?? null) : null;
    const parsed = orderDraftSchema({ instrument, now: new Date() }).safeParse(values);
    if (parsed.success) return { values: parsed.data, errors: {} };
    const errors: FieldErrors<TicketValues> = {};
    const record: Record<string, { type: string; message: string }> = {};
    for (const issue of parsed.error.issues) {
      const field = String(issue.path[0] ?? "root");
      if (!(field in record)) record[field] = { type: "custom", message: issue.message };
    }
    Object.assign(errors, record);
    return { values: {}, errors };
  };
}

// ---- component ---------------------------------------------------------------------------

type RustState = { key: string; result: ValidationResult };

export function Ticket() {
  const queryClient = useQueryClient();
  const uid = useId();
  const fid = (name: string) => `${uid}-${name}`;

  const batch = useTicketStore((s) => s.batch);
  const addToBatch = useTicketStore((s) => s.addToBatch);
  const setPreviewFor = useTicketStore((s) => s.setPreviewFor);
  const setDraftErrors = useTicketStore((s) => s.setDraftErrors);
  const expirePreview = useTicketStore((s) => s.expirePreview);
  const prefill = useTicketStore((s) => s.prefill);
  const consumePrefill = useTicketStore((s) => s.consumePrefill);
  const batchCount = batchOrderCount(batch);

  const session = useSessionStore((s) => s.session);
  const accountId = session?.state === "connected" ? session.selectedAccountId : undefined;

  // Settings → Trading defaults (P8-03). Usually already cached by the time the ticket
  // mounts; if they arrive later, they are applied once to fields the user hasn't touched.
  // A prefill or a post-add reset counts as applying them (`defaultsApplied`), and a late
  // default never moves the ticket off a limit-price type while a limit price is entered,
  // so a price on screen is never hidden or stripped.
  const settings = useSettings();
  const defaults = ticketDefaults(settings.data);
  const form = useForm<TicketValues, unknown, OrderDraft>({
    defaultValues: emptyTicket({}, defaults),
    resolver: zodTicketResolver(queryClient),
  });
  const defaultsApplied = useRef(settings.data !== undefined);
  useEffect(() => {
    if (defaultsApplied.current || !settings.data) return;
    defaultsApplied.current = true;
    const late = ticketDefaults(settings.data);
    const keepsPrice =
      usesLimitPrice(form.getValues("orderType")) &&
      form.getValues("limitPrice") !== "" &&
      !usesLimitPrice(late.orderType);
    if (!form.getFieldState("orderType").isDirty && !keepsPrice) {
      form.setValue("orderType", late.orderType);
    }
    if (!form.getFieldState("timeInForce").isDirty) {
      form.setValue("timeInForce", late.timeInForce);
    }
  }, [settings.data, form]);
  const watched = useWatch({ control: form.control });
  const values: TicketValues = { ...emptyTicket({ draftId: "" }), ...watched };

  const instrumentId = values.instrumentId ?? "";
  const instrumentQuery = useQuery({
    queryKey: instrumentKey(instrumentId),
    queryFn: () => getInstrument(instrumentId),
    enabled: instrumentId !== "",
  });
  const instrument: Instrument | null = instrumentId !== "" ? (instrumentQuery.data ?? null) : null;

  const balances = useQuery({
    queryKey: balancesKey(accountId),
    queryFn: getBalances,
    enabled: accountId !== undefined,
  });

  const { snapshot, updatedAt } = useQuote("ticket", instrumentId);

  const [touched, setTouched] = useState<Partial<Record<string, boolean>>>({});
  const [showAll, setShowAll] = useState(false);
  const [rust, setRust] = useState<RustState | null>(null);
  const [busy, setBusy] = useState<"add" | "preview" | null>(null);
  const [actionError, setActionError] = useState<AppError | null>(null);

  // ---- prefill from other screens (instrument page, option chain) ----
  const prefillNonce = prefill?.nonce;
  const quantityFieldId = fid("quantity");
  useEffect(() => {
    const request = useTicketStore.getState().prefill;
    if (prefillNonce === undefined || !request) return;
    if (request.instrument && request.instrumentId) {
      queryClient.setQueryData(instrumentKey(request.instrumentId), request.instrument);
    }
    // A prefilled price needs a type that uses it (like taking a quote): keep the default
    // type if it does, else Limit.
    const d = ticketDefaults(queryClient.getQueryData<Settings>(settingsKey));
    const orderType = request.limitPrice && !usesLimitPrice(d.orderType) ? "LIMIT" : d.orderType;
    // The prefill chose the type; settings that load later must not override it.
    defaultsApplied.current = true;
    form.reset(
      emptyTicket(
        {
          symbol: request.symbol,
          instrumentId: request.instrumentId,
          side: request.side ?? "BUY",
          limitPrice: request.limitPrice ?? "",
          orderType,
        },
        d,
      ),
    );
    consumePrefill();
    // P7-05: the screen that asked (instrument page B/S, chain price) is gone, so focus fell
    // to the page. Put it on Quantity, the next thing to fill. Never steals focus otherwise.
    const active = document.activeElement;
    if (active === null || active === document.body) {
      document.getElementById(quantityFieldId)?.focus();
    }
  }, [prefillNonce, form, queryClient, consumePrefill, quantityFieldId]);

  // ---- Rust validate_order on every change, debounced ----
  const key = draftKey(toDraft(values));
  const seq = useRef(0);
  useEffect(() => {
    const draft = JSON.parse(key) as OrderDraft;
    if (draft.symbol === "") return;
    const mine = ++seq.current;
    const t = setTimeout(() => {
      validateOrder(draft)
        .then((result) => {
          if (mine === seq.current) setRust({ key, result });
        })
        .catch(() => {
          // Rust unreachable: the zod errors stay on screen; Add/Preview re-validate.
        });
    }, VALIDATE_DEBOUNCE_MS);
    return () => clearTimeout(t);
  }, [key]);

  const rustCurrent = rust !== null && rust.key === key ? rust.result : null;
  const zodErrors = validateDraft(values, { instrument, now: new Date() });
  const errors: Record<string, string> = rustCurrent ? rustCurrent.fieldErrors : zodErrors;
  const shown = (name: string): string | undefined =>
    showAll || touched[name] ? errors[name] : undefined;
  const otherErrors = Object.entries(errors).filter(
    ([k]) => !FIELD_ERROR_KEYS.has(k) && (showAll || touched[k]),
  );

  const short = rustCurrent?.short ?? null;
  const blocked = shortBlocked(short);
  const isOption =
    instrument?.instrument_type != null
      ? instrument.instrument_type === "OPTION"
      : looksLikeOsi(values.symbol);
  const hasContent = values.quantity.trim() !== "";

  // ---- edits ----
  function edit<K extends FieldName>(name: K, value: TicketValues[K]) {
    form.setValue(name, value as PathValue<TicketValues, K>, { shouldDirty: true });
    setTouched((t) => ({ ...t, [name]: true }));
    setActionError(null);
    // SAFETY.md S-6: any ticket edit invalidates the preview (Rust does too).
    expirePreview();
  }

  function chooseInstrument(inst: InstrumentCore) {
    queryClient.setQueryData(instrumentKey(inst.id), inst);
    form.setValue("instrumentId", inst.id, { shouldDirty: true });
    edit("symbol", inst.symbol);
  }

  /** Bid → Sell at the bid; Ask → Buy at the ask (hit the bid / lift the offer). */
  function takeQuote(side: Side, price: string) {
    if (!usesLimitPrice(values.orderType)) edit("orderType", "LIMIT");
    edit("side", side);
    edit("limitPrice", price);
  }

  function resetAfterAdd() {
    // The kept type/TIF are the user's; settings that load later must not override them.
    defaultsApplied.current = true;
    form.reset(
      emptyTicket({
        symbol: values.symbol,
        instrumentId: values.instrumentId,
        side: values.side,
        orderType: values.orderType,
        timeInForce: values.timeInForce,
        strategy: values.strategy,
        dmaDestination: values.dmaDestination,
        extendedHours: values.extendedHours,
        trailingOffsetType: values.trailingOffsetType,
      }),
    );
    setTouched({});
    setShowAll(false);
  }

  /** zod first (instant), then a fresh `validate_order` (authoritative). */
  async function validateTicket(): Promise<BatchItem | null> {
    setShowAll(true);
    const zodOk = await new Promise<boolean>((resolve) => {
      void form.handleSubmit(
        () => resolve(true),
        () => resolve(false),
      )();
    });
    if (!zodOk) return null;
    const current = toDraft(form.getValues());
    let result: ValidationResult;
    try {
      result = await validateOrder(current);
    } catch (e) {
      setActionError(toAppError(e));
      return null;
    }
    setRust({ key: draftKey(current), result });
    if (!result.ok || shortBlocked(result.short)) return null;
    return { draft: current, planned: result.planned };
  }

  async function onAdd() {
    if (busy || blocked) return;
    setActionError(null);
    setBusy("add");
    try {
      const item = await validateTicket();
      if (!item) return;
      if (!addToBatch(item)) {
        setActionError({ kind: "validation", message: BATCH_FULL });
        return;
      }
      resetAfterAdd();
    } finally {
      setBusy(null);
    }
  }

  async function onPreview() {
    if (busy || blocked) return;
    setActionError(null);
    setBusy("preview");
    try {
      let items = useTicketStore.getState().batch;
      if (hasContent) {
        const item = await validateTicket();
        if (!item) return;
        if (!addToBatch(item)) {
          setActionError({ kind: "validation", message: BATCH_FULL });
          return;
        }
        resetAfterAdd();
        items = useTicketStore.getState().batch;
      }
      if (items.length === 0) return;
      const result = await previewBatch(items.map((i) => i.draft));
      // The batch may have changed while Rust was previewing: then this preview no
      // longer matches what's on screen and is discarded (stays expired).
      setPreviewFor(items, result);
    } catch (e) {
      const err = toAppError(e);
      // Field errors keyed "<draftId>.<field>" go next to their batch rows (BatchPreview).
      setDraftErrors(err.kind === "validation" ? err.details : undefined);
      setActionError(err);
    } finally {
      setBusy(null);
    }
  }

  function onKeyDown(e: KeyboardEvent<HTMLFormElement>) {
    // UI_SPEC §8: ⌘Enter / Ctrl+Enter previews. Nothing submits from the keyboard.
    if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      void onPreview();
    }
  }

  const previewDisabled = busy !== null || blocked || (batch.length === 0 && !hasContent);
  const addDisabled = busy !== null || blocked || batchCount >= MAX_BATCH;

  const estimate = estimateOrder({
    side: values.side,
    quantity: values.quantity,
    orderType: values.orderType,
    limitPrice: values.limitPrice,
    snapshot,
    isOption,
    buyingPower: balances.data?.buying_power ?? null,
  });

  const quote = snapshot?.last_quote;
  const strategyCtx = {
    orderType: values.orderType,
    timeInForce: values.timeInForce,
    extendedHours: values.extendedHours,
    instrument,
  };
  const extReason = extendedHoursDisabledReason(values.strategy);

  return (
    <Card
      title="Order ticket"
      className="w-[400px] shrink-0"
      actions={
        <span className="font-num text-[12px] text-muted tabular-nums" data-testid="batch-count">
          Batch: {batchCount} of {MAX_BATCH}
        </span>
      }
    >
      <form
        aria-label="Order ticket"
        noValidate
        onSubmit={(e) => e.preventDefault()}
        onKeyDown={onKeyDown}
        className="flex flex-col gap-4"
      >
        {/* 1. Symbol + quote strip */}
        <div className="flex flex-col gap-1.5">
          <span aria-hidden="true" className="text-[12px] font-semibold text-muted">
            Symbol
          </span>
          <SearchBox
            label="Symbol"
            placeholder="Search symbol"
            globalShortcut={false}
            className="w-full"
            onSelect={chooseInstrument}
          />
          {values.symbol !== "" && (
            <div className="flex items-baseline gap-2 text-[13px]">
              <span
                data-testid="ticket-symbol"
                className="font-num font-semibold whitespace-pre text-text tabular-nums"
              >
                {values.symbol}
              </span>
              {instrument?.name && <span className="truncate text-text-2">{instrument.name}</span>}
            </div>
          )}
          {shown("symbol") && (
            <p className="text-[12px] font-medium text-loss-text">{shown("symbol")}</p>
          )}
          {instrumentId !== "" && (
            <div
              className="flex flex-wrap items-center gap-x-4 gap-y-1 text-[12px] text-muted"
              data-testid="quote-strip"
            >
              <QuoteSide
                label="Bid"
                price={quote?.bid}
                size={quote?.bid_size}
                actionLabel="Sell at bid"
                onTake={(p) => takeQuote("SELL", p)}
              />
              <QuoteSide
                label="Ask"
                price={quote?.ask}
                size={quote?.ask_size}
                actionLabel="Buy at ask"
                onTake={(p) => takeQuote("BUY", p)}
              />
              {updatedAt && (
                <LastUpdated
                  at={updatedAt}
                  intervalMs={intervalFor("quotes", null)}
                  label="ClearStreet"
                />
              )}
            </div>
          )}
        </div>

        {/* 2. Side */}
        <div className="flex flex-col gap-1.5">
          <span aria-hidden="true" className="text-[12px] font-semibold text-muted">
            Side
          </span>
          <Segmented<Side>
            ariaLabel="Side"
            size="md"
            value={values.side}
            onChange={(v) => edit("side", v)}
            className="w-full [&>button]:flex-1"
            options={[
              { value: "BUY", label: "Buy", tone: "gain" },
              { value: "SELL", label: "Sell", tone: "loss" },
            ]}
          />
        </div>

        {/* 3. Quantity */}
        <Field
          label="Quantity"
          id={fid("quantity")}
          error={shown("quantity")}
          hint={isOption ? "Whole contracts." : undefined}
        >
          <NumberInput
            value={values.quantity}
            onChange={(v) => edit("quantity", v)}
            maxDecimals={isOption ? 0 : undefined}
          />
        </Field>

        {/* 4. Order type */}
        <Field label="Order type" id={fid("orderType")} error={shown("orderType")}>
          <Select
            value={values.orderType}
            options={orderTypeOptions(values.strategy)}
            onChange={(e) => {
              const t = pickEnabled(ORDER_TYPES, orderTypeOptions(values.strategy), e.target.value);
              if (t) edit("orderType", t);
            }}
          />
        </Field>

        {/* 5. Conditional price fields */}
        {usesLimitPrice(values.orderType) && (
          <Field label="Limit price" id={fid("limitPrice")} error={shown("limitPrice")}>
            <NumberInput value={values.limitPrice} onChange={(v) => edit("limitPrice", v)} />
          </Field>
        )}
        {usesStopPrice(values.orderType) && (
          <Field label="Stop price" id={fid("stopPrice")} error={shown("stopPrice")}>
            <NumberInput value={values.stopPrice} onChange={(v) => edit("stopPrice", v)} />
          </Field>
        )}
        {usesTrailing(values.orderType) && (
          <div className="flex items-end gap-2">
            <Field
              label="Trailing offset"
              id={fid("trailingOffset")}
              error={shown("trailingOffset")}
              className="flex-1"
            >
              <NumberInput
                value={values.trailingOffset}
                onChange={(v) => edit("trailingOffset", v)}
              />
            </Field>
            <Segmented<TrailingOffsetType>
              ariaLabel="Trailing offset type"
              size="md"
              value={values.trailingOffsetType}
              onChange={(v) => edit("trailingOffsetType", v)}
              className={shown("trailingOffset") ? "mb-6" : undefined}
              options={[
                { value: "PRICE", label: "PRICE" },
                { value: "BPS", label: "BPS" },
              ]}
            />
          </div>
        )}
        {usesLimitOffset(values.orderType) && (
          <Field label="Limit offset" id={fid("limitOffset")} error={shown("limitOffset")}>
            <NumberInput
              value={values.limitOffset}
              onChange={(v) => edit("limitOffset", v)}
              allowNegative
            />
          </Field>
        )}

        {/* 6. Time in force */}
        <Field label="Time in force" id={fid("timeInForce")} error={shown("timeInForce")}>
          <Select
            value={values.timeInForce}
            options={tifOptions(values.strategy)}
            onChange={(e) => {
              const t = pickEnabled(TIFS, tifOptions(values.strategy), e.target.value);
              if (t) edit("timeInForce", t);
            }}
          />
        </Field>
        {values.timeInForce === "GOOD_TILL_DATE" && (
          <Field
            label="Good till"
            id={fid("expiresAt")}
            error={shown("expiresAt")}
            hint="Your local time; sent to ClearStreet in UTC."
          >
            <TextInput
              type="datetime-local"
              value={isoToLocalDateTime(values.expiresAt)}
              onChange={(e) => edit("expiresAt", localDateTimeToIso(e.target.value))}
            />
          </Field>
        )}

        {/* 7. Strategy */}
        <Field label="Strategy" id={fid("strategy")} error={shown("strategy")}>
          <Select
            value={values.strategy}
            options={strategyOptions(strategyCtx)}
            onChange={(e) => {
              const v = pickEnabled(STRATEGIES, strategyOptions(strategyCtx), e.target.value);
              if (v) edit("strategy", v);
            }}
          />
        </Field>
        {values.strategy === "DMA" && (
          <Field label="Destination" id={fid("dmaDestination")} error={shown("dmaDestination")}>
            <TextInput
              required
              autoComplete="off"
              spellCheck={false}
              value={values.dmaDestination}
              onChange={(e) => edit("dmaDestination", e.target.value)}
              className="font-num"
            />
          </Field>
        )}
        {isVwapTwap(values.strategy) && (
          <div className="flex gap-2">
            <Field label="Start time (optional)" id={fid("strategyStartAt")} className="flex-1">
              <TextInput
                type="time"
                value={isoToLocalTime(values.strategyStartAt)}
                onChange={(e) => edit("strategyStartAt", localTimeToIso(e.target.value))}
              />
            </Field>
            <Field label="End time (optional)" id={fid("strategyEndAt")} className="flex-1">
              <TextInput
                type="time"
                value={isoToLocalTime(values.strategyEndAt)}
                onChange={(e) => edit("strategyEndAt", localTimeToIso(e.target.value))}
              />
            </Field>
          </div>
        )}

        {/* 8. Extended hours */}
        <div className="flex flex-col gap-1">
          <Checkbox
            label="Extended hours"
            checked={values.extendedHours}
            // Stays enabled while checked so it can always be turned off.
            disabled={extReason !== null && !values.extendedHours}
            title={extReason ?? undefined}
            onChange={(e) => edit("extendedHours", e.target.checked)}
          />
          {shown("extendedHours") && (
            <p className="text-[12px] font-medium text-loss-text">{shown("extendedHours")}</p>
          )}
        </div>

        {/* 9. Short callout (from Rust only) */}
        <ShortCallout short={short} symbol={values.symbol} />

        {/* 10. Estimate */}
        <div className="flex flex-col gap-2 rounded-md border border-line-soft bg-bg p-3">
          <dl className="flex flex-col gap-1 text-[13px]">
            <div className="flex justify-between gap-3">
              <dt className="text-muted">{estimate.label}</dt>
              <dd data-testid="estimate-amount">
                {estimate.amount ? <Money value={estimate.amount} /> : <span>—</span>}
              </dd>
            </div>
            <div className="flex justify-between gap-3">
              <dt className="text-muted">Buying power after</dt>
              <dd data-testid="estimate-bp">
                {estimate.buyingPowerAfter ? (
                  <Money value={estimate.buyingPowerAfter} />
                ) : (
                  <span>—</span>
                )}
              </dd>
            </div>
          </dl>
          <p className="text-[12px] text-muted">{estimate.note}</p>
        </div>

        {otherErrors.length > 0 && (
          <ul className="flex flex-col gap-1 text-[12px] font-medium text-loss-text">
            {otherErrors.map(([k, msg]) => (
              <li key={k}>{msg}</li>
            ))}
          </ul>
        )}

        {actionError && (
          <Callout tone={errorTone(actionError)} role="alert">
            <span>{actionError.message}</span>
            {actionError.requestId && (
              <span className="text-[12px]">
                Request ID: <span className="font-num select-all">{actionError.requestId}</span>
              </span>
            )}
          </Callout>
        )}

        {/* 11. Buttons */}
        <div className="flex flex-col gap-2">
          <div className="flex gap-2">
            <Button
              variant="secondary"
              size="lg"
              className="flex-1"
              disabled={addDisabled}
              title={batchCount >= MAX_BATCH ? BATCH_FULL : undefined}
              onClick={() => void onAdd()}
            >
              Add to batch
            </Button>
            <Button
              variant="primary"
              size="lg"
              className="flex-1"
              disabled={previewDisabled}
              aria-keyshortcuts="Meta+Enter Control+Enter"
              onClick={() => void onPreview()}
            >
              Preview batch
            </Button>
          </div>
          <p className="text-[12px] text-muted">{PREVIEW_NOTE}</p>
        </div>
      </form>
    </Card>
  );
}

function QuoteSide({
  label,
  price,
  size,
  actionLabel,
  onTake,
}: {
  label: "Bid" | "Ask";
  price: string | null | undefined;
  size: number | null | undefined;
  actionLabel: string;
  onTake: (price: string) => void;
}) {
  const sizeText = size === null || size === undefined ? "—" : fmtQty(String(size));
  if (!price) {
    return (
      <span>
        {label} <span className="font-num tabular-nums">— × {sizeText}</span>
      </span>
    );
  }
  return (
    <button
      type="button"
      aria-label={`${actionLabel} ${price}`}
      onClick={() => onTake(price)}
      className="rounded-sm px-1 text-left hover:bg-s2 hover:text-text"
    >
      {label}{" "}
      <span className="font-num text-text tabular-nums">
        <Price value={price} /> × {sizeText}
      </span>
    </button>
  );
}
