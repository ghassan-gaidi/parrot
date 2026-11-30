pub fn add(a: i32, b: i32) -> i32 {
    a + b
}

pub fn total(price: i32, qty: i32) -> i32 {
    price * qty
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        assert_eq!(add(2, 3), 5);
    }
}
