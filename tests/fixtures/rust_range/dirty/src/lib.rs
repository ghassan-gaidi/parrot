pub fn value() -> i32 {
    2 // dirty worktree
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn head_expectation() {
        assert_eq!(value(), 2);
    }

    #[test]
    fn dirty_expectation() {
        assert_eq!(value(), 99);
    }
}
