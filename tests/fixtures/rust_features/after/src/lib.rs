pub fn add(a: i32, b: i32) -> i32 {
    a + b // touched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_zero() {
        assert_eq!(add(0, 0), 0);
    }
}

#[cfg(all(test, feature = "extra"))]
mod extra_tests {
    use super::*;

    #[test]
    fn adds_positive() {
        assert_eq!(add(2, 3), 5);
    }
}
