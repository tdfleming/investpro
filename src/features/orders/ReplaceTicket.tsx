// Order ticket in "Replace order" mode (docs/UI_SPEC.md §5.4 "Replace", §6.3; IPC.md
// `preview_replace` / `submit_replace`).
//
// Only quantity, limit, stop and trailing fields are editable. "Preview replace" sends
// nothing: Rust reads the order, validates the changes against its type and returns a
// one-time token with the Before/After lines. "Replace order…" only hands Rust that token;
// Rust checks live trading, raises the native "Replace this order?" dialog and sends one
// replace (never retried). Values stay strings (CLAUDE.md rule 3).

import { useEffect, useId, useRef, useState } from "react";
import { Badge, Button, Callout, Card, Field, NumberInput, Segmented } from "../../components";
import { announce } from "../../lib/announce";
import { fmtClientId } from "../../lib/format";
import { previewReplace, submitReplace } from "../../lib/ipc";
import {
  toAppError,
  type AppError,
  type Order,
  type OrderType,
  type ReplaceChanges,
  type ReplacePreview,
  type TrailingOffsetType,
} from "../../lib/types";
import { LIVE_OFF_TOOLTIP, PREVIEW_EXPIRED, msUntilExpiry, useLiveTrading } from "./BatchPreview";
import { OrderText } from "./OpenOrdersTable";
import { usesLimitOffset, usesLimitPrice, usesStopPrice, usesTrailing } from "./ticketOptions";
import { useOpenOrders, useSelectedAccountId } from "./useOrderData";
import { useTicketStore } from "./useTicketStore";

export const REPLACE_NOTE = "Preview never sends. Replacing opens a system confirmation dialog.";
export const NO_LONGER_OPEN = "This order is no longer open. Nothing can be replaced.";

type Values = {
  quantity: string;
  limitPrice: string;
  stopPrice: string;
  trailingOffset: string;
  trailingOffsetType: TrailingOffsetType;
  limitOffset: string;
};

/** The order's current values, with any Omni-suggested changes (SAFETY.md §6) on top. */
export function initialValues(o: Order, suggested?: ReplaceChanges | null): Values {
  const s = suggested ?? {};
  const offsetType = s.trailingOffsetType ?? o.trailing_offset_type;
  return {
    quantity: s.quantity ?? o.quantity,
    limitPrice: s.limitPrice ?? o.limit_price ?? "",
    stopPrice: s.stopPrice ?? o.stop_price ?? "",
    trailingOffset: s.trailingOffset ?? o.trailing_offset ?? "",
    trailingOffsetType: offsetType === "BPS" ? "BPS" : "PRICE",
    limitOffset: s.limitOffset ?? o.limit_offset ?? "",
  };
}

function orderType(o: Order): OrderType | null {
  return o.order_type === "OTHER" ? null : o.order_type;
}

/** Only the fields this order type uses; empty strings are left out. Rust drops unchanged ones. */
export function replaceChanges(o: Order, v: Values): ReplaceChanges {
  const t = orderType(o);
  const c: ReplaceChanges = {};
  const put = (key: Exclude<keyof ReplaceChanges, "trailingOffsetType">, value: string) => {
    if (value.trim() !== "") c[key] = value.trim();
  };
  put("quantity", v.quantity);
  if (t && usesLimitPrice(t)) put("limitPrice", v.limitPrice);
  if (t && usesStopPrice(t)) put("stopPrice", v.stopPrice);
  if (t && usesTrailing(t)) {
    put("trailingOffset", v.trailingOffset);
    c.trailingOffsetType = v.trailingOffsetType;
  }
  if (t && usesLimitOffset(t)) put("limitOffset", v.limitOffset);
  return c;
}

/** Errors after which the token is still worth keeping (nothing can have been sent). */
const NOTHING_SENT = ["cancelled_by_user", "blocked", "validation", "not_connected"];

export type ReplaceTicketProps = {
  order: Order;
  /** Omni's suggested values (PREFILL_ORDER MODIFY). They only pre-fill the form. */
  suggested?: ReplaceChanges | null;
};

