pub fn value() -> i32 {
    2 // touched
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn slow_head() {
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(value(), 2);
    }
}
