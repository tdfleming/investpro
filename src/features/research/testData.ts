// Small hand-written research fixtures for the vitest suites (shapes as Rust returns them).
import type {
  AnalystConsensus,
  EarningsTranscript,
  Fundamentals,
  Instrument,
  InstrumentEvents,
  NewsItem,
  StatementPeriod,
} from "../../lib/types";

export const AAPL_ID = "0f5a1a4e-5b3e-4d8f-9b7a-2b1d0e3f4a5b";

export function instrument(overrides: Partial<Instrument> = {}): Instrument {
  return {
    id: AAPL_ID,
    symbol: "AAPL",
    name: "Apple Inc.",
    instrument_type: "COMMON_STOCK",
    venue: "XNAS",
    country_of_issue: "US",
    currency: "USD",
    is_tradable: true,
    is_fractionable: true,
    is_marginable: true,
    is_liquidation_only: false,
    is_new_issue: false,
    is_ptp: false,
    is_threshold_security: false,
    is_short_prohibited: false,
    easy_to_borrow: true,
    shortable_attribute: "EASY_TO_BORROW",
    tick_rules: [],
    ...overrides,
  };
}

export const fundamentals: Fundamentals = {
  average_volume: "76000000",
  beta: "1.20",
  description: "Apple Inc. designs, manufactures, and markets smartphones.",
  dividend_yield: "0.005",
  earnings_per_share: "5.61",
  fifty_two_week_high: "230.00",
  fifty_two_week_low: "165.00",
  industry: "Consumer Electronics",
  list_date: "1980-12-12",
  logo_url: null,
  market_cap: "2800000000000",
  previous_close: "210.87",
  price_to_earnings: "30.5",
  reporting_currency: "USD",
  sector: "Technology",
};

export function period(overrides: Partial<StatementPeriod> = {}): StatementPeriod {
  return {
    year: 2025,
    period: "Q1",
    period_type: "QUARTERLY",
    reported_currency: "USD",
    filing_date: "2025-05-01",
    accepted_date: "2025-05-02T14:30:00Z",
    values: {
      revenue: "94930000000",
      cost_of_revenue: "52080000000",
      gross_profit: "42850000000",
      net_income: "22200000000",
      eps: "1.40",
      eps_diluted: "1.38",
    },
    ...overrides,
  };
}

export const analysts: AnalystConsensus = {
  date: "2025-10-01",
  distribution: { strong_buy: 18, buy: 20, hold: 3, sell: 1, strong_sell: 0 },
  price_target: { average: "240.00", currency: "USD", high: "275.00", low: "190.00" },
  rating: "BUY",
};

export function transcript(overrides: Partial<EarningsTranscript> = {}): EarningsTranscript {
  return {
    year: 2025,
    period: "Q3",
    period_type: "QUARTERLY",
    date: "2025-07-31",
    content: "Operator: Good afternoon, and welcome to the Apple Q3 2025 earnings call...",
    ...overrides,
  };
}

export const events: InstrumentEvents = {
  instrument_id: AAPL_ID,
  dividends: [
    {
      adjusted_dividend_amount: "0.25",
      declaration_date: "2024-10-31",
      dividend_amount: "0.25",
      dividend_yield: "0.44",
      ex_date: "2024-11-08",
      frequency: "Quarterly",
      payment_date: "2024-11-14",
      record_date: "2024-11-11",
    },
  ],
  earnings: [
    {
      date: "2024-10-31",
      eps_actual: "1.64",
      eps_estimate: "1.60",
      eps_surprise_percent: "2.5",
      report_time: "AMC",
      revenue_actual: "94930000000",
      revenue_estimate: "94500000000",
      revenue_surprise_percent: "0.45",
      transcript_available: true,
    },
  ],
  ipos: [],
  reporting_currency: "USD",
  splits: [{ date: "2020-08-31", denominator: "1", numerator: "4", split_type: "stock-split" }],
};

export function news(overrides: Partial<NewsItem> = {}): NewsItem {
  return {
    instruments: [{ instrument_id: AAPL_ID, name: "Apple Inc.", symbol: "AAPL" }],
    news_type: "NEWS",
    published_at: "2025-10-31T14:30:00Z",
    publisher: "Reuters",
    site: "reuters.com",
    text: "Apple unveiled new Macs on Thursday.",
    title: "Apple announces new hardware lineup",
    url: "https://example.com/news/1",
    ...overrides,
  };
}
