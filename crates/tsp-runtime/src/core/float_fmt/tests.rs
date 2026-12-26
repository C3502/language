use super::*;

#[test]
fn min_value_and_shortest_decimal_formatting_match_ecmascript() {
    assert_eq!(MIN_VALUE, 5e-324);
    assert_eq!(to_string(MIN_VALUE), "5e-324");
    assert_eq!(to_string(0.0), "0");
    assert_eq!(to_string(-0.0), "0");
    assert_eq!(to_string(f64::NAN), "NaN");
    assert_eq!(to_string(f64::INFINITY), "Infinity");
    assert_eq!(to_string(f64::NEG_INFINITY), "-Infinity");
    assert_eq!(to_string(1e20), "100000000000000000000");
    assert_eq!(to_string(1e21), "1e+21");
    assert_eq!(to_string(1e-6), "0.000001");
    assert_eq!(to_string(1e-7), "1e-7");
    assert_eq!(to_string(-123.5), "-123.5");
}

#[test]
fn to_fixed_uses_exact_binary_value_and_magnitude_half_up() {
    assert_eq!(to_fixed(2.5, 0), Ok("3".to_string()));
    assert_eq!(to_fixed(-2.5, 0), Ok("-3".to_string()));
    assert_eq!(to_fixed(1.25, 1), Ok("1.3".to_string()));
    assert_eq!(to_fixed(1.005, 2), Ok("1.00".to_string()));
    assert_eq!(to_fixed(0.06, 1), Ok("0.1".to_string()));
    assert_eq!(to_fixed(-0.0, 2), Ok("0.00".to_string()));
    assert_eq!(to_fixed(-0.0001, 2), Ok("-0.00".to_string()));
    assert_eq!(
        to_fixed(1e20, 2),
        Ok("100000000000000000000.00".to_string())
    );
    assert_eq!(to_fixed(1e21, 2), Ok("1e+21".to_string()));
    assert_eq!(to_fixed(f64::INFINITY, 2), Ok("Infinity".to_string()));
    assert_eq!(
        to_fixed(f64::NAN, 101),
        Err(FloatFormatError::DigitsOutOfRange)
    );
}

#[test]
fn exponential_and_precision_formatting_cover_omission_and_rounding() {
    assert_eq!(to_exponential(1.25, None), Ok("1.25e+0".to_string()));
    assert_eq!(to_exponential(1.25, Some(0)), Ok("1e+0".to_string()));
    assert_eq!(to_exponential(1.25, Some(1)), Ok("1.3e+0".to_string()));
    assert_eq!(to_exponential(1.005, Some(2)), Ok("1.00e+0".to_string()));
    assert_eq!(to_exponential(999.9, Some(2)), Ok("1.00e+3".to_string()));
    assert_eq!(to_exponential(100.0, None), Ok("1e+2".to_string()));
    assert_eq!(to_exponential(-0.0001, Some(2)), Ok("-1.00e-4".to_string()));
    assert_eq!(to_exponential(-0.0, Some(2)), Ok("0.00e+0".to_string()));
    assert_eq!(to_exponential(0.0, None), Ok("0e+0".to_string()));

    assert_eq!(to_precision(123.456, Some(5)), Ok("123.46".to_string()));
    assert_eq!(to_precision(123.456, Some(2)), Ok("1.2e+2".to_string()));
    assert_eq!(to_precision(999.9, Some(3)), Ok("1.00e+3".to_string()));
    assert_eq!(to_precision(0.0, Some(3)), Ok("0.00".to_string()));
    assert_eq!(to_precision(-0.0, Some(3)), Ok("0.00".to_string()));
    assert_eq!(to_precision(8.5, Some(1)), Ok("9".to_string()));
    assert_eq!(to_precision(9.5, Some(1)), Ok("1e+1".to_string()));
    assert_eq!(to_precision(-8.5, Some(1)), Ok("-9".to_string()));
    assert_eq!(to_precision(1e-7, Some(2)), Ok("1.0e-7".to_string()));
    assert_eq!(to_precision(0.00012345, Some(2)), Ok("0.00012".to_string()));
    assert_eq!(
        to_precision(0.000012345, Some(3)),
        Ok("0.0000123".to_string())
    );
    assert_eq!(
        to_precision(123.456, Some(0)),
        Err(FloatFormatError::PrecisionOutOfRange)
    );
}

#[test]
fn radix_formatting_matches_v8_examples() {
    assert_eq!(to_string_radix(255.0, 16), Ok("ff".to_string()));
    assert_eq!(to_string_radix(255.0, 2), Ok("11111111".to_string()));
    assert_eq!(to_string_radix(1.1, 16), Ok("1.199999999999a".to_string()));
    assert_eq!(to_string_radix(123.456, 36), Ok("3f.gez4w97ry".to_string()));
    assert_eq!(
        to_string_radix(9_007_199_254_740_992.0, 16),
        Ok("20000000000000".to_string())
    );
    assert_eq!(
        to_string_radix(1e21, 16),
        Ok("3635c9adc5dea00000".to_string())
    );
    assert_eq!(to_string_radix(0.5, 2), Ok("0.1".to_string()));
    assert_eq!(to_string_radix(-255.0, 16), Ok("-ff".to_string()));
    assert_eq!(to_string_radix(-0.0, 2), Ok("0".to_string()));
    assert_eq!(to_string_radix(f64::NAN, 16), Ok("NaN".to_string()));
    assert_eq!(
        to_string_radix(f64::NAN, 1),
        Err(FloatFormatError::RadixOutOfRange)
    );
    assert_eq!(
        to_string_radix(f64::INFINITY, 37),
        Err(FloatFormatError::RadixOutOfRange)
    );
}

#[test]
fn radix_formatting_handles_radix_two_min_subnormal() {
    let result = to_string_radix(MIN_VALUE, 2).unwrap();
    assert!(result.starts_with("0."));
    assert!(result.ends_with('1'));
    assert_eq!(result.len(), 2 + 1074);
    assert_eq!(result.matches('1').count(), 1);
}
