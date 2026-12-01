pub fn add(a: i32, b: i32) -> i32 {
    a + b // touched
}

pub fn total(price: i32, qty: i32) -> i32 {
    price * qty // touched
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_assertion() {
        add(1, 2);
    }

    #[test]
    fn defined_only() {
        let found = Some(3);
        assert!(found.is_some());
    }

    #[test]
    fn mirror() {
        let a = 1;
        let b = 2;
        assert_eq!(add(a, b), a + b);
    }

    #[test]
    fn clean() {
        assert_eq!(add(2, 2), 4);
    }

    fn assert_sums_to(actual: i32, expected: i32) {
        assert_eq!(actual, expected);
    }

    #[test]
    fn helper_assertion() {
        assert_sums_to(add(1, 2), 3);
    }

    #[test]
    #[should_panic(expected = "attempt to add with overflow")]
    fn panic_with_message() {
        let _ = add(i32::MAX, 1);
    }
}
