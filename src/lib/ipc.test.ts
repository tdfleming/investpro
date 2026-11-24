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

describe("session wrappers", () => {
  beforeEach(() => invoke.mockReset());

  it("pass arguments in camelCase", async () => {
    const { connectAccount, selectAccount, unlockKeyFile } = await import("./ipc");
    invoke.mockResolvedValue({ state: "no_key" });
    await connectAccount("k");
    await selectAccount(22070);
    await unlockKeyFile("pass phrase!");
    expect(invoke).toHaveBeenNthCalledWith(1, "connect_account", { key: "k" });
    expect(invoke).toHaveBeenNthCalledWith(2, "select_account", { accountId: 22070 });
    expect(invoke).toHaveBeenNthCalledWith(3, "unlock_key_file", { passphrase: "pass phrase!" });
  });
});
