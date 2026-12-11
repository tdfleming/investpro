// N4-04: `/coach/consent` and Settings → Coach (UI_SPEC §10.10). The order of the steps, what
// a retry repeats, and that the key is never kept anywhere but its input.
import { QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { Link, MemoryRouter, Route, Routes, useLocation } from "react-router-dom";
import { beforeEach, describe, expect, it, vi } from "vitest";
import * as ipc from "../../lib/ipc";
import { createQueryClient } from "../../lib/queryClient";
import type { CoachStatus } from "../../lib/types";
import { unnamedControls } from "../../test/a11y";
import { CoachCardBody } from "../settings/CoachCard";
import { useModeStore } from "../shell/modeStore";
import { clearCoachConversation, useCoachStore } from "./coachStore";
import { ConsentPage } from "./ConsentPage";
import { COACH_COPY, ROUTES } from "./copy";
import {
  COACH_SETTINGS,
  CONSENT,
  FAKE_KEY,
  GUIDED_PRACTICE,
  NEW,
  ON,
  appError,
  deferred,
} from "./testUtils";

vi.mock("../../lib/ipc", () => ({
  coachStatus: vi.fn(),
  coachConsentText: vi.fn(),
  coachConsentAccept: vi.fn(),
  coachSetKey: vi.fn(),
  coachForgetKey: vi.fn(),
  coachOptOut: vi.fn(),
  coachGetSettings: vi.fn(),
  coachUpdateSettings: vi.fn(),
}));

const CONSENTED: CoachStatus = { ...NEW, consentedVersion: 1 };
let client: QueryClient;
/** Rust's side of `coach_status`: the commands below change it. */
let rust: CoachStatus;
const calls: string[] = [];

beforeEach(() => {
  client = createQueryClient();
  rust = NEW;
  calls.length = 0;
  vi.resetAllMocks();
  vi.mocked(ipc.coachStatus).mockImplementation(() => Promise.resolve(rust));
  vi.mocked(ipc.coachConsentText).mockResolvedValue(CONSENT);
  vi.mocked(ipc.coachGetSettings).mockResolvedValue(COACH_SETTINGS);
  vi.mocked(ipc.coachConsentAccept).mockImplementation(() => {
    calls.push("accept");
    rust = { ...rust, consentedVersion: 1, optedOut: false, enabled: rust.keySet };
    return Promise.resolve(rust);
  });
  vi.mocked(ipc.coachSetKey).mockImplementation(() => {
    calls.push("key");
    rust = { ...rust, keySet: true, enabled: true };
    return Promise.resolve(rust);
  });
  vi.mocked(ipc.coachUpdateSettings).mockImplementation((patch) => {
    calls.push("limit");
    rust = { ...rust, cap: patch.monthlyCap ?? rust.cap };
    return Promise.resolve({ ...COACH_SETTINGS, monthlyCap: rust.cap });
  });
  useModeStore.getState().setState(GUIDED_PRACTICE);
  clearCoachConversation();
});

function Where() {
  const loc = useLocation();
  return <p data-testid="where">{loc.pathname + loc.hash}</p>;
}

function renderConsent(from?: string) {
  return render(
    <QueryClientProvider client={client}>
      <MemoryRouter
        initialEntries={[{ pathname: "/coach/consent", state: from ? { from } : undefined }]}
      >
        <Where />
        <Link to="/journal">Leave</Link>
        <Routes>
          <Route path="/coach/consent" element={<ConsentPage />} />
          <Route path="*" element={null} />
        </Routes>
      </MemoryRouter>
    </QueryClientProvider>,
  );
}

const keyInput = () => screen.findByLabelText("Anthropic API key");
const limitInput = () => screen.getByRole("textbox", { name: /Monthly limit/ });
const turnOn = () => screen.getByRole("button", { name: "Turn on the coach" });

/** The key is nowhere but (perhaps) its password input. */
function expectKeyNowhere() {
  expect(document.body.innerHTML).not.toContain(FAKE_KEY);
  const cached = JSON.stringify([
    client
      .getQueryCache()
      .getAll()
      .map((q) => [q.queryKey, q.state]),
    client
      .getMutationCache()
      .getAll()
      .map((m) => m.state),
    useCoachStore.getState(),
    { ...localStorage },
    { ...sessionStorage },
  ]);
  expect(cached).not.toContain(FAKE_KEY);
}

describe("consent screen", () => {
  it("shows exactly what Rust lists, the mock line, and a plain-text address", async () => {
    renderConsent();
    expect(await screen.findByRole("heading", { name: "Turn on the coach?" })).toBeInTheDocument();
    const sent = screen.getByRole("list", { name: "Sent when it's needed for an answer" });
    expect(
      within(sent)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual(["Your plan and your About you answers", "Your holdings: names and tickers"]);
    expect(screen.getByRole("list", { name: "Never sent" })).toHaveTextContent(
      "Your ClearStreet API key",
    );
    expect(screen.getByText(COACH_COPY.mockBuild)).toBeInTheDocument();
    expect(screen.getByText("anthropic.com/legal").closest("a")).toBeNull();
    expect(await keyInput()).toHaveAttribute("type", "password");
    expect(screen.queryByLabelText("Passphrase")).not.toBeInTheDocument();
    expect(limitInput()).toHaveValue("10.00");
    expect(unnamedControls()).toEqual([]);
  });

  it("next to the limit, says which answers are asked for without a button press", async () => {
    renderConsent();
    await keyInput();
    const auto = screen.getByRole("list", { name: COACH_COPY.autoAnswersTitle });
    expect(
      within(auto)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual([
      "the note when the trade check opens",
      "a plan draft when an empty plan form opens",
      "the summary on a company page",
      'reading the note of a trade whose reason is "Other"',
    ]);
  });

  it("no mock line in a production build", async () => {
    rust = { ...NEW, build: "prod" };
    renderConsent();
    await keyInput();
    expect(screen.queryByText(COACH_COPY.mockBuild)).not.toBeInTheDocument();
  });

  it("accepts first, then sends the key; the default limit isn't sent; goes back", async () => {
    const user = userEvent.setup();
    renderConsent("/journal");
    await user.type(await keyInput(), FAKE_KEY);
    await user.click(turnOn());
    await waitFor(() => expect(screen.getByTestId("where")).toHaveTextContent("/journal"));
    expect(calls).toEqual(["accept", "key"]);
    expect(ipc.coachConsentAccept).toHaveBeenCalledExactlyOnceWith(1);
    expect(ipc.coachSetKey).toHaveBeenCalledExactlyOnceWith(FAKE_KEY, undefined);
    expectKeyNowhere();
  });

  it("a different limit is saved last", async () => {
    const user = userEvent.setup();
    renderConsent();
    await user.type(await keyInput(), FAKE_KEY);
    await user.clear(limitInput());
    await user.type(limitInput(), "5");
    await user.click(turnOn());
    await waitFor(() => expect(screen.getByTestId("where")).toHaveTextContent("/today"));
    expect(calls).toEqual(["accept", "key", "limit"]);
    expect(ipc.coachUpdateSettings).toHaveBeenCalledExactlyOnceWith({ monthlyCap: "5.00" });
  });

  it("nothing is sent without a key or with a limit outside $1 to $100", async () => {
    const user = userEvent.setup();
    renderConsent();
    await keyInput();
    await user.click(turnOn());
    expect(await screen.findByText("Paste your Anthropic API key.")).toBeInTheDocument();
    await user.type(await keyInput(), FAKE_KEY);
    for (const bad of ["0.99", "100.01", ""]) {
      await user.clear(limitInput());
      if (bad) await user.type(limitInput(), bad);
      await user.click(turnOn());
      expect(await screen.findByText("Enter an amount from $1 to $100.")).toBeInTheDocument();
    }
    expect(calls).toEqual([]);
  });

  it("key rejected after consent was saved: a retry sends only the key", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachSetKey).mockRejectedValueOnce(
      appError("validation", "That Anthropic key was rejected."),
    );
    renderConsent();
    await user.type(await keyInput(), "wrong");
    await user.click(turnOn());
    expect(await screen.findByText("That Anthropic key was rejected.")).toBeInTheDocument();
    expect(await keyInput()).toHaveFocus();
    await user.clear(await keyInput());
    await user.type(await keyInput(), FAKE_KEY);
    await user.click(turnOn());
    await waitFor(() => expect(screen.getByTestId("where")).toHaveTextContent("/today"));
    expect(calls).toEqual(["accept", "key"]);
    expect(ipc.coachSetKey).toHaveBeenCalledTimes(2);
  });

  it("consent failing sends no key and reads the text again", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachConsentAccept).mockRejectedValueOnce(
      appError("validation", "The consent text changed. Please review it again."),
    );
    renderConsent();
    await user.type(await keyInput(), FAKE_KEY);
    await user.click(turnOn());
    expect(await screen.findByRole("alert")).toHaveTextContent("The consent text changed.");
    expect(ipc.coachSetKey).not.toHaveBeenCalled();
    expect(ipc.coachConsentText).toHaveBeenCalledTimes(2);
    await user.click(turnOn());
    await waitFor(() => expect(calls).toEqual(["accept", "key"]));
  });

  it("limit not saved: says the coach is on; a retry saves only the limit", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachUpdateSettings).mockRejectedValueOnce(appError("internal", "Disk full."));
    renderConsent();
    await user.type(await keyInput(), FAKE_KEY);
    await user.clear(limitInput());
    await user.type(limitInput(), "3");
    await user.click(turnOn());
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The coach is on, but your monthly limit wasn't saved. Disk full.",
    );
    expect(screen.queryByLabelText("Anthropic API key")).not.toBeInTheDocument();
    expectKeyNowhere();
    await user.click(turnOn());
    await waitFor(() => expect(screen.getByTestId("where")).toHaveTextContent("/today"));
    expect(calls).toEqual(["accept", "key", "limit"]);
  });

  it("asks for the passphrase only when Rust does (Linux), then sends both", async () => {
    const user = userEvent.setup();
    vi.mocked(ipc.coachSetKey).mockRejectedValueOnce(
      appError("validation", "Some fields need attention.", {
        passphrase: "Enter your passphrase.",
      }),
    );
    renderConsent();
    await user.type(await keyInput(), FAKE_KEY);
    await user.click(turnOn());
    const passphrase = await screen.findByLabelText("Passphrase");
    expect(passphrase).toHaveAttribute("type", "password");
    expect(passphrase).toHaveFocus();
    expect(screen.getByText("Enter your passphrase.")).toBeInTheDocument();
    await user.type(passphrase, "long passphrase");
    await user.click(turnOn());
    await waitFor(() =>
      expect(ipc.coachSetKey).toHaveBeenLastCalledWith(FAKE_KEY, "long passphrase"),
    );
    expectKeyNowhere();
  });

  it("a saved key: only consent is needed", async () => {
    const user = userEvent.setup();
    rust = { ...ON, enabled: false, optedOut: true };
    renderConsent();
    expect(await screen.findByText(COACH_COPY.keySaved)).toBeInTheDocument();
    expect(screen.queryByLabelText("Anthropic API key")).not.toBeInTheDocument();
    await user.click(turnOn());
    await waitFor(() => expect(screen.getByTestId("where")).toHaveTextContent("/today"));
    expect(calls).toEqual(["accept"]);
  });

  it("new consent text: says it changed", async () => {
    rust = { ...ON, enabled: false, consentedVersion: 1, currentConsentVersion: 2 };
    renderConsent();
    expect(
      await screen.findByText("The consent text changed. Please review it again."),
    ).toBeInTheDocument();
  });

  it("reviewing while the coach is on asks for nothing", async () => {
    const user = userEvent.setup();
    rust = ON;
    renderConsent("/settings#coach");
    expect(
      await screen.findByRole("heading", { name: "What the coach sends" }),
    ).toBeInTheDocument();
    expect(screen.queryByLabelText("Anthropic API key")).not.toBeInTheDocument();
    expect(screen.queryByRole("textbox")).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Done" }));
    expect(screen.getByTestId("where")).toHaveTextContent("/settings#coach");
    expect(calls).toEqual([]);
  });

  it('"Not now" and leaving send nothing and keep nothing', async () => {
    const user = userEvent.setup();
    const { unmount } = renderConsent();
    await user.type(await keyInput(), FAKE_KEY);
    await user.click(screen.getByRole("button", { name: "Not now" }));
    expect(screen.getByTestId("where")).toHaveTextContent("/today");
    expectKeyNowhere();
    unmount();
    renderConsent();
    expect(await keyInput()).toHaveValue("");
    expect(calls).toEqual([]);
  });

  it("leaving while consent is being saved: the key is never sent", async () => {
    const user = userEvent.setup();
    const accept = deferred<CoachStatus>();
    vi.mocked(ipc.coachConsentAccept).mockReturnValueOnce(accept.promise);
    renderConsent();
    await user.type(await keyInput(), FAKE_KEY);
    await user.click(turnOn());
    await user.click(screen.getByRole("link", { name: "Leave" }));
    await act(async () => accept.resolve(CONSENTED));
    expect(ipc.coachSetKey).not.toHaveBeenCalled();
    expect(screen.getByTestId("where")).toHaveTextContent("/journal");
    expectKeyNowhere();
  });

  it("shows an error with Retry when the text can't be read", async () => {
    vi.mocked(ipc.coachConsentText).mockRejectedValueOnce(appError("internal", "No text."));
    renderConsent();
    expect(await screen.findByText("No text.")).toBeInTheDocument();
    await userEvent.setup().click(screen.getByRole("button", { name: "Retry" }));
    expect(await keyInput()).toBeInTheDocument();
  });
});

