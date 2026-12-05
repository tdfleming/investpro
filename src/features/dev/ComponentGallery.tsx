// Dev-only gallery of src/components (task P2-00). Loaded lazily from routes.tsx behind
// `import.meta.env.DEV`, so it is not part of the production bundle. Sample data only.
import { useState, type ReactNode } from "react";
import {
  Badge,
  Banner,
  Button,
  Callout,
  Card,
  Change,
  Checkbox,
  DataTable,
  EmptyState,
  ErrorState,
  Field,
  IconButton,
  LastUpdated,
  Money,
  NumberInput,
  ORDER_STATUSES,
  Price,
  Qty,
  Segmented,
  Select,
  Skeleton,
  StatusBadge,
  TextInput,
  Tile,
  type DataTableColumn,
} from "../../components";
import { CloseIcon } from "../../components/icons/CloseIcon";

type SampleRow = {
  id: string;
  symbol: string;
  kind: string;
  qty: string;
  last: string;
  pnl: string;
};

const ROWS: SampleRow[] = [
  { id: "1", symbol: "AAPL", kind: "Stock", qty: "120", last: "212.4800", pnl: "1204.55" },
  { id: "2", symbol: "XLE", kind: "ETF", qty: "-40", last: "89.12", pnl: "-35.2" },
  { id: "3", symbol: "TSLA  250117C00190000", kind: "Call", qty: "2", last: "0.0525", pnl: "0" },
];

const COLUMNS: DataTableColumn<SampleRow>[] = [
  {
    key: "symbol",
    header: "Symbol",
    cell: (r) => (
      <span className="flex items-baseline gap-2">
        <span className="font-num whitespace-pre">{r.symbol}</span>
        <span className="text-[12px] text-muted">{r.kind}</span>
      </span>
    ),
  },
  {
    key: "qty",
    header: "Qty",
    numeric: true,
    cell: (r) => <Qty value={r.qty} className={r.qty.startsWith("-") ? "text-live" : undefined} />,
  },
  { key: "last", header: "Last", numeric: true, cell: (r) => <Price value={r.last} /> },
  { key: "pnl", header: "Day P&L", numeric: true, cell: (r) => <Change value={r.pnl} /> },
];

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <Card title={title}>
      <div className="flex flex-wrap items-start gap-4">{children}</div>
    </Card>
  );
}

