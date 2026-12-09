// Financial statement rows (UI_SPEC §5.6 Research): which API line items to show, in
// what order, with what label and format. Values are decimal strings from Rust and are
// only formatted here, never converted to numbers (CLAUDE.md rule 3).
import { fmtCompact, fmtCompactMoney, fmtMoney, fmtPrice, fmtQty } from "../../lib/format";
import type { StatementKind, StatementPeriod } from "../../lib/types";

/** money: compact currency; perShare: price-style; shares: compact count. */
export type LineFormat = "money" | "perShare" | "shares";

export type LineDef = {
  key: string;
  label: string;
  format?: LineFormat;
  /** Subtotals and totals render semibold. */
  strong?: boolean;
};

const m = (key: string, label: string, strong = false): LineDef => ({ key, label, strong });

export const STATEMENT_LINES: Record<StatementKind, readonly LineDef[]> = {
  income: [
    m("revenue", "Revenue", true),
    m("cost_of_revenue", "Cost of revenue"),
    m("gross_profit", "Gross profit", true),
    m("research_and_development_expenses", "Research and development"),
    m("selling_general_and_administrative_expenses", "Selling, general and administrative"),
    m("general_and_administrative_expenses", "General and administrative"),
    m("selling_and_marketing_expenses", "Selling and marketing"),
    m("other_expenses", "Other expenses"),
    m("operating_expenses", "Operating expenses"),
    m("cost_and_expenses", "Costs and expenses"),
    m("operating_income", "Operating income", true),
    m("interest_income", "Interest income"),
    m("interest_expense", "Interest expense"),
    m("net_interest_income", "Net interest income"),
    m("non_operating_income_excluding_interest", "Non-operating income excl. interest"),
    m("total_other_income_expenses_net", "Total other income / expenses, net"),
    m("income_before_tax", "Income before tax", true),
    m("income_tax_expense", "Income tax expense"),
    m("net_income_from_continuing_operations", "Net income from continuing operations"),
    m("net_income_from_discontinued_operations", "Net income from discontinued operations"),
    m("other_adjustments_to_net_income", "Other adjustments to net income"),
    m("net_income_deductions", "Net income deductions"),
    m("net_income", "Net income", true),
    m("bottom_line_net_income", "Bottom-line net income"),
    m("ebit", "EBIT"),
    m("ebitda", "EBITDA"),
    m("depreciation_and_amortization", "Depreciation and amortization"),
    { key: "eps", label: "EPS", format: "perShare" },
    { key: "eps_diluted", label: "EPS (diluted)", format: "perShare" },
    { key: "weighted_average_shs_out", label: "Weighted avg. shares", format: "shares" },
    {
      key: "weighted_average_shs_out_dil",
      label: "Weighted avg. shares (diluted)",
      format: "shares",
    },
  ],
  balance: [
    m("cash_and_cash_equivalents", "Cash and cash equivalents"),
    m("short_term_investments", "Short-term investments"),
    m("cash_and_short_term_investments", "Cash and short-term investments"),
    m("net_receivables", "Net receivables"),
    m("accounts_receivables", "Accounts receivable"),
    m("other_receivables", "Other receivables"),
    m("inventory", "Inventory"),
    m("prepaids", "Prepaids"),
    m("other_current_assets", "Other current assets"),
    m("total_current_assets", "Total current assets", true),
    m("property_plant_and_equipment_net", "Property, plant and equipment, net"),
    m("goodwill", "Goodwill"),
    m("intangible_assets", "Intangible assets"),
    m("goodwill_and_intangible_assets", "Goodwill and intangible assets"),
    m("long_term_investments", "Long-term investments"),
    m("tax_assets", "Tax assets"),
    m("other_non_current_assets", "Other non-current assets"),
    m("total_non_current_assets", "Total non-current assets", true),
    m("other_assets", "Other assets"),
    m("total_assets", "Total assets", true),
    m("account_payables", "Accounts payable"),
    m("other_payables", "Other payables"),
    m("total_payables", "Total payables"),
    m("accrued_expenses", "Accrued expenses"),
    m("short_term_debt", "Short-term debt"),
    m("capital_lease_obligations_current", "Capital lease obligations, current"),
    m("tax_payables", "Tax payables"),
    m("deferred_revenue", "Deferred revenue"),
    m("other_current_liabilities", "Other current liabilities"),
    m("total_current_liabilities", "Total current liabilities", true),
    m("long_term_debt", "Long-term debt"),
    m("capital_lease_obligations", "Capital lease obligations"),
    m("deferred_revenue_non_current", "Deferred revenue, non-current"),
    m("deferred_tax_liabilities_non_current", "Deferred tax liabilities, non-current"),
    m("other_non_current_liabilities", "Other non-current liabilities"),
    m("total_non_current_liabilities", "Total non-current liabilities", true),
    m("other_liabilities", "Other liabilities"),
    m("total_liabilities", "Total liabilities", true),
    m("preferred_stock", "Preferred stock"),
    m("common_stock", "Common stock"),
    m("treasury_stock", "Treasury stock"),
    m("retained_earnings", "Retained earnings"),
    m("additional_paid_in_capital", "Additional paid-in capital"),
    m("accumulated_other_comprehensive_income_loss", "Accumulated other comprehensive income"),
    m("other_total_stockholders_equity", "Other stockholders' equity"),
    m("total_stockholders_equity", "Total stockholders' equity", true),
    m("minority_interest", "Minority interest"),
    m("total_equity", "Total equity", true),
    m("total_liabilities_and_total_equity", "Total liabilities and equity", true),
    m("total_investments", "Total investments"),
    m("total_debt", "Total debt"),
    m("net_debt", "Net debt"),
  ],
  cashflow: [
    m("net_income", "Net income"),
    m("depreciation_and_amortization", "Depreciation and amortization"),
    m("deferred_income_tax", "Deferred income tax"),
    m("stock_based_compensation", "Stock-based compensation"),
    m("change_in_working_capital", "Change in working capital"),
    m("accounts_receivables", "Accounts receivable"),
    m("inventory", "Inventory"),
    m("accounts_payables", "Accounts payable"),
    m("other_working_capital", "Other working capital"),
    m("other_non_cash_items", "Other non-cash items"),
    m("net_cash_provided_by_operating_activities", "Cash from operating activities", true),
    m("investments_in_property_plant_and_equipment", "Investments in property and equipment"),
    m("acquisitions_net", "Acquisitions, net"),
    m("purchases_of_investments", "Purchases of investments"),
    m("sales_maturities_of_investments", "Sales and maturities of investments"),
    m("other_investing_activities", "Other investing activities"),
    m("net_cash_provided_by_investing_activities", "Cash from investing activities", true),
    m("net_debt_issuance", "Net debt issuance"),
    m("long_term_net_debt_issuance", "Long-term net debt issuance"),
    m("short_term_net_debt_issuance", "Short-term net debt issuance"),
    m("net_stock_issuance", "Net stock issuance"),
    m("net_common_stock_issuance", "Net common stock issuance"),
    m("common_stock_issuance", "Common stock issued"),
    m("common_stock_repurchased", "Common stock repurchased"),
    m("net_preferred_stock_issuance", "Net preferred stock issuance"),
    m("net_dividends_paid", "Net dividends paid"),
    m("common_dividends_paid", "Common dividends paid"),
    m("preferred_dividends_paid", "Preferred dividends paid"),
    m("other_financing_activities", "Other financing activities"),
    m("net_cash_provided_by_financing_activities", "Cash from financing activities", true),
    m("effect_of_forex_changes_on_cash", "Effect of exchange rates on cash"),
    m("net_change_in_cash", "Net change in cash", true),
    m("cash_at_beginning_of_period", "Cash at beginning of period"),
    m("cash_at_end_of_period", "Cash at end of period"),
    m("operating_cash_flow", "Operating cash flow"),
    m("capital_expenditure", "Capital expenditure"),
    m("free_cash_flow", "Free cash flow", true),
    m("income_taxes_paid", "Income taxes paid"),
    m("interest_paid", "Interest paid"),
  ],
};

