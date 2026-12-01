import { expect, it } from "vitest";
import { tier } from "../src/seeded";

it("negative", () => {
  expect(tier(-1)).toBe(0);
});

it("zero", () => {
  expect(tier(0)).toBe(1);
});

it("just below mid", () => {
  expect(tier(49)).toBe(1);
});

it("mid", () => {
  expect(tier(50)).toBe(5);
});

it("just below high", () => {
  expect(tier(99)).toBe(5);
});

it("high", () => {
  expect(tier(100)).toBe(10);
});
