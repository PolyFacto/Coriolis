//! Counters that wrap around: step numbers and intent numbers.

/// Whether number `a` of a wrapping counter comes after number `b`: it is
/// when it is less than half the range ahead of it.
#[must_use]
pub fn is_later(a: u32, b: u32) -> bool {
    a != b && a.wrapping_sub(b) < u32::MAX / 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_compared_across_their_wrap_around() {
        assert!(is_later(5, 4));
        assert!(!is_later(4, 5));
        assert!(!is_later(4, 4));
        assert!(is_later(2, u32::MAX - 1));
        assert!(!is_later(u32::MAX - 1, 2));
    }
}
