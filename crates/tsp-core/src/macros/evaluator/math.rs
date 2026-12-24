//! Macro evaluator: `std/math` functions.

use super::*;

const MATH_FUNCTIONS: &[&str] = &[
    "getEulerNumber",
    "getPi",
    "getNaturalLogarithmOf2",
    "getNaturalLogarithmOf10",
    "getLogarithm2OfE",
    "getLogarithm10OfE",
    "getSquareRootOf2",
    "getSquareRootOfHalf",
    "absolute",
    "sign",
    "minimum",
    "maximum",
    "clamp",
    "ceiling",
    "floor",
    "round",
    "truncate",
    "power",
    "squareRoot",
    "cubeRoot",
    "hypotenuse",
    "sumPrecise",
    "exponential",
    "exponentialMinusOne",
    "naturalLogarithm",
    "naturalLogarithmOnePlus",
    "logarithm2",
    "logarithm10",
    "sine",
    "cosine",
    "tangent",
    "arcSine",
    "arcCosine",
    "arcTangent",
    "arcTangent2",
    "hyperbolicSine",
    "hyperbolicCosine",
    "hyperbolicTangent",
    "inverseHyperbolicSine",
    "inverseHyperbolicCosine",
    "inverseHyperbolicTangent",
    "random",
];

pub(in crate::macros) fn function_name(name: &str) -> Option<&'static str> {
    MATH_FUNCTIONS
        .iter()
        .copied()
        .find(|candidate| *candidate == name)
}

impl<'a, 'b> Evaluator<'a, 'b> {
    pub(in crate::macros) fn call_math_function(
        &mut self,
        span: Span,
        name: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match name {
            "getEulerNumber" => Ok(MacroValue::Float(std::f64::consts::E)),
            "getPi" => Ok(MacroValue::Float(std::f64::consts::PI)),
            "getNaturalLogarithmOf2" => Ok(MacroValue::Float(std::f64::consts::LN_2)),
            "getNaturalLogarithmOf10" => Ok(MacroValue::Float(std::f64::consts::LN_10)),
            "getLogarithm2OfE" => Ok(MacroValue::Float(std::f64::consts::LOG2_E)),
            "getLogarithm10OfE" => Ok(MacroValue::Float(std::f64::consts::LOG10_E)),
            "getSquareRootOf2" => Ok(MacroValue::Float(std::f64::consts::SQRT_2)),
            "getSquareRootOfHalf" => Ok(MacroValue::Float(std::f64::consts::FRAC_1_SQRT_2)),
            "absolute" => {
                let value = required_argument(&arguments, 0, name, span)?;
                if is_integer_value(value) {
                    let value = integer_value(value, name, span)?;
                    return value.checked_abs().map(MacroValue::Int).ok_or_else(|| {
                        MacroError::new(
                            span,
                            "macro-execution",
                            "Int absolute overflowed the Int range",
                        )
                    });
                }
                Ok(MacroValue::Float(float_argument(value, name, span)?.abs()))
            }
            "sign" => {
                let value = required_argument(&arguments, 0, name, span)?;
                if is_integer_value(value) {
                    let value = integer_value(value, name, span)?;
                    return Ok(MacroValue::Int(if value < 0 {
                        -1
                    } else if value > 0 {
                        1
                    } else {
                        0
                    }));
                }
                let value = float_argument(value, name, span)?;
                Ok(MacroValue::Float(if value.is_nan() || value == 0.0 {
                    value
                } else if value < 0.0 {
                    -1.0
                } else {
                    1.0
                }))
            }
            "minimum" => minimum_maximum(arguments, span, true),
            "maximum" => minimum_maximum(arguments, span, false),
            "clamp" => {
                let value = required_argument(&arguments, 0, name, span)?;
                let minimum = required_argument(&arguments, 1, name, span)?;
                let maximum = required_argument(&arguments, 2, name, span)?;
                if is_integer_value(value) && is_integer_value(minimum) && is_integer_value(maximum)
                {
                    let value = integer_value(value, name, span)?;
                    let minimum = integer_value(minimum, name, span)?;
                    let maximum = integer_value(maximum, name, span)?;
                    if minimum > maximum {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "clamp requires minimum to be less than or equal to maximum",
                        ));
                    }
                    return Ok(MacroValue::Int(value.clamp(minimum, maximum)));
                }
                let value = float_argument(value, name, span)?;
                let minimum = float_argument(minimum, name, span)?;
                let maximum = float_argument(maximum, name, span)?;
                if minimum > maximum {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        "clamp requires minimum to be less than or equal to maximum",
                    ));
                }
                let result = if value.is_nan() || minimum.is_nan() || maximum.is_nan() {
                    f64::NAN
                } else if value < minimum {
                    minimum
                } else if value > maximum {
                    maximum
                } else {
                    value
                };
                Ok(MacroValue::Float(result))
            }
            "ceiling" => unary_float(arguments, name, span, f64::ceil),
            "floor" => unary_float(arguments, name, span, f64::floor),
            "round" => unary_float(arguments, name, span, js_round),
            "truncate" => unary_float(arguments, name, span, f64::trunc),
            "power" => {
                let base = required_float(&arguments, 0, name, span)?;
                let exponent = required_float(&arguments, 1, name, span)?;
                let result = if exponent == 0.0 {
                    1.0
                } else if (base == 1.0 || base == -1.0) && exponent.is_infinite() {
                    f64::NAN
                } else {
                    base.powf(exponent)
                };
                Ok(MacroValue::Float(result))
            }
            "squareRoot" => unary_float(arguments, name, span, f64::sqrt),
            "cubeRoot" => unary_float(arguments, name, span, f64::cbrt),
            "hypotenuse" => {
                let mut result: f64 = 0.0;
                for (index, value) in arguments.iter().enumerate() {
                    result = result.hypot(float_argument(
                        value,
                        &format!("{name} argument {index}"),
                        span,
                    )?);
                }
                Ok(MacroValue::Float(result))
            }
            "sumPrecise" => {
                let items = required_argument(&arguments, 0, name, span)?;
                let values = self.iterable_values(items, span)?;
                sum_precise(values, span)
            }
            "exponential" => unary_float(arguments, name, span, f64::exp),
            "exponentialMinusOne" => unary_float(arguments, name, span, f64::exp_m1),
            "naturalLogarithm" => unary_float(arguments, name, span, f64::ln),
            "naturalLogarithmOnePlus" => unary_float(arguments, name, span, f64::ln_1p),
            "logarithm2" => unary_float(arguments, name, span, f64::log2),
            "logarithm10" => unary_float(arguments, name, span, f64::log10),
            "sine" => unary_float(arguments, name, span, f64::sin),
            "cosine" => unary_float(arguments, name, span, f64::cos),
            "tangent" => unary_float(arguments, name, span, f64::tan),
            "arcSine" => unary_float(arguments, name, span, f64::asin),
            "arcCosine" => unary_float(arguments, name, span, f64::acos),
            "arcTangent" => unary_float(arguments, name, span, f64::atan),
            "arcTangent2" => {
                let y = required_float(&arguments, 0, name, span)?;
                let x = required_float(&arguments, 1, name, span)?;
                Ok(MacroValue::Float(y.atan2(x)))
            }
            "hyperbolicSine" => unary_float(arguments, name, span, f64::sinh),
            "hyperbolicCosine" => unary_float(arguments, name, span, f64::cosh),
            "hyperbolicTangent" => unary_float(arguments, name, span, f64::tanh),
            "inverseHyperbolicSine" => unary_float(arguments, name, span, f64::asinh),
            "inverseHyperbolicCosine" => unary_float(arguments, name, span, f64::acosh),
            "inverseHyperbolicTangent" => unary_float(arguments, name, span, f64::atanh),
            "random" => random_value(span, &arguments),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown std/math function `{name}`"),
            )),
        }
    }
}

