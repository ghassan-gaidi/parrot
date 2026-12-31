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
});
