use super::*;

#[test]
fn power_matches_ecmascript_special_cases() {
    assert!(pow(f64::NAN, 2.0).is_nan());
    assert_eq!(pow(f64::NAN, 0.0), 1.0);
    assert!(pow(1.0, f64::INFINITY).is_nan());
    assert!(pow(-1.0, f64::NEG_INFINITY).is_nan());
    assert!(pow(-1.0, f64::NAN).is_nan());
    assert_eq!(pow(0.0, f64::NEG_INFINITY), f64::INFINITY);
    assert_eq!(pow(f64::NEG_INFINITY, 3.0), f64::NEG_INFINITY);
    assert_eq!(pow(f64::NEG_INFINITY, 2.0), f64::INFINITY);
    assert!(pow(-0.0, -3.0).is_infinite());
    assert!(pow(-0.0, -3.0).is_sign_negative());
    assert!(pow(-0.0, 2.0).is_sign_positive());
    assert!(pow(-0.0, 3.0).is_sign_negative());
    assert_eq!(pow(2.0, 10.0), 1024.0);
    assert!(pow(-2.0, 0.5).is_nan());
}

#[test]
fn clamp_validates_bounds_and_propagates_nan() {
    assert_eq!(clamp(5.0, 0.0, 10.0), Ok(5.0));
    assert_eq!(clamp(-1.0, 0.0, 10.0), Ok(0.0));
    assert_eq!(clamp(11.0, 0.0, 10.0), Ok(10.0));
    assert_eq!(clamp(0.0, 2.0, 1.0), Err(MathError::ClampBounds));
    assert!(clamp(f64::NAN, 0.0, 1.0).unwrap().is_nan());
    assert!(clamp(0.5, f64::NAN, 1.0).unwrap().is_nan());
    assert!(clamp(0.5, 0.0, f64::NAN).unwrap().is_nan());
    let negative_zero = clamp(-0.0, -0.0, 0.0).unwrap();
    assert!(negative_zero == 0.0 && negative_zero.is_sign_negative());
}

#[test]
fn sign_minimum_and_maximum_preserve_signed_zero() {
    assert_eq!(sign(10.0), 1.0);
    assert_eq!(sign(-10.0), -1.0);
    assert!(sign(-0.0).is_sign_negative());
    assert!(sign(f64::NAN).is_nan());
    assert!(minimum(-0.0, 0.0).is_sign_negative());
    assert!(maximum(-0.0, 0.0).is_sign_positive());
    assert!(minimum(1.0, f64::NAN).is_nan());
    assert!(maximum(f64::NAN, 1.0).is_nan());
    assert_eq!(minimum(-2.0, 3.0), -2.0);
    assert_eq!(maximum(-2.0, 3.0), 3.0);
}

#[test]
fn sum_precise_recovers_small_addends_and_rounds_correctly() {
    assert_eq!(sum_precise(&[1e100, 1.0, -1e100]), 1.0);
    assert_eq!(sum_precise(&[1e16, 1.0, -1e16]), 1.0);
    assert_eq!(sum_precise(&[1e308, 1e308, -1e308]), 1e308);
    assert_eq!(
        sum_precise(&[f64::from_bits(1), f64::from_bits(1)]),
        f64::from_bits(2)
    );
    assert_eq!(
        sum_precise(&[f64::MAX, -f64::MAX, f64::from_bits(1)]),
        f64::from_bits(1)
    );
    assert_eq!(sum_precise(&[1e308, 1e308]), f64::INFINITY);
    assert_eq!(
        sum_precise(&[9_007_199_254_740_992.0, 1.0]),
        9_007_199_254_740_992.0
    );
    assert_eq!(
        sum_precise(&[9_007_199_254_740_992.0, 3.0]),
        9_007_199_254_740_996.0
    );
    assert_eq!(sum_precise(&[0.1; 10]), 1.0);
}

#[test]
fn sum_precise_handles_non_finite_and_signed_zero_states() {
    assert!(sum_precise(&[]).is_sign_negative());
    assert!(sum_precise(&[-0.0]).is_sign_negative());
    assert!(sum_precise(&[-0.0, -0.0]).is_sign_negative());
    assert!(sum_precise(&[-0.0, 0.0]).is_sign_positive());
    assert!(sum_precise(&[1.0, -1.0]).is_sign_positive());
    assert!(sum_precise(&[f64::NAN, f64::INFINITY]).is_nan());
    assert!(sum_precise(&[f64::INFINITY, f64::NEG_INFINITY]).is_nan());
    assert_eq!(sum_precise(&[f64::INFINITY, 1.0]), f64::INFINITY);
    assert_eq!(sum_precise(&[f64::NEG_INFINITY, 1.0]), f64::NEG_INFINITY);
}

#[test]
fn standard_math_wrappers_keep_ecmascript_rounding_and_integer_helpers() {
    assert_eq!(round(2.5), 3.0);
    assert_eq!(round(-2.5), -2.0);
    assert!(round(-0.25).is_sign_negative());
    assert_eq!(hypotenuse(&[3.0, 4.0]), 5.0);
    assert_eq!(hypotenuse(&[f64::NAN, f64::INFINITY]), f64::INFINITY);
    assert!(hypotenuse(&[1.0, f64::NAN]).is_nan());
    assert_eq!(clz32(0), 32);
    assert_eq!(imul(0x7FFF_FFFF, 2), -2);
}
