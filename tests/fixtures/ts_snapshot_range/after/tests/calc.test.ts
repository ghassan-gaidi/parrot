import { add, label } from "../src/calc";

test("adds", () => {
    expect(add(1, 2)).toBe(3);
});

test("label snapshot", () => {
    expect(label()).toMatchSnapshot();
});

test("inline snapshot", () => {
    expect(add(2, 3)).toMatchInlineSnapshot(`5`);
});
