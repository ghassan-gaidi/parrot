use anyhow::seeded_tier;

#[test]
fn zero_is_one() {
    assert_eq!(seeded_tier(0), 1);
}

#[test]
fn high_is_positive() {
    assert!(seeded_tier(120) > 0);
}

#[test]
fn mid_without_assertion() {
    let _ = seeded_tier(50);
}
