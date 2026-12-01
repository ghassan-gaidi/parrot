import { describe, it, expect, vi } from "vitest";
import { add, subtotal } from "./calc";

describe("calc", () => {
  it("exercises without asserting", () => {
    add(1, 2);
  });

  it("checks existence only", () => {
    expect(add(1, 2)).toBeDefined();
  });

  it("mocks away the system under test", () => {
    const add = vi.fn().mockReturnValue(3);
    expect(add(1, 2)).toBe(3);
  });

  it("mirrors the implementation", () => {
    const price = 2;
    const qty = 3;
    expect(subtotal(price, qty)).toBe(price * qty);
  });

  it("accepts an inline snapshot", () => {
    expect(add(1, 2)).toMatchInlineSnapshot(`3`);
  });

  it("asserts the thrown message", () => {
    expect(() => add("a" as unknown as number, 1)).toThrow("not a number");
  });

  it("asserts an independent expectation", () => {
    expect(add(2, 2)).toBe(4);
    expect(subtotal(2, 3)).toBe(6);
  });
});
