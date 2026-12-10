// Markets screen (`/markets`, UI_SPEC §5.11, TASKS.md P8-01): market hours, economic
// calendar, index ETF quotes and top headlines. Everything here is read-only.
import { Card } from "../../components";
import { NewsList } from "../research/NewsList";
import { EconomicCalendar } from "./EconomicCalendar";
import { IndexQuotes } from "./IndexQuotes";
import { MarketHours, useMarketHours } from "./MarketHours";

export function MarketsPage() {
  const hours = useMarketHours();
  const marketOpen = hours.data?.status.is_open ?? null;

  return (
    <section aria-labelledby="markets-title" className="flex max-w-[1400px] flex-col gap-4">
      <h1 id="markets-title" className="text-[22px] font-bold text-text">
        Markets
      </h1>
      <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
        <MarketHours />
        <IndexQuotes marketOpen={marketOpen} />
        <EconomicCalendar />
        <Card title="Top headlines">
          <NewsList instrumentIds={[]} emptyText="No headlines right now." />
        </Card>
      </div>
    </section>
  );
}
