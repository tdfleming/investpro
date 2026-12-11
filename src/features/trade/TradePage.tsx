// Guided trade (`/trade`, `/trade/:instrumentId`; UI_SPEC §10.6, task N3-05): a six-step
// stepper for one buy or sell, practice or real money. Steps 1–5 only read: the plan comes
// from `guided_plan_order` (Rust converts dollars to shares, computes the protected limit,
// the blocks and the facts; it sends and previews nothing). Step 6 (`ReviewStep`) is the
// only place that previews and sends, through the gated commands. Rust re-checks every rule
// at preview and submit, so nothing here is the safety gate.
import { zodResolver } from "@hookform/resolvers/zod";
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type ReactNode, type RefObject } from "react";
import { useForm, useWatch, type UseFormReturn } from "react-hook-form";
import { useLocation, useParams, useSearchParams } from "react-router-dom";
import {
  Button,
  Callout,
  Field,
  NumberInput,
  PracticeBadge,
  Segmented,
  Skeleton,
  Term,
} from "../../components";
import { cx } from "../../components/cx";
import { getInstrument } from "../../lib/ipc";
import {
  toAppError,
  type GuidedOrderPlan,
  type Instrument,
  type Money,
  type Side,
} from "../../lib/types";
import { instrumentKey } from "../market/InstrumentPage";
import { SearchBox } from "../market/SearchBox";
import { isOtcVenue, looksLikeOsi } from "../orders/schema";
import { RealMoneyChip } from "../shell/ModeChips";
import { useModeStore } from "../shell/modeStore";
import { displayName } from "../today/copy";
import { usePlanCurrent } from "../today/queries";
import { BUY_REASONS, REASON_LABEL, SELL_REASONS, STEP_NAMES, stepLabel, TRADE_COPY } from "./copy";
import { FactList } from "./FactList";
import { Gauge } from "./Gauge";
import {
  guidedPlanKeyRoot,
  useBuyReasons,
  useGuidedPlan,
  useOwnedHoldings,
  useRegularHours,
  type PlanState,
} from "./queries";
import { ReviewStep } from "./ReviewStep";
import {
  buildPlanRequest,
  emptyTradeForm,
  isProtectedDefault,
  STEP_FIELDS,
  tradeFormSchema,
  type TradeFormValues,
  type TradeInstrument,
} from "./tradeSchema";

/** Rust's defaults without an accepted plan (D-N5; IPC.md `plan_template`). */
const DEFAULT_LIMIT_PCT = "10";
const DEFAULT_CEILING_PCT = "35";

/** "Not available in Guided mode" for options, OTC stocks and anything not a stock/fund. */
export function guidedUnavailable(inst: Instrument): string | null {
  const type = inst.instrument_type;
  if (type === "OPTION" || looksLikeOsi(inst.symbol) || isOtcVenue(inst.venue)) {
    return TRADE_COPY.notAvailable;
  }
  if (type !== undefined && type !== null && type !== "COMMON_STOCK") {
    return TRADE_COPY.notAvailable;
  }
  return null;
}

function toTradeInstrument(inst: Instrument): TradeInstrument {
  return { id: inst.id, symbol: inst.symbol, name: inst.name?.trim() ?? "" };
}

export function TradePage() {
  const location = useLocation();
  const { instrumentId } = useParams<{ instrumentId: string }>();
  const [search] = useSearchParams();
  const side: Side = search.get("side")?.toLowerCase() === "sell" ? "SELL" : "BUY";
  // A new route (Buy/Sell from another instrument) starts a fresh trade.
  return (
    <TradeFlow
      key={location.pathname + location.search}
      routeInstrumentId={instrumentId}
      initialSide={side}
    />
  );
}

