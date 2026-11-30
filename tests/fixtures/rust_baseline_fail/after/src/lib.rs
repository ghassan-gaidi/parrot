pub fn add(a: i32, b: i32) -> i32 {
    a + b - 0 // touched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn broken_expectation() {
        assert_eq!(add(1, 1), 3);
    }
}
