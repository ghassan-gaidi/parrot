// Seeded static corpus. Expected to be reported: names starting with `weak_`.
// Expected to stay clean: names starting with `strong_`.
use anyhow::{seeded_classify, seeded_parse, seeded_subtotal};

#[allow(unused_macros)]
macro_rules! assert_snapshot {
    ($($tt:tt)*) => {};
}

fn assert_sums_to(actual: i64, expected: i64) {
    assert_eq!(actual, expected);
}

#[test]
fn weak_par001_call_only() {
    let _ = seeded_subtotal(2, 3);
}

#[test]
fn weak_par001_call_only_two() {
    let _ = seeded_classify(1);
}

#[test]
#[should_panic]
fn weak_par001_raises_only() {
    let _ = seeded_parse("");
}

#[test]
fn weak_par002_is_ok() {
    assert!(seeded_parse("ab").is_ok());
}

#[test]
fn weak_par002_is_none() {
    assert!(seeded_parse("ab").is_none());
}

#[test]
fn weak_par004_mirror() {
    let price = 2;
    let qty = 3;
    assert_eq!(seeded_subtotal(price, qty), price * qty);
}

#[test]
fn weak_par005_snapshot() {
    assert_snapshot!(seeded_classify(1));
}

#[test]
fn strong_equality() {
    assert_eq!(seeded_subtotal(2, 3), 6);
}

#[test]
fn strong_comparison() {
    assert!(seeded_subtotal(2, 3) > 0);
}

#[test]
fn strong_helper_assertion() {
    assert_sums_to(seeded_subtotal(2, 3), 6);
}

#[test]
#[should_panic(expected = "empty")]
fn strong_pinned_panic() {
    let _ = seeded_parse("").unwrap();
}

#[test]
fn strong_equality_on_classification() {
    assert_eq!(seeded_classify(-1), "negative");
    assert_eq!(seeded_classify(1), "non-negative");
}

#[test]
fn strong_error_value() {
    assert_eq!(seeded_parse("").unwrap_err(), "empty".to_string());
}
