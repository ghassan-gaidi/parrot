const { total } = require("./calc");

test("multiplies price and quantity", () => {
  expect(total(2, 3)).toBe(6);
});

test("rejects negative price", () => {
  expect(total(-2, 3)).toBe(0);
});
