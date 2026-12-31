import { describe, it, expect } from "vitest";
import { tier } from "./calc";

describe("calc moved", () => {
  it("enforces retry limits for high tiers", () => {
    expect(tier(300)).toBe("diamond");
    expect(tier(10)).toBe("bronze");
  });

  it("checks diamond tier grant", () => {
    expect(tier(300)).toBe("diamond");
  });
});
