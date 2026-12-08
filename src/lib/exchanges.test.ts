import { describe, expect, it } from "vitest";
import { exchangeName } from "./exchanges";

describe("exchangeName", () => {
  it.each([
    ["XNAS", "NASDAQ"],
    ["XNGS", "NASDAQ"],
    ["XNMS", "NASDAQ"],
    ["XNCM", "NASDAQ"],
    ["XNYS", "NYSE"],
    ["XASE", "AMEX"],
    ["ARCX", "NYSE Arca"],
    ["BATS", "Cboe BZX"],
    ["xnms", "NASDAQ"],
  ])("%s → %s", (mic, name) => {
    expect(exchangeName(mic)).toBe(name);
  });

  it("returns an unknown code unchanged", () => {
    expect(exchangeName("XLON")).toBe("XLON");
    expect(exchangeName("BATO")).toBe("BATO");
    expect(exchangeName("")).toBe("");
  });
});