function TradeFlow({
  routeInstrumentId,
  initialSide,
}: {
  routeInstrumentId: string | undefined;
  initialSide: Side;
}) {
  const money = useModeStore((s) => s.state?.money);
  const practice = money === "practice";
  const queryClient = useQueryClient();
  const form = useForm<TradeFormValues, unknown, TradeFormValues>({
    defaultValues: emptyTradeForm(initialSide),
    resolver: zodResolver(tradeFormSchema),
  });
  const values = useWatch({ control: form.control }) as TradeFormValues;
  const [step, setStep] = useState(1);
  const [finished, setFinished] = useState(false);
  // Frozen when entering step 6: what is previewed and sent can't change underneath (and
  // the results stay even after a sell removes the holding from the list).
  const [review, setReview] = useState<{
    plan: GuidedOrderPlan;
    name: string;
    instrumentId: string;
    money: Money;
  } | null>(null);
  // undefined = nothing picked yet (use the route's instrument); null = cleared.
  const [picked, setPicked] = useState<TradeInstrument | null | undefined>(undefined);
  const headingRef = useRef<HTMLHeadingElement>(null);
  const firstRender = useRef(true);

  const routeInst = useQuery({
    queryKey: instrumentKey(routeInstrumentId ?? ""),
    queryFn: () => getInstrument(routeInstrumentId ?? ""),
    enabled: routeInstrumentId !== undefined && picked === undefined,
  });
  const routeUnavailable =
    picked === undefined && routeInst.data ? guidedUnavailable(routeInst.data) : null;
  const chosen: TradeInstrument | null =
    picked !== undefined
      ? picked
      : routeInst.data && !routeUnavailable
        ? toTradeInstrument(routeInst.data)
        : null;

  const owned = useOwnedHoldings(values.side === "SELL");
  // A sell is only of something owned (UI_SPEC §10.6 step 1).
  const inst =
    values.side === "SELL" ? (owned.items?.find((h) => h.id === chosen?.id) ?? null) : chosen;
  const name = inst ? displayName(inst.name, inst.symbol) : "";

  const request = step >= 3 && !finished ? buildPlanRequest(inst, values) : null;
  const planState = useGuidedPlan(request);
  const plan = planState.plan;

  // Move focus to the new step's heading (keyboard and screen-reader users).
  useEffect(() => {
    if (firstRender.current) {
      firstRender.current = false;
      return;
    }
    headingRef.current?.focus();
  }, [step]);

  const planReady = plan !== undefined && plan.blocks.length === 0;
  const nextDisabled =
    (step === 1 && inst === null) || ((step === 3 || step === 4 || step === 5) && !planReady);

  async function next() {
    if (nextDisabled) return;
    const fields = STEP_FIELDS[step];
    if (fields && !(await form.trigger(fields))) return;
    if (step === 5) {
      if (!plan || !inst || !money) return;
      setReview({ plan, name, instrumentId: inst.id, money });
    }
    setStep((s) => Math.min(6, s + 1));
  }

  function back() {
    if (step === 6) {
      // The preview is gone; re-plan from fresh reads before the next preview.
      setReview(null);
      void queryClient.invalidateQueries({ queryKey: guidedPlanKeyRoot });
    }
    setStep((s) => Math.max(1, s - 1));
  }

  function setSide(side: Side) {
    form.setValue("side", side);
    // The reason lists differ by side; "Everything I own" is sell only.
    form.setValue("reason", "");
    if (side === "BUY" && form.getValues("unit") === "all") form.setValue("unit", "dollars");
  }

  return (
    <section aria-labelledby="trade-title" className="flex max-w-3xl flex-col gap-6">
      <header className="flex items-center gap-3">
        <h1 id="trade-title" className="text-[22px] font-bold text-text">
          {TRADE_COPY.title}
        </h1>
        {practice ? <PracticeBadge /> : <RealMoneyChip />}
      </header>

      <nav aria-label={TRADE_COPY.stepsLabel}>
        <ol className="flex flex-wrap gap-x-4 gap-y-1 text-[12px]">
          {STEP_NAMES.map((n, i) => (
            <li
              key={n}
              aria-current={i + 1 === step ? "step" : undefined}
              className={cx(
                i + 1 === step
                  ? "font-semibold text-text"
                  : i + 1 < step
                    ? "text-text-2"
                    : "text-muted",
              )}
            >
              <span className="sr-only">{stepLabel(i + 1)}</span>
              <span aria-hidden="true">
                {i + 1}. {n}
              </span>
            </li>
          ))}
        </ol>
      </nav>

      <form
        noValidate
        aria-labelledby="trade-step-title"
        onSubmit={(e) => {
          e.preventDefault();
          void next();
        }}
        className="flex flex-col gap-5"
      >
        <p className="text-[12px] font-semibold tracking-[0.04em] text-muted uppercase">
          {stepLabel(step)}
        </p>

        {step === 1 && (
          <WhatStep
            headingRef={headingRef}
            side={values.side}
            onSide={setSide}
            chosen={chosen}
            routeUnavailable={routeUnavailable}
            routePending={
              routeInstrumentId !== undefined && picked === undefined && routeInst.isPending
            }
            onPick={setPicked}
            owned={owned}
            selectedOwnedId={inst?.id}
          />
        )}
        {step === 2 && inst && (
          <WhyStep headingRef={headingRef} form={form} name={name} instrumentId={inst.id} />
        )}
        {step === 3 && (
          <AmountStep headingRef={headingRef} form={form} name={name} planState={planState} />
        )}
        {step === 4 && <HowStep headingRef={headingRef} form={form} planState={planState} />}
        {step === 5 && <StepHeading headingRef={headingRef}>{TRADE_COPY.checkTitle}</StepHeading>}
        {step === 5 && plan && (
          <div className="flex flex-col gap-3">
            {plan.facts.length > 0 ? (
              <FactList facts={plan.facts} name={name} />
            ) : (
              <p className="text-[14px] text-text-2">{TRADE_COPY.noFacts}</p>
            )}
            <p className="text-[13px] text-muted">{TRADE_COPY.coachUnavailable}</p>
          </div>
        )}
        {step === 5 && <PlanProblems planState={planState} />}
        {step === 6 && <StepHeading headingRef={headingRef}>{STEP_NAMES[5]}</StepHeading>}
        {step === 6 && review && (
          <ReviewStep
            plan={review.plan}
            name={review.name}
            instrumentId={review.instrumentId}
            money={review.money}
            onFinished={() => setFinished(true)}
          />
        )}

        {!finished && (
          <div className="flex gap-3 border-t border-line-soft pt-4">
            {step > 1 && (
              <Button type="button" variant="secondary" onClick={back}>
                {TRADE_COPY.back}
              </Button>
            )}
            {step < 6 && (
              <Button type="submit" variant="primary" disabled={nextDisabled}>
                {TRADE_COPY.next}
              </Button>
            )}
          </div>
        )}
      </form>
    </section>
  );
}

