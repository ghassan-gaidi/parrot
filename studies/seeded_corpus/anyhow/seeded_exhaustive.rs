use anyhow::seeded_tier;

#[test]
fn negative_is_zero() {
    assert_eq!(seeded_tier(-1), 0);
}

#[test]
fn zero_is_one() {
    assert_eq!(seeded_tier(0), 1);
}

#[test]
fn just_below_mid_is_one() {
    assert_eq!(seeded_tier(49), 1);
}

#[test]
fn mid_is_five() {
    assert_eq!(seeded_tier(50), 5);
}

#[test]
fn just_below_high_is_five() {
    assert_eq!(seeded_tier(99), 5);
}

#[test]
fn high_is_ten() {
    assert_eq!(seeded_tier(100), 10);
}
