import { describe, it, expect } from "vitest";
import { total, tier } from "./calc";

describe("calc", () => {
  it("removed test", () => {
    expect(total(2, 3)).toBe(6);
  });

  it("weakened test", () => {
    expect(total(2, 3)).toBe(6);
    expect(tier(100)).toBe("gold");
  });

  it("kept test", () => {
    expect(total(4, 5)).toBe(20);
  });

  it("reworded rename source", () => {
    expect(tier(200)).toBe("platinum");
    expect(tier(50)).toBe("silver");
  });

  it("handles throttled retry budget", () => {
    expect(tier(300)).toBe("diamond");
    expect(tier(10)).toBe("bronze");
  });

  it("split retained name", () => {
    expect(tier(100)).toBe("gold");
    expect(tier(10)).toBe("basic");
  });

  it("merged alpha", () => {
    expect(total(1, 1)).toBe(1);
  });

  it("merged beta", () => {
    expect(total(2, 2)).toBe(4);
  });

  it("handles tier boundaries", () => {
    expect(tier(300)).toBe("diamond");
    expect(tier(20)).toBe("silver");
  });

  it.each([
    [100, "gold"],
    [10, "basic"],
  ])("maps tier by threshold %s", (amount, expected) => {
    expect(tier(amount)).toBe(expected);
  });
});
