
/// Seeded production function used by the Parrot precision study.
#[doc(hidden)]
pub fn seeded_subtotal(price: i64, qty: i64) -> i64 {
    price * qty
}

/// Seeded production function used by the Parrot precision study.
#[doc(hidden)]
pub fn seeded_classify(value: i64) -> &'static str {
    if value < 0 {
        return "negative";
    }
    "non-negative"
}

/// Seeded production function used by the Parrot precision study.
#[doc(hidden)]
pub fn seeded_parse(value: &str) -> Result<i64, String> {
    if value.is_empty() {
        return Err("empty".to_string());
    }
    Ok(value.len() as i64)
}