function StepHeading({
  headingRef,
  children,
}: {
  headingRef: RefObject<HTMLHeadingElement | null>;
  children: ReactNode;
}) {
  return (
    <h2
      id="trade-step-title"
      ref={headingRef}
      tabIndex={-1}
      className="text-[18px] font-semibold text-text outline-none"
    >
      {children}
    </h2>
  );
}

// ---------------------------------------------------------------------------------------
// Step 1: What
// ---------------------------------------------------------------------------------------

function WhatStep({
  headingRef,
  side,
  onSide,
  chosen,
  routeUnavailable,
  routePending,
  onPick,
  owned,
  selectedOwnedId,
}: {
  headingRef: RefObject<HTMLHeadingElement | null>;
  side: Side;
  onSide: (side: Side) => void;
  chosen: TradeInstrument | null;
  routeUnavailable: string | null;
  routePending: boolean;
  onPick: (inst: TradeInstrument | null) => void;
  owned: ReturnType<typeof useOwnedHoldings>;
  selectedOwnedId: string | undefined;
}) {
  const base = useId();
  const changeRef = useRef<HTMLButtonElement>(null);
  const pickedFromSearch = useRef(false);
  // The search box goes away once something is chosen: keep keyboard focus nearby.
  useEffect(() => {
    if (chosen && pickedFromSearch.current) {
      pickedFromSearch.current = false;
      changeRef.current?.focus();
    }
  }, [chosen]);
  return (
    <>
      <StepHeading headingRef={headingRef}>{TRADE_COPY.whatTitle}</StepHeading>
      <Segmented<Side>
        ariaLabel={TRADE_COPY.sideLabel}
        size="md"
        value={side}
        onChange={onSide}
        options={[
          { value: "BUY", label: TRADE_COPY.buy, tone: "gain" },
          { value: "SELL", label: TRADE_COPY.sell, tone: "loss" },
        ]}
        className="self-start"
      />
      {side === "BUY" ? (
        routePending ? (
          <Skeleton w="60%" h={20} />
        ) : chosen ? (
          <div className="flex flex-wrap items-center gap-3">
            <p className="text-[15px] font-semibold text-text">
              {TRADE_COPY.chosen(displayName(chosen.name, chosen.symbol))}
            </p>
            <Button
              ref={changeRef}
              type="button"
              size="sm"
              variant="ghost"
              onClick={() => onPick(null)}
            >
              {TRADE_COPY.change}
            </Button>
          </div>
        ) : (
          <div className="flex flex-col gap-2">
            {routeUnavailable && <Callout tone="loss" title={routeUnavailable} />}
            <SearchBox
              label={TRADE_COPY.searchLabel}
              placeholder={TRADE_COPY.searchLabel}
              globalShortcut={false}
              className="w-full max-w-md"
              unavailable={guidedUnavailable}
              onSelect={(i) => {
                pickedFromSearch.current = true;
                onPick(toTradeInstrument(i));
              }}
            />
          </div>
        )
      ) : owned.items === undefined ? (
        owned.error ? (
          <Callout tone="loss" role="alert" title={toAppError(owned.error).message} />
        ) : (
          <Skeleton w="60%" h={20} />
        )
      ) : owned.items.length === 0 ? (
        <p className="text-[14px] text-text-2">{TRADE_COPY.nothingOwned}</p>
      ) : (
        <fieldset className="flex flex-col gap-2">
          <legend className="mb-1 text-[12px] font-semibold text-muted">
            {TRADE_COPY.ownedLegend}
          </legend>
          {owned.items.map((h) => {
            const id = `${base}-${h.id}`;
            return (
              <div key={h.id} className="flex items-center gap-2">
                <input
                  id={id}
                  type="radio"
                  name={`${base}-owned`}
                  checked={selectedOwnedId === h.id}
                  onChange={() => onPick({ id: h.id, symbol: h.symbol, name: h.name })}
                  className="h-4 w-4 accent-accent"
                />
                <label htmlFor={id} className="text-[14px] text-text-2">
                  {displayName(h.name, h.symbol)} ·{" "}
                  <span className="font-num tabular-nums">
                    {TRADE_COPY.sharesOwned(h.quantity)}
                  </span>
                </label>
              </div>
            );
          })}
        </fieldset>
      )}
    </>
  );
}

