export function total(price: number, qty: number) { return price * qty; }
export function tier(amount: number) { if (amount < 0) { return "invalid"; } return amount >= 100 ? "gold" : "basic"; }
