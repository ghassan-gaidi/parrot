import { expect, it } from "vitest";
import { tier } from "../src/seeded";

it("zero", () => {
  expect(tier(0)).toBe(1);
});

it("high is positive", () => {
  expect(tier(120)).toBeGreaterThan(0);
});

it("mid without assertion", () => {
  tier(50);
});
