import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { DataTable, type DataTableColumn } from "./DataTable";

type Row = { id: string; symbol: string; qty: string };
const ROWS: Row[] = [
  { id: "1", symbol: "AAPL", qty: "120" },
  { id: "2", symbol: "TSLA  250117C00190000", qty: "2" },
  { id: "3", symbol: "XLE", qty: "-40" },
];
const COLUMNS: DataTableColumn<Row>[] = [
  {
    key: "symbol",
    header: "Symbol",
    cell: (r) => <span className="whitespace-pre font-num">{r.symbol}</span>,
  },
  { key: "qty", header: "Qty", numeric: true, cell: (r) => r.qty },
  { key: "actions", header: "Actions", headerHidden: true, cell: () => null },
];

describe("DataTable", () => {
  it("renders a real table with caption, column headers and rows", () => {
    render(<DataTable columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} caption="Positions" />);
    const table = screen.getByRole("table", { name: "Positions" });
    const headers = within(table).getAllByRole("columnheader");
    expect(headers).toHaveLength(3);
    headers.forEach((h) => expect(h).toHaveAttribute("scope", "col"));
    expect(headers[0].className).toContain("sticky");
    expect(within(table).getAllByRole("row")).toHaveLength(4);
  });

  it("right-aligns numeric columns and keeps OSI spaces", () => {
    render(<DataTable columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} />);
    expect(screen.getByRole("columnheader", { name: "Qty" }).className).toContain("text-right");
    expect(screen.getByText("120").className).toContain("text-right");
    const osi = screen.getByText("TSLA  250117C00190000", {
      normalizer: (s) => s, // no whitespace collapsing: OSI spaces are significant
    });
    expect(osi.textContent).toBe("TSLA  250117C00190000");
  });

  it("compact density by default, comfortable on request", () => {
    const { rerender } = render(<DataTable columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} />);
    expect(screen.getAllByRole("row")[1].className).toContain("h-9");
    rerender(
      <DataTable columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} density="comfortable" />,
    );
    expect(screen.getAllByRole("row")[1].className).toContain("h-11");
  });

  it("zebra rows", () => {
    render(<DataTable columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} />);
    expect(screen.getAllByRole("row")[1].className).toContain("even:bg-row-alt");
  });

  it("rowClassName replaces the zebra background for the rows it styles", () => {
    render(
      <DataTable
        columns={COLUMNS}
        rows={ROWS}
        rowKey={(r) => r.id}
        rowClassName={(r) => (r.id === "3" ? "bg-live-soft" : undefined)}
      />,
    );
    const rows = screen.getAllByRole("row");
    expect(rows[3].className).toContain("bg-live-soft");
    expect(rows[3].className).not.toContain("even:bg-row-alt");
    expect(rows[1].className).toContain("even:bg-row-alt");
  });

  it("rows are not focusable when not clickable", () => {
    render(<DataTable columns={COLUMNS} rows={ROWS} rowKey={(r) => r.id} />);
    expect(screen.getAllByRole("row")[1]).not.toHaveAttribute("tabindex");
  });

  it("clickable rows: mouse and keyboard", async () => {
    const onRowClick = vi.fn();
    render(
      <DataTable
        columns={COLUMNS}
        rows={ROWS}
        rowKey={(r) => r.id}
        onRowClick={onRowClick}
        rowLabel={(r) => `Open ${r.symbol}`}
      />,
    );
    await userEvent.click(screen.getByText("AAPL"));
    expect(onRowClick).toHaveBeenLastCalledWith(ROWS[0]);

    const xle = screen.getByRole("row", { name: "Open XLE" });
    xle.focus();
    await userEvent.keyboard("{Enter}");
    expect(onRowClick).toHaveBeenLastCalledWith(ROWS[2]);
    await userEvent.keyboard(" ");
    expect(onRowClick).toHaveBeenCalledTimes(3);
  });

  it("sets aria-sort on sortable column headers only (P7-05)", () => {
    const cols: DataTableColumn<Row>[] = [
      { ...COLUMNS[0], sort: "descending" },
      { ...COLUMNS[1], sort: "none" },
      ...COLUMNS.slice(2),
    ];
    render(<DataTable columns={cols} rows={ROWS} rowKey={(r) => r.id} />);
    const headers = screen.getAllByRole("columnheader");
    expect(headers[0]).toHaveAttribute("aria-sort", "descending");
    expect(headers[1]).toHaveAttribute("aria-sort", "none");
    for (const h of headers.slice(2)) expect(h).not.toHaveAttribute("aria-sort");
  });

  it("empty rows renders just the header", () => {
    render(<DataTable columns={COLUMNS} rows={[]} rowKey={(r) => r.id} />);
    expect(screen.getAllByRole("row")).toHaveLength(1);
  });
});