// ---------------------------------------------------------------------------------------
// Step 2: Why
// ---------------------------------------------------------------------------------------

type FormProps = {
  headingRef: RefObject<HTMLHeadingElement | null>;
  form: UseFormReturn<TradeFormValues, unknown, TradeFormValues>;
};

function WhyStep({
  headingRef,
  form,
  name,
  instrumentId,
}: FormProps & { name: string; instrumentId: string }) {
  const base = useId();
  const money = useModeStore((s) => s.state?.money);
  const side = useWatch({ control: form.control, name: "side" });
  const reason = useWatch({ control: form.control, name: "reason" });
  const errors = form.formState.errors;
  const boughtFor = useBuyReasons(side === "SELL" ? instrumentId : undefined, money);
  const options = side === "BUY" ? BUY_REASONS : SELL_REASONS;
  const reasonError = errors.reason?.message;
  const noteError = errors.reasonNote?.message;
  const { ref: reasonRef, ...reasonField } = form.register("reason");
  return (
    <>
      <fieldset
        aria-invalid={reasonError ? true : undefined}
        aria-describedby={reasonError ? `${base}-reason-error` : undefined}
        className="flex flex-col gap-2"
      >
        <legend className="mb-2">
          <StepHeading headingRef={headingRef}>
            {side === "BUY" ? TRADE_COPY.whyBuy(name) : TRADE_COPY.whySell}
          </StepHeading>
        </legend>
        {side === "SELL" && boughtFor.length > 0 && (
          <Callout tone="info">
            {TRADE_COPY.boughtBecause(boughtFor.map((r) => REASON_LABEL[r]).join("; "))}
          </Callout>
        )}
        {options.map((r) => {
          const id = `${base}-${r}`;
          return (
            <div key={r} className="flex items-center gap-2">
              <input
                id={id}
                type="radio"
                value={r}
                {...reasonField}
                ref={reasonRef}
                className="h-4 w-4 accent-accent"
              />
              <label htmlFor={id} className="text-[14px] text-text-2">
                {REASON_LABEL[r]}
              </label>
            </div>
          );
        })}
        {reasonError && (
          <p id={`${base}-reason-error`} className="text-[12px] font-medium text-loss-text">
            {reasonError}
          </p>
        )}
      </fieldset>
      {reason === "recommended" && side === "BUY" && (
        <Callout tone="info">{TRADE_COPY.recommendedTip}</Callout>
      )}
      {reason === "going_up_fast" && side === "BUY" && (
        <Callout tone="live">{TRADE_COPY.goingUpFastTip}</Callout>
      )}
      <Field label={TRADE_COPY.noteLabel} id={`${base}-note`} error={noteError}>
        <textarea
          rows={3}
          {...form.register("reasonNote")}
          className="w-full resize-y rounded-sm border border-line bg-bg px-3 py-2 text-[14px] leading-6 text-text hover:border-muted aria-[invalid=true]:border-loss"
        />
      </Field>
    </>
  );
}

