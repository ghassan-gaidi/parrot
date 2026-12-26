function total(price, qty) {
  if (price < 0) {
    return 0;
  }
  return price * qty;
}
module.exports = { total };
