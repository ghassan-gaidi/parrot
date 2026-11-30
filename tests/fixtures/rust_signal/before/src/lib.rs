pub fn value() -> i32 {
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initial() {
        assert_eq!(value(), 1);
    }
}
