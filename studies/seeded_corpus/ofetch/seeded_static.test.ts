import { describe, it, expect, vi } from "vitest";
import * as seeded from "../src/seeded";
import { classify, parse, subtotal } from "../src/seeded";

function assertTotal(actual: number, expected: number) {
  expect(actual).toBe(expected);
}

describe("seeded static corpus", () => {
  it("weak par001 call only", () => {
    subtotal(2, 3);
  });

  it("weak par001 raises only", () => {
    expect(() => parse("")).toThrow();
  });

  it("weak par002 defined", () => {
    expect(subtotal(2, 3)).toBeDefined();
  });

  it("weak par002 truthy", () => {
    expect(classify(1)).toBeTruthy();
  });

  it("weak par002 length zero", () => {
    expect(classify(1)).toHaveLength(0);
  });

  it("weak par003 spy", () => {
    vi.spyOn(seeded, "classify").mockReturnValue("mocked");
    expect(classify(1)).toBe("mocked");
  });

  it("weak par004 mirror", () => {
    const price = 2;
    const qty = 3;
    expect(subtotal(price, qty)).toBe(price * qty);
  });

  it("weak par005 inline snapshot", () => {
    expect(subtotal(2, 3)).toMatchInlineSnapshot(`6`);
  });

  it("strong equality", () => {
    expect(subtotal(2, 3)).toBe(6);
  });

  it("strong thrown message", () => {
    expect(() => parse("")).toThrow("empty");
  });

  it("strong thrown regex", () => {
    expect(() => parse("")).toThrow(/empty/);
  });

  it("strong helper", () => {
    assertTotal(subtotal(2, 3), 6);
  });

  it("strong truthy plus equality", () => {
    const result = subtotal(2, 3);
    expect(result).toBeTruthy();
    expect(result).toBe(6);
  });

  it("strong general contains", () => {
    expect(classify(1)).toContain("non");
  });

  it("strong general greater", () => {
    expect(parse("abc")).toBeGreaterThan(0);
  });

  it("strong spy other object", () => {
    const spy = vi.spyOn(console, "log").mockImplementation(() => {});
    expect(subtotal(2, 3)).toBe(6);
    spy.mockRestore();
  });
});
