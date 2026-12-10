// Markets screen data for the stateful mock (task P8-01, docs/TESTING.md §4).
//
// - Index ETFs SPY, QQQ, DIA, IWM: instruments and snapshots, merged into the seed so
//   `/v1/instruments/{id or symbol}`, search and `/v1/market-data/snapshot` serve them.
// - `GET /v1/calendars/economic-events`: US events dated from today (New York) to 7 days
//   ahead, so the calendar always has rows. Honours `country`, `impact`,
//   `timestamp.gte/gt/lt/lte`.
// - `GET /v1/news` **without** `instrument_ids`: general market headlines (top
//   headlines). Requests with `instrument_ids` still go to Prism, as before.
//
// Shapes follow the spec (`Instrument`, `MarketDataSnapshot`, `EconomicEvent`,
// `NewsItem`). Decimal values are strings; nothing is computed with floats.

export const MARKET_ETF_IDS = {
  SPY: "5b1a0000-0000-4000-8000-000000000001",
  QQQ: "5b1a0000-0000-4000-8000-000000000002",
  DIA: "5b1a0000-0000-4000-8000-000000000003",
  IWM: "5b1a0000-0000-4000-8000-000000000004",
};

const ETFS = [
  // symbol, name, venue, last, previous close, change, change %
  ["SPY", "SPDR S&P 500 ETF Trust", "ARCX", "601.25", "598.40", "2.85", "0.4763"],
  ["QQQ", "Invesco QQQ Trust", "XNAS", "527.80", "529.95", "-2.15", "-0.4057"],
  ["DIA", "SPDR Dow Jones Industrial Average ETF", "ARCX", "441.10", "440.20", "0.90", "0.2045"],
  ["IWM", "iShares Russell 2000 ETF", "ARCX", "232.45", "232.45", "0.00", "0.0000"],
];

export function makeMarketEtfInstruments() {
  return ETFS.map(([symbol, name, venue, , prevClose]) => ({
    id: MARKET_ETF_IDS[symbol],
    symbol,
    name,
    instrument_type: "COMMON_STOCK",
    venue,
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
    long_margin_rate: "0.25",
    short_margin_rate: "0.30",
    previous_close: prevClose,
    tick_rules: [
      { start_price: "0.00", end_price: "1.00", tick_size: "0.0001" },
      { start_price: "1.00", end_price: null, tick_size: "0.01" },
    ],
  }));
}

export function makeMarketEtfSnapshots() {
  const out = {};
  for (const [symbol, name, venue, last, prevClose, change, changePct] of ETFS) {
    const id = MARKET_ETF_IDS[symbol];
    out[id] = {
      instrument_id: id,
      symbol,
      name,
      cumulative_volume: 45000000,
      last_quote: {
        bid: last,
        bid_size: 300,
        bid_venue: venue,
        ask: last,
        ask_size: 300,
        ask_venue: venue,
        midpoint: last,
      },
      last_trade: { price: last, size: 100, venue },
      session: {
        ohlv_applicable: true,
        ohlv_date: "2026-12-04",
        open: prevClose,
        high: last,
        low: prevClose,
        previous_close: prevClose,
        previous_close_unadjusted: prevClose,
        change,
        change_percent: changePct,
        cumulative_volume: 45000000,
      },
      short_sale_restricted: false,
    };
  }
  return out;
}

const NY_DATE = new Intl.DateTimeFormat("en-CA", {
  timeZone: "America/New_York",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
});
const NY_HOUR = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  hour: "2-digit",
  hour12: false,
});

/** `YYYY-MM-DD` + `days`, as a date string (calendar arithmetic in UTC, no time zone). */
function addDays(ymd, days) {
  const d = new Date(`${ymd}T12:00:00Z`);
  d.setUTCDate(d.getUTCDate() + days);
  return d.toISOString().slice(0, 10);
}

/** The UTC instant of `hh:mm` New York time on `ymd` (EST or EDT, whichever applies). */
export function newYorkInstant(ymd, hhmm) {
  for (const offset of ["-05:00", "-04:00"]) {
    const d = new Date(`${ymd}T${hhmm}:00${offset}`);
    const hour = NY_HOUR.format(d).replace(/^24$/, "00");
    if (NY_DATE.format(d) === ymd && hour === hhmm.slice(0, 2)) return d;
  }
  return new Date(`${ymd}T${hhmm}:00-05:00`);
}