/** Mount with a `key` that changes per target so another target starts from its own values. */
export function ReplaceTicket({ order, suggested }: ReplaceTicketProps) {
  const uid = useId();
  const fid = (name: string) => `${uid}-${name}`;
  const closeReplace = useTicketStore((s) => s.closeReplace);
  const liveOn = useLiveTrading();
  const accountId = useSelectedAccountId();
  const open = useOpenOrders(accountId);
  const stillOpen = open.data === undefined || open.data.some((o) => o.id === order.id);

  const [values, setValues] = useState<Values>(() => initialValues(order, suggested));
  const [fieldErrors, setFieldErrors] = useState<Record<string, string>>({});
  const [preview, setPreview] = useState<ReplacePreview | null>(null);
  const [expired, setExpired] = useState(false);
  const [error, setError] = useState<AppError | null>(null);
  const [busy, setBusy] = useState<"preview" | "submit" | null>(null);
  const busyRef = useRef(false);

  const t = orderType(order);

  // P7-05 (UI_SPEC §9): keyboard users land in the form they opened, and focus goes back to
  // the row's Replace button on close when it is still on screen. The opener is read during
  // the first render, before this panel takes focus.
  const [opener] = useState(() =>
    document.activeElement instanceof HTMLElement ? document.activeElement : null,
  );
  const quantityId = fid("quantity");
  useEffect(() => {
    document.getElementById(quantityId)?.focus();
    return () => {
      if (opener?.isConnected) opener.focus();
    };
  }, [quantityId, opener]);

  // 60 s token expiry (or Rust's expiresAt if sooner).
  const token = preview?.token;
  const expiresAt = preview?.expiresAt;
  useEffect(() => {
    if (token === undefined || expiresAt === undefined || expired) return;
    const timer = setTimeout(() => setExpired(true), msUntilExpiry(expiresAt));
    return () => clearTimeout(timer);
  }, [token, expiresAt, expired]);

  function edit<K extends keyof Values>(key: K, value: Values[K]) {
    setValues((v) => ({ ...v, [key]: value }));
    setFieldErrors((e) => {
      const next = { ...e };
      delete next[key];
      delete next.changes;
      return next;
    });
    setError(null);
    // Any edit makes the previewed replace stale.
    setPreview(null);
  }

  async function onPreview() {
    if (busyRef.current || !stillOpen) return;
    busyRef.current = true;
    setBusy("preview");
    setError(null);
    setFieldErrors({});
    try {
      const result = await previewReplace(order.id, replaceChanges(order, values));
      setPreview(result);
      setExpired(false);
    } catch (e) {
      const err = toAppError(e);
      setPreview(null);
      if (err.kind === "validation" && err.details) setFieldErrors(err.details);
      setError(err);
    } finally {
      busyRef.current = false;
      setBusy(null);
    }
  }

  async function onSubmit() {
    if (!preview || expired || !liveOn || busyRef.current) return;
    busyRef.current = true;
    setBusy("submit");
    setError(null);
    try {
      const result = await submitReplace(preview.token);
      announce(`Replace sent: ${preview.after}. Status ${result.status.replace(/_/g, " ")}.`);
      closeReplace();
    } catch (e) {
      const err = toAppError(e);
      if (err.kind === "cancelled_by_user") return; // token stays valid until it expires
      if (NOTHING_SENT.includes(err.kind)) {
        setExpired(true);
      } else {
        // Sent (or maybe sent): the token is used up; never leave it one click away.
        setPreview(null);
      }
      setError(err);
    } finally {
      busyRef.current = false;
      setBusy(null);
    }
  }

  const submitReason = !preview
    ? undefined
    : !liveOn
      ? LIVE_OFF_TOOLTIP
      : expired
        ? PREVIEW_EXPIRED
        : undefined;
  const isOption = order.instrument_type === "OPTION";
  const shown = (k: string) => fieldErrors[k];

  return (
    <Card
      title="Replace order"
      className="w-[400px] shrink-0"
      actions={
        <Button
          variant="ghost"
          size="sm"
          aria-label="Close replace and return to the order ticket"
          onClick={closeReplace}
        >
          Close
        </Button>
      }
    >
      <form
        aria-label="Replace order"
        noValidate
        onSubmit={(e) => e.preventDefault()}
        className="flex flex-col gap-4"
      >
        <div className="flex flex-col gap-1">
          {suggested && (
            <Badge tone="info" className="self-start">
              From Omni
            </Badge>
          )}
          <OrderText order={order} />
          <span
            className="font-num text-[12px] text-muted tabular-nums"
            title={order.client_order_id}
          >
            {fmtClientId(order.client_order_id)}
          </span>
        </div>

        {!stillOpen && (
          <Callout tone="loss" role="alert">
            {NO_LONGER_OPEN}
          </Callout>
        )}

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
        {t && usesLimitPrice(t) && (
          <Field label="Limit price" id={fid("limitPrice")} error={shown("limitPrice")}>
            <NumberInput value={values.limitPrice} onChange={(v) => edit("limitPrice", v)} />
          </Field>
        )}
        {t && usesStopPrice(t) && (
          <Field label="Stop price" id={fid("stopPrice")} error={shown("stopPrice")}>
            <NumberInput value={values.stopPrice} onChange={(v) => edit("stopPrice", v)} />
          </Field>
        )}
        {t && usesTrailing(t) && (
          <div className="flex items-end gap-2">
            <Field
              label="Trailing offset"
              id={fid("trailingOffset")}
              error={shown("trailingOffset") ?? shown("trailingOffsetType")}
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
              options={[
                { value: "PRICE", label: "PRICE" },
                { value: "BPS", label: "BPS" },
              ]}
            />
          </div>
        )}
        {t && usesLimitOffset(t) && (
          <Field label="Limit offset" id={fid("limitOffset")} error={shown("limitOffset")}>
            <NumberInput
              value={values.limitOffset}
              onChange={(v) => edit("limitOffset", v)}
              allowNegative
            />
          </Field>
        )}

        {error && (
          <Callout tone={error.kind === "outcome_unknown" ? "live" : "loss"} role="alert">
            <div className="flex flex-col gap-1">
              <span>{error.message}</span>
              {error.requestId && (
                <span className="text-[12px]">
                  Request ID: <span className="font-num select-all">{error.requestId}</span>
                </span>
              )}
            </div>
          </Callout>
        )}

        {preview && (
          <div
            className="flex flex-col gap-1 rounded-md border border-line bg-s2 p-3"
            data-testid="replace-preview"
          >
            <span className="text-[12px] font-semibold text-muted">Before</span>
            <span className="font-num text-[13px] whitespace-pre text-text-2 tabular-nums">
              {preview.before}
            </span>
            <span className="mt-1 text-[12px] font-semibold text-muted">After</span>
            <span className="font-num text-[13px] whitespace-pre text-text tabular-nums">
              {preview.after}
            </span>
          </div>
        )}
        {submitReason && (
          <p
            role="status"
            className={expired ? "text-[13px] font-medium text-live" : "text-[12px] text-muted"}
          >
            {submitReason}
          </p>
        )}

        <div className="flex flex-col gap-2">
          {preview ? (
            <Button
              variant="primary"
              size="lg"
              disabled={expired || !liveOn || busy !== null || !stillOpen}
              title={submitReason}
              onClick={() => void onSubmit()}
            >
              Replace order…
            </Button>
          ) : (
            <Button
              variant="primary"
              size="lg"
              disabled={busy !== null || !stillOpen}
              onClick={() => void onPreview()}
            >
              Preview replace
            </Button>
          )}
          {preview && (
            <Button variant="secondary" disabled={busy !== null} onClick={() => void onPreview()}>
              Preview again
            </Button>
          )}
          <p className="text-[12px] text-muted">{REPLACE_NOTE}</p>
        </div>
      </form>
    </Card>
  );
}
