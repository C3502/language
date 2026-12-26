//! ECMAScript-compatible floating-point math helpers.

mod sum;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathError {
    ClampBounds,
}

fn is_odd_integer(value: f64) -> bool {
    value.is_finite() && value.fract() == 0.0 && (value.abs() % 2.0) == 1.0
}

/// ECMAScript `Number::exponentiate` (`**` / `Math.pow`).
pub fn pow(base: f64, exponent: f64) -> f64 {
    if exponent.is_nan() {
        return f64::NAN;
    }
    if exponent == 0.0 {
        return 1.0;
    }
    if base.is_nan() {
        return f64::NAN;
    }
    if base.abs() == 1.0 && exponent.is_infinite() {
        return f64::NAN;
    }
    if base.is_infinite() {
        if exponent > 0.0 {
            return if base.is_sign_negative() && is_odd_integer(exponent) {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            };
        }
        return if base.is_sign_negative() && is_odd_integer(exponent) {
            -0.0
        } else {
            0.0
        };
    }
    if base == 0.0 {
        if exponent > 0.0 {
            return if base.is_sign_negative() && is_odd_integer(exponent) {
                -0.0
            } else {
                0.0
            };
        }
        return if base.is_sign_negative() && is_odd_integer(exponent) {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        };
    }
    base.powf(exponent)
}

pub fn minimum(left: f64, right: f64) -> f64 {
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_negative() || right.is_sign_negative() {
            -0.0
        } else {
            0.0
        };
    }
    if left < right {
        left
    } else {
        right
    }
}

pub fn maximum(left: f64, right: f64) -> f64 {
    if left.is_nan() || right.is_nan() {
        return f64::NAN;
    }
    if left == 0.0 && right == 0.0 {
        return if left.is_sign_positive() || right.is_sign_positive() {
            0.0
        } else {
            -0.0
        };
    }
    if left > right {
        left
    } else {
        right
    }
}

pub fn sign(value: f64) -> f64 {
    if value.is_nan() || value == 0.0 {
        value
    } else if value < 0.0 {
        -1.0
    } else {
        1.0
    }
}

/// Clamps with checked bounds, NaN propagation, and signed-zero ordering.
pub fn clamp(value: f64, lower: f64, upper: f64) -> Result<f64, MathError> {
    if lower > upper {
        return Err(MathError::ClampBounds);
    }
    if value.is_nan() || lower.is_nan() || upper.is_nan() {
        return Ok(f64::NAN);
    }
    Ok(maximum(lower, minimum(upper, value)))
}

pub fn round(value: f64) -> f64 {
    if !value.is_finite() || value == 0.0 {
        return value;
    }
    let base = value.floor();
    let rounded = if value - base >= 0.5 {
        base + 1.0
    } else {
        base
    };
    if rounded == 0.0 && value < 0.0 {
        -0.0
    } else {
        rounded
    }
}

pub fn floor(value: f64) -> f64 {
    value.floor()
}

pub fn ceiling(value: f64) -> f64 {
    value.ceil()
}

pub fn truncate(value: f64) -> f64 {
    value.trunc()
}

pub fn absolute(value: f64) -> f64 {
    value.abs()
}

pub fn square_root(value: f64) -> f64 {
    value.sqrt()
}

pub fn cube_root(value: f64) -> f64 {
    value.cbrt()
}

pub fn exponential(value: f64) -> f64 {
    value.exp()
}

pub fn exponential_minus_one(value: f64) -> f64 {
    value.exp_m1()
}

pub fn natural_logarithm(value: f64) -> f64 {
    value.ln()
}

pub fn natural_logarithm_one_plus(value: f64) -> f64 {
    value.ln_1p()
}

pub fn logarithm2(value: f64) -> f64 {
    value.log2()
}

pub fn logarithm10(value: f64) -> f64 {
    value.log10()
}

pub fn sine(value: f64) -> f64 {
    value.sin()
}

pub fn cosine(value: f64) -> f64 {
    value.cos()
}

pub fn tangent(value: f64) -> f64 {
    value.tan()
}

pub fn arc_sine(value: f64) -> f64 {
    value.asin()
}

pub fn arc_cosine(value: f64) -> f64 {
    value.acos()
}

pub fn arc_tangent(value: f64) -> f64 {
    value.atan()
}

pub fn arc_tangent2(y: f64, x: f64) -> f64 {
    y.atan2(x)
}

pub fn hyperbolic_sine(value: f64) -> f64 {
    value.sinh()
}

pub fn hyperbolic_cosine(value: f64) -> f64 {
    value.cosh()
}

pub fn hyperbolic_tangent(value: f64) -> f64 {
    value.tanh()
}

pub fn inverse_hyperbolic_sine(value: f64) -> f64 {
    value.asinh()
}

pub fn inverse_hyperbolic_cosine(value: f64) -> f64 {
    value.acosh()
}

pub fn inverse_hyperbolic_tangent(value: f64) -> f64 {
    value.atanh()
}

pub fn remainder(left: f64, right: f64) -> f64 {
    left % right
}

pub fn hypotenuse(values: &[f64]) -> f64 {
    let mut sum: f64 = 0.0;
    let mut has_infinity = false;
    let mut has_nan = false;
    for &value in values {
        if value.is_infinite() {
            has_infinity = true;
        } else if value.is_nan() {
            has_nan = true;
        } else {
            sum = sum.hypot(value);
        }
    }
    if has_infinity {
        f64::INFINITY
    } else if has_nan {
        f64::NAN
    } else {
        sum
    }
}

pub fn clz32(value: i64) -> i64 {
    i64::from((value as u32).leading_zeros())
}

pub fn imul(left: i64, right: i64) -> i64 {
    i64::from((left as u32).wrapping_mul(right as u32) as i32)
}

pub use sum::sum_precise;

#[cfg(test)]
mod tests;