describe("Settings → Coach", () => {
  function renderCard() {
    return render(
      <QueryClientProvider client={client}>
        <MemoryRouter initialEntries={["/settings"]}>
          <Where />
          <Routes>
            <Route path="/settings" element={<CoachCardBody />} />
            <Route path="*" element={null} />
          </Routes>
        </MemoryRouter>
      </QueryClientProvider>,
    );
  }
  const button = (name: string) => screen.findByRole("button", { name });

  it("status, spend with a bar sized from the strings, and every model with its default", async () => {
    rust = ON;
    renderCard();
    expect(await screen.findByText("Coach:")).toHaveTextContent("Coach: On");
    expect(screen.getByText("This month: $3.42 of $10.00")).toBeInTheDocument();
    expect(screen.getByTestId("coach-spend-bar").getAttribute("style")).toContain("34.2%");
    await userEvent.setup().click(screen.getByText("Models"));
    for (const { label } of ROUTES) {
      expect(screen.getByRole("combobox", { name: `Model for ${label}` })).toBeInTheDocument();
    }
    const term = screen.getByRole("combobox", { name: "Model for Explain a term" });
    expect(
      within(term)
        .getAllByRole("option")
        .map((o) => o.textContent),
    ).toEqual(["Claude Opus 5.5", "Claude Sonnet 5.5", "Claude Haiku 5.5 (default)"]);
    expect(screen.getByText(COACH_COPY.usageHint)).toBeInTheDocument();
    expect(unnamedControls()).toEqual([]);
  });

  it("saves one route's model and keeps its effort; saves the limit", async () => {
    const user = userEvent.setup();
    rust = ON;
    renderCard();
    await user.click(await screen.findByText("Models"));
    await user.selectOptions(
      screen.getByRole("combobox", { name: "Model for Ask the coach" }),
      "claude-sonnet-5-5",
    );
    expect(ipc.coachUpdateSettings).toHaveBeenLastCalledWith({
      routes: { ask: { model: "claude-sonnet-5-5", effort: "medium" } },
    });
    await user.clear(limitInput());
    await user.type(limitInput(), "200");
    await user.click(await button("Save limit"));
    expect(await screen.findByText("Enter an amount from $1 to $100.")).toBeInTheDocument();
    expect(ipc.coachUpdateSettings).toHaveBeenCalledTimes(1);
    await user.clear(limitInput());
    await user.type(limitInput(), "25");
    await user.click(await button("Save limit"));
    expect(ipc.coachUpdateSettings).toHaveBeenLastCalledWith({ monthlyCap: "25.00" });
    expect(await screen.findByText("This month: $3.42 of $25.00")).toBeInTheDocument();
  });

  it("replaces the key: a failure keeps the old one, then success clears the input", async () => {
    const user = userEvent.setup();
    rust = ON;
    vi.mocked(ipc.coachSetKey).mockRejectedValueOnce(
      appError("network", "Couldn't reach Anthropic. Check your connection and try again."),
    );
    renderCard();
    await user.click(await button("Replace key…"));
    await user.type(await keyInput(), FAKE_KEY);
    await user.click(await button("Save key"));
    expect(await screen.findByText(/Couldn't reach Anthropic/)).toBeInTheDocument();
    await user.click(await button("Save key"));
    expect(await screen.findByText("Your new key is saved.")).toBeInTheDocument();
    expect(screen.queryByLabelText("Anthropic API key")).not.toBeInTheDocument();
    expectKeyNowhere();
    // Opening and cancelling doesn't bring it back.
    await user.click(await button("Replace key…"));
    expect(await keyInput()).toHaveValue("");
    await user.click(await button("Cancel"));
    expectKeyNowhere();
  });

  it("turning off clears the conversation; the key stays and the way back is offered", async () => {
    const user = userEvent.setup();
    rust = ON;
    useCoachStore.getState().begin({ kind: "ask", question: "Hi" });
    vi.mocked(ipc.coachOptOut).mockImplementation(() => {
      rust = { ...ON, enabled: false, optedOut: true };
      return Promise.resolve(rust);
    });
    renderCard();
    await user.click(await button("Turn off the coach"));
    expect(await button("Turn on the coach")).toBeInTheDocument();
    expect(screen.getByText("Coach:")).toHaveTextContent("Coach: Off");
    expect(useCoachStore.getState().turns).toEqual([]);
    expect(await button("Remove key…")).toBeInTheDocument();
  });

  it("a choice that couldn't be saved: the coach still shows as off, with the warning", async () => {
    const user = userEvent.setup();
    const warning =
      "The coach is off, but the app couldn't save that. It may be on again after a restart. If it is, turn it off again.";
    rust = ON;
    useCoachStore.getState().begin({ kind: "ask", question: "Hi" });
    vi.mocked(ipc.coachOptOut).mockImplementation(() => {
      rust = { ...CONSENTED, consentedVersion: null, optedOut: true, keySet: true };
      return Promise.reject(appError("internal", warning));
    });
    renderCard();
    await user.click(await button("Turn off the coach"));
    expect(await screen.findByRole("alert")).toHaveTextContent(warning);
    await waitFor(() => expect(screen.getByText("Coach:")).toHaveTextContent("Coach: Off"));
    expect(useCoachStore.getState().turns).toEqual([]);
  });

  it("removing the key: the safe answer changes nothing, errors show, success turns it off", async () => {
    const user = userEvent.setup();
    rust = ON;
    useCoachStore.getState().begin({ kind: "ask", question: "Hi" });
    vi.mocked(ipc.coachForgetKey)
      .mockRejectedValueOnce(appError("cancelled_by_user", "Cancelled."))
      .mockRejectedValueOnce(appError("internal", "Keychain is locked."))
      .mockImplementationOnce(() => {
        rust = CONSENTED;
        return Promise.resolve(rust);
      });
    renderCard();
    await user.click(await button("Remove key…"));
    expect(screen.queryByRole("alert")).not.toBeInTheDocument();
    expect(useCoachStore.getState().turns).toHaveLength(1);
    await user.click(await button("Remove key…"));
    expect(await screen.findByRole("alert")).toHaveTextContent("Keychain is locked.");
    await user.click(await button("Remove key…"));
    expect(await button("Set up the coach")).toBeInTheDocument();
    expect(useCoachStore.getState().turns).toEqual([]);
  });

  it("new consent text: the card says so and leads to it", async () => {
    const user = userEvent.setup();
    rust = { ...ON, enabled: false, consentedVersion: 1, currentConsentVersion: 2 };
    renderCard();
    expect(await screen.findByText(COACH_COPY.textChanged)).toBeInTheDocument();
    expect(screen.queryByRole("button", { name: "Turn on the coach" })).not.toBeInTheDocument();
    await user.click(screen.getByRole("button", { name: "Review what's sent" }));
    expect(screen.getByTestId("where")).toHaveTextContent("/coach/consent");
  });

  it("Review what's sent opens the consent screen", async () => {
    rust = ON;
    renderCard();
    await userEvent.setup().click(await button("Review what's sent"));
    expect(screen.getByTestId("where")).toHaveTextContent("/coach/consent");
  });
});