export default function ComponentGallery() {
  const [range, setRange] = useState<"1D" | "1W" | "1M" | "YTD">("1D");
  const [side, setSide] = useState<"BUY" | "SELL">("BUY");
  const [qty, setQty] = useState("100");
  const [limit, setLimit] = useState("");
  const [ext, setExt] = useState(false);
  const [bannerShown, setBannerShown] = useState(true);
  const [now] = useState(() => Date.now());

  return (
    <main className="flex min-h-full flex-col gap-6 bg-bg p-6 text-text">
      <header className="flex flex-col gap-1">
        <h1 className="text-[22px] font-bold">InvestPro component gallery</h1>
        <p className="text-[13px] text-muted">
          Dev build only. UI_SPEC §7. All tickers and numbers are sample data.
        </p>
      </header>

      <div className="flex flex-col gap-0 overflow-hidden rounded-md border border-line">
        <Banner tone="loss">
          <span>
            <strong>Key expired or revoked.</strong> Live updates are paused. Paste a new key to
            reconnect.
          </span>
          <Button size="sm">Paste new key</Button>
        </Banner>
        {bannerShown && (
          <Banner tone="live" onDismiss={() => setBannerShown(false)}>
            Your API key expires in 5 days.
          </Banner>
        )}
        <Banner tone="info">Mock build: no real orders, sample data.</Banner>
      </div>

      <Section title="Button / IconButton">
        <Button variant="primary" size="lg">
          Preview batch
        </Button>
        <Button variant="primary">Connect</Button>
        <Button>Add to batch</Button>
        <Button variant="ghost">Ghost</Button>
        <Button variant="danger" size="sm">
          Cancel all (3)
        </Button>
        <Button size="sm" disabled>
          Disabled
        </Button>
        <IconButton label="Close" icon={<CloseIcon />} />
      </Section>

      <Section title="Field / inputs">
        <div className="w-64">
          <Field label="Symbol" id="g-sym" hint="Search as you type">
            <TextInput placeholder="AAPL" />
          </Field>
        </div>
        <div className="w-48">
          <Field label="Quantity" id="g-qty">
            <NumberInput value={qty} onChange={setQty} />
          </Field>
        </div>
        <div className="w-48">
          <Field label="Limit price" id="g-limit" error="Required for limit orders.">
            <NumberInput value={limit} onChange={setLimit} maxDecimals={4} />
          </Field>
        </div>
        <div className="w-56">
          <Field label="Order type" id="g-type">
            <Select
              options={[
                { value: "LIMIT", label: "Limit" },
                { value: "MARKET", label: "Market" },
                { value: "STOP", label: "Stop", disabled: true, title: "Not valid with this TIF" },
              ]}
            />
          </Field>
        </div>
        <Checkbox label="Extended hours" checked={ext} onChange={(e) => setExt(e.target.checked)} />
        <Checkbox label="Disabled" disabled title="Not available for VWAP/TWAP/DMA" />
      </Section>

      <Section title="Segmented">
        <Segmented
          ariaLabel="Range"
          value={range}
          onChange={setRange}
          options={[
            { value: "1D", label: "1D" },
            { value: "1W", label: "1W" },
            { value: "1M", label: "1M" },
            { value: "YTD", label: "YTD" },
          ]}
        />
        <Segmented
          ariaLabel="Side"
          size="md"
          value={side}
          onChange={setSide}
          options={[
            { value: "BUY", label: "Buy", tone: "gain" },
            { value: "SELL", label: "Sell", tone: "loss" },
          ]}
        />
      </Section>

      <Section title="Badge / StatusBadge">
        <Badge tone="info">NEW</Badge>
        <Badge tone="gain">READY</Badge>
        <Badge tone="loss">REJECTED</Badge>
        <Badge tone="live">SHORT</Badge>
        <Badge tone="neutral">MARGINABLE</Badge>
        <Badge tone="outline">FRACTIONABLE</Badge>
        {ORDER_STATUSES.map((s) => (
          <StatusBadge key={s} status={s} />
        ))}
        <StatusBadge status="UNKNOWN" label="UNKNOWN · CHECKING" />
      </Section>

      <Section title="Change / Money / Price / Qty">
        <Change value="1204.55" pct="0.0082" />
        <Change value="-3564.8" pct="-0.024" />
        <Change value="0" />
        <Change value="1.23" pct="0.58" format="price" pctFormat="percent" />
        <Money value="148203.17" />
        <Money value="-3564.8" />
        <Price value="212.4800" />
        <Price value="0.0525" />
        <Qty value="1200" />
        <Qty value="0.5" />
      </Section>

      <Section title="Callout">
        <Callout tone="live" title="This opens a short of 40 shares." className="max-w-md">
          Easy to borrow · borrow rate 0.25% · Rule 201 not active.
        </Callout>
        <Callout tone="loss" className="max-w-md">
          Can't short GME: it's hard to borrow (locates aren't supported).
        </Callout>
        <Callout tone="info" className="max-w-md">
          Preview never sends. Submitting opens a system confirmation dialog.
        </Callout>
      </Section>

      <div className="grid grid-cols-[repeat(auto-fit,minmax(200px,1fr))] gap-4">
        <Tile label="Net liquidation" value={<Money value="148203.17" />} />
        <Tile label="Day P&L" tone="gain" value={<Change value="1204.55" />} sub="+0.82% today" />
        <Tile label="Buying power" value={<Money value="296406.34" />} sub="Reg T · 2× margin" />
        <Tile label="Margin used" value="—" />
      </div>

      <Card
        title="DataTable"
        flush
        actions={
          <LastUpdated
            at={new Date(now - 2_000).toISOString()}
            intervalMs={3_000}
            label="Portfolio"
          />
        }
      >
        <DataTable
          columns={COLUMNS}
          rows={ROWS}
          rowKey={(r) => r.id}
          caption="Positions"
          onRowClick={() => {}}
          rowLabel={(r) => `Open ${r.symbol}`}
        />
      </Card>

      <Section title="Skeleton / EmptyState / ErrorState / LastUpdated">
        <div className="flex flex-col gap-2">
          <Skeleton w={240} h={20} />
          <Skeleton w={180} h={20} />
          <Skeleton w={200} h={64} />
        </div>
        <EmptyState
          text="No positions yet. Search for a symbol to place your first order."
          action={<Button variant="primary">Search symbols</Button>}
        />
        <ErrorState
          className="max-w-sm"
          error={{
            kind: "server",
            message: "ClearStreet had a problem.",
            requestId: "req-0193a7f2",
          }}
          onRetry={() => {}}
        />
        <div className="flex flex-col gap-1">
          <LastUpdated at={new Date(now - 2_000).toISOString()} intervalMs={3_000} label="Quotes" />
          <LastUpdated
            at={new Date(now - 41_000).toISOString()}
            intervalMs={3_000}
            label="Quotes"
          />
        </div>
      </Section>
    </main>
  );
}
