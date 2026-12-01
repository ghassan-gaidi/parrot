export function subtotal(price: number, qty: number): number {
  return price * qty;
}

export function classify(value: number): string {
  if (value < 0) return "negative";
  return "non-negative";
}

export function parse(value: string): number {
  if (value === "") throw new Error("empty");
  return value.length;
}