// ---------------------------------------------------------------------------------------
// Step 3: How much
// ---------------------------------------------------------------------------------------

/** Blocks, plan errors and the "checking" line, shared by steps 3–5. */
function PlanProblems({ planState }: { planState: PlanState }) {
  const { plan, error, pending, shown } = planState;
  if (error) {
    const err = toAppError(error);
    const detail = err.details ? Object.values(err.details)[0] : undefined;
    return <Callout tone="loss" role="alert" title={detail ?? err.message} />;
  }
  if (plan && plan.blocks.length > 0) {
    return (
      <Callout tone="loss" role="alert" data-testid="plan-blocks">
        {plan.blocks.map((b) => (
          <span key={b.code} data-code={b.code}>
            {b.message}
          </span>
        ))}
      </Callout>
    );
  }
  if (pending && !shown) {
    return (
      <p role="status" className="text-[13px] text-muted">
        {TRADE_COPY.planning}
      </p>
    );
  }
  return null;
}

function AmountStep({
  headingRef,
  form,
  name,
  planState,
}: FormProps & { name: string; planState: PlanState }) {
  const base = useId();
  const side = useWatch({ control: form.control, name: "side" });
  const unit = useWatch({ control: form.control, name: "unit" });
  const amount = useWatch({ control: form.control, name: "amount" });
  const plans = usePlanCurrent();
  const limits = plans.data?.accepted?.limits;
  const limitPct = limits?.positionLimitPct ?? DEFAULT_LIMIT_PCT;
  const ceilingPct = limits?.hardCeilingPct ?? DEFAULT_CEILING_PCT;
  const shown = planState.shown;
  const units = [
    { value: "dollars" as const, label: TRADE_COPY.dollars },
    { value: "shares" as const, label: TRADE_COPY.shares },
    ...(side === "SELL" ? [{ value: "all" as const, label: TRADE_COPY.everything }] : []),
  ];
  return (
    <>
      <StepHeading headingRef={headingRef}>{TRADE_COPY.howMuchTitle}</StepHeading>
      <Segmented
        ariaLabel={TRADE_COPY.unitLabel}
        size="md"
        value={unit}
        onChange={(u) => {
          // Dollars and shares are different numbers: start the amount again.
          form.setValue("unit", u);
          form.setValue("amount", "");
          form.clearErrors("amount");
        }}
        options={units}
        className="self-start"
      />
      {unit === "all" ? (
        <p className="text-[14px] text-text-2">{TRADE_COPY.everythingNote}</p>
      ) : (
        <Field
          label={unit === "dollars" ? TRADE_COPY.dollarsField : TRADE_COPY.sharesField}
          id={`${base}-amount`}
          error={form.formState.errors.amount?.message}
          className="max-w-xs"
        >
          <NumberInput
            value={amount}
            maxDecimals={unit === "dollars" ? 2 : undefined}
            onChange={(v) => {
              form.setValue("amount", v);
              form.clearErrors("amount");
            }}
          />
        </Field>
      )}
      {shown && (
        <div
          className={cx(
            "flex flex-col gap-2 rounded-md border border-line bg-s1 p-4",
            planState.pending && "opacity-70",
          )}
          aria-busy={planState.pending}
          data-testid="plan-summary"
        >
          <p className="font-num text-[14px] text-text tabular-nums">
            {TRADE_COPY.aboutShares(shown.quantity, shown.price)}
          </p>
          {shown.weightAfterPct !== undefined && (
            <>
              <p className="text-[14px] text-text">
                {TRADE_COPY.weightLine(name, shown.weightAfterPct, limitPct)}
              </p>
              <Gauge weightPct={shown.weightAfterPct} limitPct={limitPct} ceilingPct={ceilingPct} />
            </>
          )}
          <p className="font-num text-[14px] text-text-2 tabular-nums">
            {TRADE_COPY.cashLeft(shown.cashAfter)}
          </p>
        </div>
      )}
      <PlanProblems planState={planState} />
    </>
  );
}

