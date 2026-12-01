export function tier(amount: number): number {
  if (amount < 0) {
    return 0;
  }
  if (amount >= 100) {
    return 10;
  }
  if (amount >= 50) {
    return 5;
  }
  return 1;
}
