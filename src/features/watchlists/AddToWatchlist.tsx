// "Add to watchlist" on the instrument page (UI_SPEC §5.5): pick a watchlist, add the
// instrument by its UUID.
import { useState } from "react";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Button, Select } from "../../components";
import { addWatchlistItem } from "../../lib/ipc";
import { toAppError } from "../../lib/types";
import { useWatchlists, watchlistKey } from "./queries";

export function addedToText(name: string): string {
  return `Added to ${name}.`;
}

export function AddToWatchlist({ instrumentId }: { instrumentId: string }) {
  const queryClient = useQueryClient();
  const lists = useWatchlists();
  const [chosen, setChosen] = useState<string | undefined>(undefined);
  const options = (lists.data ?? []).map((w) => ({ value: w.id, label: w.name }));
  const selected = chosen ?? options[0]?.value;
  const selectedName = options.find((o) => o.value === selected)?.label ?? "";

  const add = useMutation({
    mutationFn: (watchlistId: string) => addWatchlistItem(watchlistId, instrumentId),
    onSuccess: (_, watchlistId) =>
      queryClient.invalidateQueries({ queryKey: watchlistKey(watchlistId) }),
  });

  if (options.length === 0) {
    return (
      <Button disabled title={lists.isPending ? "Loading watchlists…" : "Create a watchlist first"}>
        Add to watchlist
      </Button>
    );
  }

  return (
    <div className="flex flex-wrap items-center gap-2">
      {options.length > 1 && (
        <Select
          aria-label="Watchlist"
          options={options}
          value={selected}
          onChange={(e) => {
            setChosen(e.target.value);
            add.reset();
          }}
          className="w-48"
        />
      )}
      <Button
        disabled={add.isPending || selected === undefined}
        onClick={() => selected && add.mutate(selected)}
      >
        Add to watchlist
      </Button>
      {add.isSuccess && (
        <span role="status" className="text-[13px] text-text-2">
          {addedToText(selectedName)}
        </span>
      )}
      {add.isError && (
        <span role="alert" className="text-[13px] text-loss-text">
          {toAppError(add.error).message}
        </span>
      )}
    </div>
  );
}