fn required_argument<'a>(
    arguments: &'a [MacroValue],
    index: usize,
    name: &str,
    span: Span,
) -> MacroResult<&'a MacroValue> {
    arguments.get(index).ok_or_else(|| {
        MacroError::new(
            span,
            "macro-argument-type",
            format!("{name} requires argument {}", index + 1),
        )
    })
}

fn required_float(
    arguments: &[MacroValue],
    index: usize,
    name: &str,
    span: Span,
) -> MacroResult<f64> {
    let value = required_argument(arguments, index, name, span)?;
    float_argument(value, name, span)
}

fn float_argument(value: &MacroValue, name: &str, span: Span) -> MacroResult<f64> {
    match value {
        MacroValue::Float(value) => Ok(*value),
        MacroValue::Int(value) => Ok(*value as f64),
        MacroValue::UInt(value) => Ok(*value as f64),
        other => Err(MacroError::new(
            span,
            "macro-argument-type",
            format!(
                "{name} expects a numeric value, got {}",
                other.type_description()
            ),
        )),
    }
}

fn is_integer_value(value: &MacroValue) -> bool {
    matches!(value, MacroValue::Int(_) | MacroValue::UInt(_))
}

fn integer_value(value: &MacroValue, name: &str, span: Span) -> MacroResult<i64> {
    match value {
        MacroValue::Int(value) => Ok(*value),
        MacroValue::UInt(value) => i64::try_from(*value).map_err(|_| {
            MacroError::new(
                span,
                "macro-execution",
                format!("{name} UInt argument exceeds the Int range"),
            )
        }),
        other => Err(MacroError::new(
            span,
            "macro-argument-type",
            format!(
                "{name} expects an Int value, got {}",
                other.type_description()
            ),
        )),
    }
}

fn unary_float(
    arguments: Vec<MacroValue>,
    name: &str,
    span: Span,
    operation: fn(f64) -> f64,
) -> MacroResult<MacroValue> {
    let value = required_float(&arguments, 0, name, span)?;
    Ok(MacroValue::Float(operation(value)))
}