// ---------------------------------------------------------------------------------------
// Step 4: How
// ---------------------------------------------------------------------------------------

function HowStep({ headingRef, form, planState }: FormProps & { planState: PlanState }) {
  const base = useId();
  const regular = useRegularHours();
  const values = useWatch({ control: form.control }) as TradeFormValues;
  const [open, setOpen] = useState(!isProtectedDefault(values));
  const shown = planState.shown;
  const gtc = values.timeInForce === "GOOD_TILL_CANCEL";
  let text: ReactNode = TRADE_COPY.planning;
  if (shown) {
    if (isProtectedDefault(values)) {
      text =
        values.side === "BUY"
          ? TRADE_COPY.protectedBuy(shown.limitPrice)
          : TRADE_COPY.protectedSell(shown.limitPrice);
    } else if (values.orderType === "MARKET") {
      text = TRADE_COPY.customMarket(values.side, gtc);
    } else {
      text = TRADE_COPY.customLimit(values.side, shown.draft.limitPrice ?? shown.limitPrice, gtc);
    }
  }

  function resetToProtected() {
    form.setValue("orderType", "LIMIT");
    form.setValue("limitPrice", "");
    form.setValue("timeInForce", "DAY");
    setOpen(false);
  }

  return (
    <>
      <StepHeading headingRef={headingRef}>{TRADE_COPY.howTitle}</StepHeading>
      <div className="rounded-md border border-line bg-s1 p-4 text-[14px] leading-6 text-text">
        <p data-testid="how-text">{text}</p>
        <p className="mt-2 text-[12px] text-muted">
          <Term termId="limit-order" /> · <Term termId={values.side === "BUY" ? "ask" : "bid"} />
        </p>
      </div>
      <div>
        <Button
          type="button"
          size="sm"
          variant="ghost"
          aria-expanded={open}
          aria-controls={`${base}-how`}
          onClick={() => setOpen((o) => !o)}
        >
          {TRADE_COPY.changeHow}
        </Button>
      </div>
      {open && (
        <div className="flex flex-col gap-4" id={`${base}-how`}>
          <div className="flex flex-col gap-1.5">
            <span className="text-[12px] font-semibold text-muted">{TRADE_COPY.orderType}</span>
            <Segmented<"LIMIT" | "MARKET">
              ariaLabel={TRADE_COPY.orderType}
              size="md"
              value={values.orderType}
              onChange={(t) => form.setValue("orderType", t)}
              options={[
                { value: "LIMIT", label: TRADE_COPY.limit },
                {
                  value: "MARKET",
                  label: TRADE_COPY.market,
                  disabled: !regular,
                  title: regular ? undefined : TRADE_COPY.marketClosedTip,
                },
              ]}
              className="self-start"
            />
            {!regular && <p className="text-[12px] text-muted">{TRADE_COPY.marketClosedTip}</p>}
          </div>
          {values.orderType === "LIMIT" && (
            <Field
              label={TRADE_COPY.limitPrice}
              id={`${base}-limit`}
              hint={TRADE_COPY.limitPriceHint}
              className="max-w-xs"
            >
              <NumberInput
                value={values.limitPrice}
                maxDecimals={4}
                onChange={(v) => form.setValue("limitPrice", v)}
              />
            </Field>
          )}
          <div className="flex flex-col gap-1.5">
            <span className="text-[12px] font-semibold text-muted">{TRADE_COPY.goodFor}</span>
            <Segmented<"DAY" | "GOOD_TILL_CANCEL">
              ariaLabel={TRADE_COPY.goodFor}
              size="md"
              value={values.timeInForce}
              onChange={(t) => form.setValue("timeInForce", t)}
              options={[
                { value: "DAY", label: TRADE_COPY.today },
                { value: "GOOD_TILL_CANCEL", label: TRADE_COPY.untilCancelled },
              ]}
              className="self-start"
            />
          </div>
          <div>
            <Button type="button" size="sm" variant="ghost" onClick={resetToProtected}>
              {TRADE_COPY.hideHow}
            </Button>
          </div>
        </div>
      )}
      <PlanProblems planState={planState} />
    </>
  );
}
