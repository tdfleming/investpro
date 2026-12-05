import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { Skeleton } from "./Skeleton";

describe("Skeleton", () => {
  it("numeric sizes are px; pulses with reduced-motion fallback; decorative", () => {
    const { container } = render(<Skeleton w={120} h={16} />);
    const el = container.firstElementChild as HTMLElement;
    expect(el.style.width).toBe("120px");
    expect(el.style.height).toBe("16px");
    expect(el.className).toContain("bg-s2");
    expect(el.className).toContain("animate-pulse");
    expect(el.className).toContain("motion-reduce:animate-none");
    expect(el).toHaveAttribute("aria-hidden", "true");
  });

  it("string sizes pass through", () => {
    const { container } = render(<Skeleton w="100%" h="2rem" />);
    const el = container.firstElementChild as HTMLElement;
    expect(el.style.width).toBe("100%");
    expect(el.style.height).toBe("2rem");
  });
});
