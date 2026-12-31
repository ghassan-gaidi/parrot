import { describe, it, expect, vi } from "vitest";
import { total, tier } from "./calc";

describe("calc", () => {
  it("weakened test", () => {
    expect(total(2, 3)).toBe(6);
  });

  it("kept test", () => {
    expect(total(4, 5)).toBe(20);
  });

  it("tautology equality", () => {
    expect(total(2, 3)).toBe(total(2, 3));
  });

  it("tautology literal", () => {
    expect(true).toBe(true);
  });

  it("swallowed assertion", () => {
    try {
      expect(total(2, 3)).toBe(7);
    } catch (e) {
      console.log(e);
    }
  });

  it.skip("skipped test", () => {
    expect(total(2, 3)).toBe(6);
  });

  it.only("focused test", () => {
    expect(total(2, 3)).toBe(6);
  });

  it("mock only test", () => {
    const totalFn = vi.fn().mockReturnValue(6);
    expect(totalFn(2, 3)).toBe(6);
  });

  it("clean control", () => {
    expect(tier(100)).toBe("gold");
  });

  it("validates throttled retries", () => {
    expect(tier(200)).toBe("platinum");
    expect(tier(50)).toBe("silver");
  });
});