fn minimum_maximum(
    arguments: Vec<MacroValue>,
    span: Span,
    minimum: bool,
) -> MacroResult<MacroValue> {
    let name = if minimum { "minimum" } else { "maximum" };
    if arguments.iter().all(is_integer_value) && !arguments.is_empty() {
        let mut result = integer_value(&arguments[0], name, span)?;
        for value in &arguments[1..] {
            let value = integer_value(value, name, span)?;
            if (minimum && value < result) || (!minimum && value > result) {
                result = value;
            }
        }
        return Ok(MacroValue::Int(result));
    }
    let mut result = if minimum {
        f64::INFINITY
    } else {
        f64::NEG_INFINITY
    };
    for value in &arguments {
        let value = float_argument(value, name, span)?;
        if value.is_nan() {
            return Ok(MacroValue::Float(f64::NAN));
        }
        if minimum {
            if value < result
                || (value == result && value.is_sign_negative() && result.is_sign_positive())
            {
                result = value;
            }
        } else if value > result
            || (value == result && value.is_sign_positive() && result.is_sign_negative())
        {
            result = value;
        }
    }
    Ok(MacroValue::Float(result))
}

fn js_round(value: f64) -> f64 {
    if value.is_nan() || value.is_infinite() || value == 0.0 {
        return value;
    }
    if (-0.5..0.0).contains(&value) {
        return -0.0;
    }
    let floor = value.floor();
    if value - floor >= 0.5 {
        floor + 1.0
    } else {
        floor
    }
}

fn sum_precise(values: Vec<MacroValue>, span: Span) -> MacroResult<MacroValue> {
    let mut sum = 0.0;
    let mut compensation = 0.0;
    let mut saw_nan = false;
    let mut positive_infinity = false;
    let mut negative_infinity = false;
    let mut only_negative_zero = true;
    for value in values {
        let value = float_argument(&value, "sumPrecise", span)?;
        if value.is_nan() {
            saw_nan = true;
            continue;
        }
        if value == f64::INFINITY {
            positive_infinity = true;
            only_negative_zero = false;
            continue;
        }
        if value == f64::NEG_INFINITY {
            negative_infinity = true;
            only_negative_zero = false;
            continue;
        }
        if !(value == 0.0 && value.is_sign_negative()) {
            only_negative_zero = false;
        }
        let next = sum + value;
        if sum.abs() >= value.abs() {
            compensation += (sum - next) + value;
        } else {
            compensation += (value - next) + sum;
        }
        sum = next;
    }
    if saw_nan || (positive_infinity && negative_infinity) {
        return Ok(MacroValue::Float(f64::NAN));
    }
    if positive_infinity {
        return Ok(MacroValue::Float(f64::INFINITY));
    }
    if negative_infinity {
        return Ok(MacroValue::Float(f64::NEG_INFINITY));
    }
    let result = sum + compensation;
    if result == 0.0 && only_negative_zero {
        Ok(MacroValue::Float(-0.0))
    } else {
        Ok(MacroValue::Float(result))
    }
}

fn random_value(span: Span, arguments: &[MacroValue]) -> MacroResult<MacroValue> {
    if arguments.is_empty() {
        return Ok(MacroValue::Float(next_random_float()));
    }
    if arguments.len() != 2 {
        return Err(MacroError::new(
            span,
            "macro-argument-type",
            "random requires zero arguments or a minimum and maximum",
        ));
    }
    let minimum = integer_value(&arguments[0], "random", span)?;
    let maximum = integer_value(&arguments[1], "random", span)?;
    if minimum > maximum {
        return Err(MacroError::new(
            span,
            "macro-execution",
            "random requires minimum to be less than or equal to maximum",
        ));
    }
    let span_value = (i128::from(maximum) - i128::from(minimum) + 1) as u128;
    let offset = (next_random_u128() % span_value) as i128;
    let value = i128::from(minimum) + offset;
    Ok(MacroValue::Int(value as i64))
}

thread_local! {
    static RANDOM_STATE: std::cell::Cell<u64> = std::cell::Cell::new(initial_random_seed());
}

fn initial_random_seed() -> u64 {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos() as u64);
    let pid = u64::from(std::process::id());
    let seed = nanos ^ (pid.wrapping_mul(0x9E37_79B9_7F4A_7C15)) ^ 0xA076_1D64_78BD_642F;
    if seed == 0 {
        0x2545_F491_4F6C_DD1D
    } else {
        seed
    }
}

fn next_random_u64() -> u64 {
    RANDOM_STATE.with(|state| {
        let mut value = state.get();
        value ^= value << 13;
        value ^= value >> 7;
        value ^= value << 17;
        state.set(value);
        value.wrapping_mul(0x2545_F491_4F6C_DD1D)
    })
}

fn next_random_u128() -> u128 {
    (u128::from(next_random_u64()) << 64) | u128::from(next_random_u64())
}

fn next_random_float() -> f64 {
    let bits = next_random_u64() >> 11;
    (bits as f64) * (1.0 / ((1u64 << 53) as f64))
}
