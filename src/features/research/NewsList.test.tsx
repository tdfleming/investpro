import { QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import { NewsList, openLabel } from "./NewsList";
import { AAPL_ID, news } from "./testData";

vi.mock("../../lib/ipc", () => ({
  getNews: vi.fn(),
  openNewsLink: vi.fn(),
}));

const getNews = vi.mocked(ipc.getNews);
const openNewsLink = vi.mocked(ipc.openNewsLink);

function renderList(ids: string[] = [AAPL_ID]) {
  return render(
    <QueryClientProvider client={createQueryClient()}>
      <NewsList instrumentIds={ids} />
    </QueryClientProvider>,
  );
}

describe("NewsList", () => {
  beforeEach(() => {
    getNews.mockReset();
    openNewsLink.mockReset().mockResolvedValue(undefined);
  });

  it("shows a skeleton while loading", () => {
    getNews.mockReturnValue(new Promise(() => {}));
    const { container } = renderList();
    expect(screen.getByLabelText("Loading news")).toHaveAttribute("aria-busy", "true");
    expect(container.querySelectorAll("[data-skeleton]").length).toBeGreaterThan(0);
  });

  it("lists headlines as keyboard-reachable buttons with publisher, time and symbols", async () => {
    getNews.mockResolvedValue({
      items: [
        news(),
        news({
          title: "Apple files 8-K",
          news_type: "PRESS_RELEASE",
          publisher: "Business Wire",
          url: "https://example.com/news/2",
          instruments: [{ instrument_id: "x", name: null, symbol: "TSLA  250117C00190000" }],
        }),
      ],
    });
    renderList();
    const list = await screen.findByRole("list", { name: "News" });
    const items = within(list).getAllByRole("listitem");
    expect(items).toHaveLength(2);
    const first = within(items[0]).getByRole("button", { name: openLabel(news()) });
    expect(first.tagName).toBe("BUTTON");
    expect(within(items[0]).getByText("Reuters")).toBeInTheDocument();
    expect(within(items[0]).getByText("Apple unveiled new Macs on Thursday.")).toBeInTheDocument();
    expect(items[0].querySelector("time")).toHaveAttribute("datetime", "2025-10-31T14:30:00Z");
    expect(within(items[1]).getByText("Press release")).toBeInTheDocument();
    // OSI symbol kept exactly, both spaces, shown with white-space: pre.
    const osi = within(items[1]).getByText((_, el) => el?.textContent === "TSLA  250117C00190000");
    expect(osi.className).toContain("whitespace-pre");
    expect(getNews).toHaveBeenCalledWith({ instrumentIds: [AAPL_ID] });

    const user = userEvent.setup();
    first.focus();
    await user.keyboard("{Enter}");
    expect(openNewsLink).toHaveBeenCalledWith("https://example.com/news/1");
  });

  it("shows items without a safe link as plain text, with no button", async () => {
    getNews.mockResolvedValue({ items: [news({ url: null, title: "No link here" })] });
    renderList();
    expect(await screen.findByText("No link here")).toBeInTheDocument();
    expect(screen.queryByRole("button")).not.toBeInTheDocument();
  });

  it("shows Rust's refusal when a link can't be opened", async () => {
    getNews.mockResolvedValue({ items: [news()] });
    openNewsLink.mockRejectedValue({
      kind: "blocked",
      message: "That link can't be opened from here. Reload the news list and try again.",
    });
    renderList();
    await userEvent.setup().click(await screen.findByRole("button", { name: openLabel(news()) }));
    expect(await screen.findByRole("alert")).toHaveTextContent("That link can't be opened");
  });

  it("loads more with the next page token", async () => {
    getNews
      .mockResolvedValueOnce({ items: [news()], nextPageToken: "n2" })
      .mockResolvedValueOnce({ items: [news({ title: "Older story", url: null })] });
    renderList();
    const user = userEvent.setup();
    await user.click(await screen.findByRole("button", { name: "Load more" }));
    expect(await screen.findByText("Older story")).toBeInTheDocument();
    expect(getNews).toHaveBeenLastCalledWith({ instrumentIds: [AAPL_ID], pageToken: "n2" });
    expect(screen.queryByRole("button", { name: "Load more" })).not.toBeInTheDocument();
  });

  it("shows the empty state and the error state with Retry", async () => {
    getNews.mockResolvedValueOnce({ items: [] });
    const { unmount } = renderList();
    expect(await screen.findByText("No news for this instrument yet.")).toBeInTheDocument();
    unmount();

    getNews
      .mockRejectedValueOnce({
        kind: "network",
        message: "Can't reach ClearStreet.",
        requestId: "rid-1",
      })
      .mockResolvedValueOnce({ items: [news()] });
    renderList();
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent("Can't reach ClearStreet.");
    expect(alert).toHaveTextContent("rid-1");
    await userEvent.setup().click(within(alert).getByRole("button", { name: "Retry" }));
    expect(await screen.findByRole("button", { name: openLabel(news()) })).toBeInTheDocument();
  });
});
