import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Change } from "./Change";
import { decimalSign } from "./decimalSign";

describe("decimalSign", () => {
  it.each([
    ["1204.55", "positive"],
    ["+3", "positive"],
    ["-3564.8", "negative"],
    ["−0.01", "negative"],
    ["0", "zero"],
    ["-0.000", "zero"],
    ["", "invalid"],
    ["abc", "invalid"],
  ])("%s → %s", (v, s) => {
    expect(decimalSign(v)).toBe(s);
  });
});

describe("Change", () => {
  it("positive: + sign, up arrow, gain colour", () => {
    const { container } = render(<Change value="1204.55" pct="0.0082" />);
    const root = container.firstElementChild as HTMLElement;
    expect(root).toHaveTextContent("+$1,204.55(+0.82%)");
    expect(root.className).toContain("text-gain");
    expect(root.querySelectorAll("svg")).toHaveLength(1);
    expect(root.dataset.sign).toBe("positive");
  });

  it("negative: U+2212 minus, down arrow, loss colour", () => {
    const { container } = render(<Change value="-3564.8" pct="-0.024" />);
    const root = container.firstElementChild as HTMLElement;
    expect(root).toHaveTextContent("−$3,564.80(−2.40%)");
    expect(root.className).toContain("text-loss");
    expect(root.querySelectorAll("svg")).toHaveLength(1);
  });

  it("zero: neutral, no arrow, no sign", () => {
    const { container } = render(<Change value="0.00" />);
    const root = container.firstElementChild as HTMLElement;
    expect(root).toHaveTextContent("$0.00");
    expect(root.className).toContain("text-text-2");
    expect(root.querySelector("svg")).toBeNull();
  });

  it("arrow=false hides the arrow but keeps the sign", () => {
    const { container } = render(<Change value="5" arrow={false} />);
    const root = container.firstElementChild as HTMLElement;
    expect(root).toHaveTextContent("+$5.00");
    expect(root.querySelector("svg")).toBeNull();
  });

  it("price format and raw percent", () => {
    const { container } = render(
      <Change value="1.2300" pct="0.58" format="price" pctFormat="percent" />,
    );
    expect(container.firstElementChild).toHaveTextContent("+1.23(+0.58%)");
  });

  it("negative price change", () => {
    const { container } = render(<Change value="-0.0525" format="price" />);
    expect(container.firstElementChild).toHaveTextContent("−0.0525");
  });
});
