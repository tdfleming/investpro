import { render } from "@testing-library/react";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { useTauriEvent } from "./events";

type Listener = (event: { payload: unknown }) => void;

const listeners = new Map<string, Listener>();
const unlistenSpies: ReturnType<typeof vi.fn>[] = [];

vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn((event: string, cb: Listener) => {
    listeners.set(event, cb);
    const unlisten = vi.fn(() => {
      listeners.delete(event);
    });
    unlistenSpies.push(unlisten);
    return Promise.resolve(unlisten);
  }),
}));

function TestSubscriber({ onSession }: { onSession: (p: unknown) => void }) {
  useTauriEvent("session-changed", onSession);
  return null;
}

describe("useTauriEvent", () => {
  beforeEach(() => {
    listeners.clear();
    unlistenSpies.length = 0;
  });

  it("delivers events and calls unlisten on unmount", async () => {
    const onSession = vi.fn();
    const { unmount } = render(<TestSubscriber onSession={onSession} />);

    await Promise.resolve();
    const cb = listeners.get("session-changed");
    expect(cb).toBeDefined();

    cb?.({ payload: { state: "expired" } });
    expect(onSession).toHaveBeenCalledWith({ state: "expired" });

    unmount();
    expect(unlistenSpies).toHaveLength(1);
    expect(unlistenSpies[0]).toHaveBeenCalledTimes(1);
  });
});
