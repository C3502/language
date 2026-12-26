//! Formatting for TSP's signed 64-bit integers.

/// Formats a signed integer in a radix from 2 through 36.
pub fn to_string_radix(value: i64, radix: i64) -> Option<String> {
    if !(2..=36).contains(&radix) {
        return None;
    }
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let radix = radix as u64;
    let mut magnitude = value.unsigned_abs();
    let mut digits = [0u8; 65];
    let mut start = digits.len();
    loop {
        start -= 1;
        digits[start] = DIGITS[(magnitude % radix) as usize];
        magnitude /= radix;
        if magnitude == 0 {
            break;
        }
    }
    if value < 0 {
        start -= 1;
        digits[start] = b'-';
    }
    Some(
        std::str::from_utf8(&digits[start..])
            .expect("ASCII digits")
            .to_owned(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn radix_formatting_preserves_int64_extremes() {
        assert_eq!(
            to_string_radix(i64::MIN, 16).as_deref(),
            Some("-8000000000000000")
        );
        assert_eq!(
            to_string_radix(i64::MAX, 36).as_deref(),
            Some("1y2p0ij32e8e7")
        );
        assert_eq!(to_string_radix(0, 2).as_deref(), Some("0"));
        assert_eq!(to_string_radix(1, 37), None);
    }
}
