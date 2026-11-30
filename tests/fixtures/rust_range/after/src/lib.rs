pub fn value() -> i32 {
    2 // touched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_expectation() {
        assert_eq!(value(), 2);
    }
}
