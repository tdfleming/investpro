import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ invoke: (...args: unknown[]) => invoke(...args) }));

const { getBuildInfo } = await import("./ipc");

describe("ipc", () => {
  beforeEach(() => invoke.mockReset());

  it("getBuildInfo calls get_build_info with no arguments", async () => {
    invoke.mockResolvedValue({ version: "0.1.0", build: "mock", host: "localhost:4011" });
    await expect(getBuildInfo()).resolves.toEqual({
      version: "0.1.0",
      build: "mock",
      host: "localhost:4011",
    });
    expect(invoke).toHaveBeenCalledWith("get_build_info");
  });
});
