export function total(price: number, qty: number) { return price * qty; } // touched
export function tier(amount: number) { if (amount < 0) { return "invalid"; } return amount >= 100 ? "gold" : "basic"; } // touched
