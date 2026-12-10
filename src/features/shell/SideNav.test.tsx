import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { MemoryRouter, useLocation } from "react-router-dom";
import { describe, expect, it } from "vitest";
import { PRIMARY_ITEMS, SideNav } from "./SideNav";

function Where() {
  return <p data-testid="where">{useLocation().pathname}</p>;
}

function renderNav() {
  return render(
    <MemoryRouter initialEntries={["/portfolio"]}>
      <SideNav />
      <Where />
    </MemoryRouter>,
  );
}

describe("SideNav keyboard (UI_SPEC §8)", () => {
  it("⌘1…⌘8 / Ctrl+1…8 open the items in order", async () => {
    const user = userEvent.setup();
    renderNav();
    await user.keyboard("{Meta>}2{/Meta}");
    expect(screen.getByTestId("where")).toHaveTextContent("/orders");
    await user.keyboard("{Control>}8{/Control}");
    expect(screen.getByTestId("where")).toHaveTextContent(PRIMARY_ITEMS[7].to);
    // ⌘9 is not a nav shortcut; Shift/Alt combos are left alone.
    await user.keyboard("{Meta>}9{/Meta}{Meta>}{Shift>}1{/Shift}{/Meta}");
    expect(screen.getByTestId("where")).toHaveTextContent(PRIMARY_ITEMS[7].to);
  });

  it("does nothing while an in-window modal dialog is open", async () => {
    const user = userEvent.setup();
    renderNav();
    const dialog = document.createElement("div");
    dialog.setAttribute("role", "dialog");
    dialog.setAttribute("aria-modal", "true");
    document.body.appendChild(dialog);
    await user.keyboard("{Meta>}2{/Meta}");
    expect(screen.getByTestId("where")).toHaveTextContent("/portfolio");
    dialog.remove();
  });

  it("is a labelled nav of real links, active item marked current", () => {
    renderNav();
    const nav = screen.getByRole("navigation", { name: "Primary" });
    expect(nav).toBeInTheDocument();
    expect(screen.getByRole("link", { name: "Portfolio" })).toHaveAttribute("aria-current", "page");
    expect(screen.getByRole("link", { name: "Orders" })).toHaveAttribute(
      "aria-keyshortcuts",
      "Meta+2 Control+2",
    );
  });
});
