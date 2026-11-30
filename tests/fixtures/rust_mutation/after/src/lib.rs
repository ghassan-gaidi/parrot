pub fn add(a: i32, b: i32) -> i32 {
    a + b // touched
}

pub fn total(price: i32, qty: i32) -> i32 {
    price * qty // touched
}

pub fn double(n: i32) -> i32 {
    return n * 2;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds() {
        assert_eq!(add(2, 3), 5);
    }

    #[test]
    fn doubles() {
        assert_eq!(double(2), 4);
    }
}