export const STATEMENT_TITLES: Record<StatementKind, string> = {
  income: "Income statement",
  balance: "Balance sheet",
  cashflow: "Cash flow",
};

/** "revenue_per_employee" → "Revenue per employee" (for line items the app doesn't know yet). */
export function humaniseKey(key: string): string {
  const words = key.split("_").filter(Boolean).join(" ");
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : key;
}

/** Column header: "Q1 2025", "FY 2025" (annual), "TTM 2025", "H1 2025". */
export function periodLabel(p: Pick<StatementPeriod, "period" | "year" | "period_type">): string {
  if (p.period_type === "ANNUAL" && !/^FY/i.test(p.period)) return `FY ${p.year}`;
  if (p.period_type === "TTM") return `TTM ${p.year}`;
  return `${p.period} ${p.year}`;
}

/**
 * Rows to show: the known lines in order, then any other line item ClearStreet sent
 * (alphabetical, humanised label). Lines with no value in any period are left out.
 */
export function statementRows(kind: StatementKind, periods: readonly StatementPeriod[]): LineDef[] {
  const has = (key: string) => periods.some((p) => p.values[key] !== undefined);
  const known = STATEMENT_LINES[kind];
  const knownKeys = new Set(known.map((l) => l.key));
  const extras = [...new Set(periods.flatMap((p) => Object.keys(p.values)))]
    .filter((k) => !knownKeys.has(k))
    .sort()
    .map((key): LineDef => ({ key, label: humaniseKey(key) }));
  return [...known, ...extras].filter((l) => has(l.key));
}

/**
 * Formats one cell. USD money uses "$" (compact from a million, e.g. "$94.93B"); other
 * currencies show the plain figure (the caption names the currency).
 */
export function formatLine(
  value: string | undefined,
  format: LineFormat,
  currency: string,
): string {
  if (value === undefined) return "—";
  const usd = currency === "USD";
  switch (format) {
    case "perShare":
      return usd ? fmtMoney(value) : fmtPrice(value);
    case "shares":
      return fmtCompact(value) ?? fmtQty(value);
    default:
      return usd
        ? (fmtCompactMoney(value) ?? fmtMoney(value))
        : (fmtCompact(value) ?? fmtQty(value));
  }
}