const EVENTS = [
  // day offset, ET time, name, impact, unit, estimate, previous, actual (today only)
  [0, "08:30", "Initial Jobless Claims", "MEDIUM", "K", "220", "224", "218"],
  [0, "10:00", "Wholesale Inventories m/m", "LOW", "%", "0.2", "0.1", null],
  [1, "08:30", "PPI m/m", "HIGH", "%", "0.2", "0.3", null],
  [1, "10:00", "UoM Consumer Sentiment", "MEDIUM", "Points", "53.0", "51.0", null],
  [2, "12:00", "Fed Chair Speaks", "HIGH", null, null, null, null],
  [3, "08:30", "CPI m/m", "HIGH", "%", "0.3", "0.2", null],
  [4, "14:00", "FOMC Rate Decision", "HIGH", "%", "4.25", "4.50", null],
  [5, "08:30", "Retail Sales m/m", "HIGH", "%", "0.4", "-0.1", null],
  [6, "10:00", "Existing Home Sales", "LOW", "M", "4.10", "4.05", null],
  [7, "08:30", "Nonfarm Payrolls", "HIGH", "K", "215", "-7", null],
];

/** US economic events from today (New York) to 7 days ahead, sorted by time. */
export function makeEconomicEvents(now = new Date()) {
  const today = NY_DATE.format(now);
  return EVENTS.map(([day, hhmm, name, impact, unit, estimate, previous, actual]) => ({
    actual,
    change: null,
    change_percentage: null,
    country: "US",
    currency: "USD",
    estimate,
    impact,
    name,
    previous,
    timestamp: newYorkInstant(addDays(today, day), hhmm).toISOString(),
    unit,
  }));
}

const HEADLINES = [
  ["Stocks edge higher as investors weigh rate outlook", "Reuters", "reuters.com", ["SPY"]],
  ["Treasury yields slip ahead of inflation data", "Bloomberg", "bloomberg.com", []],
  ["Tech shares lag as chip makers retreat", "MarketWatch", "marketwatch.com", ["QQQ"]],
  ["Small caps rally on hopes for lower borrowing costs", "CNBC", "cnbc.com", ["IWM"]],
  ["Oil steadies after weekly decline", "Reuters", "reuters.com", []],
  // A link the app must refuse to open (not http/https): shown as plain text.
  ["Dow industrials hold near record", "Mock Wire", null, ["DIA"]],
];

/** General market headlines, newest first (one per hour back from `now`). */
export function makeGeneralNews(now = new Date()) {
  return HEADLINES.map(([title, publisher, site, symbols], i) => ({
    instruments: symbols.map((s) => ({
      instrument_id: MARKET_ETF_IDS[s],
      name: ETFS.find((e) => e[0] === s)?.[1] ?? null,
      symbol: s,
    })),
    news_type: "NEWS",
    published_at: new Date(now.getTime() - (i + 1) * 3_600_000).toISOString(),
    publisher,
    site,
    text: null,
    title,
    url: site ? `https://example.com/markets/${i + 1}` : "javascript:void(0)",
  }));
}

function bound(params, key) {
  const raw = params.get(key);
  if (raw === null) return null;
  // A bare date: start of that day (UTC), like the spec's range filters.
  const d = new Date(/^\d{4}-\d{2}-\d{2}$/.test(raw) ? `${raw}T00:00:00Z` : raw);
  return Number.isNaN(d.getTime()) ? undefined : d;
}

export function createMarketsRoutes({ envelope, sendJson, sendApiError, now = () => new Date() }) {
  function economicEvents(params, res) {
    const bounds = {};
    for (const key of ["timestamp.gte", "timestamp.gt", "timestamp.lt", "timestamp.lte"]) {
      const b = bound(params, key);
      if (b === undefined) {
        sendApiError(res, 400, `Invalid ${key}`);
        return;
      }
      bounds[key] = b;
    }
    const countries = (params.get("country") ?? "US").split(",").map((c) => c.trim());
    const impacts = (params.get("impact") ?? "").split(",").filter(Boolean);
    const events = makeEconomicEvents(now()).filter((e) => {
      const t = new Date(e.timestamp).getTime();
      const b = bounds;
      return (
        countries.includes(e.country) &&
        (impacts.length === 0 || impacts.includes(e.impact)) &&
        (!b["timestamp.gte"] || t >= b["timestamp.gte"].getTime()) &&
        (!b["timestamp.gt"] || t > b["timestamp.gt"].getTime()) &&
        (!b["timestamp.lt"] || t < b["timestamp.lt"].getTime()) &&
        (!b["timestamp.lte"] || t <= b["timestamp.lte"].getTime())
      );
    });
    sendJson(res, 200, envelope(events));
  }

  function generalNews(params, res) {
    const size = Number.parseInt(params.get("page_size") ?? "20", 10);
    const items = makeGeneralNews(now()).slice(0, Number.isFinite(size) && size > 0 ? size : 20);
    sendJson(res, 200, envelope(items));
  }

  /** True when the request was handled. */
  function handle(method, segs, url, res) {
    if (method !== "GET" || segs[0] !== "v1") return false;
    const params = url.searchParams;
    if (segs.length === 3 && segs[1] === "calendars" && segs[2] === "economic-events") {
      economicEvents(params, res);
      return true;
    }
    if (segs.length === 2 && segs[1] === "news" && !params.get("instrument_ids")) {
      generalNews(params, res);
      return true;
    }
    return false;
  }

  return { handle };
}
