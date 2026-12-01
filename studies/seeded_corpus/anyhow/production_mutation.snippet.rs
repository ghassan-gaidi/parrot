
/// Seeded production function used by the Parrot precision study.
#[doc(hidden)]
pub fn seeded_tier(amount: i64) -> i64 {
    if amount < 0 {
        return 0;
    }
    if amount >= 100 {
        return 10;
    }
    if amount >= 50 {
        return 5;
    }
    1
}
