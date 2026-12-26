//! `std/math` constants/functions and legacy `Math` namespace dispatch.

use super::helpers::*;
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

impl Evaluator<'_> {
    pub(super) fn math_constant(
        &self,
        module: &str,
        name: &str,
        member: &str,
    ) -> Option<RuntimeValue> {
        let constant = match member {
            "PI" | "pi" | "getPi" => std::f64::consts::PI,
            "E" | "e" | "getE" | "getEulerNumber" => std::f64::consts::E,
            "LN2" | "getNaturalLogarithmOf2" => std::f64::consts::LN_2,
            "LN10" | "getNaturalLogarithmOf10" => std::f64::consts::LN_10,
            "LOG2E" | "getLogarithm2OfE" => std::f64::consts::LOG2_E,
            "LOG10E" | "getLogarithm10OfE" => std::f64::consts::LOG10_E,
            "SQRT2" | "getSquareRootOf2" => std::f64::consts::SQRT_2,
            "SQRT1_2" | "getSquareRootOfHalf" => std::f64::consts::FRAC_1_SQRT_2,
            _ => return None,
        };
        if name == "Math" || (module == "std/math" && name == member) {
            Some(RuntimeValue::Float(constant))
        } else {
            None
        }
    }

    pub(super) fn call_std_math(
        &mut self,
        name: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        let arg = |index: usize| -> EvalResult<NumericArg> { numeric_arg(&args, index, name) };
        let float_arg = |index: usize| -> EvalResult<f64> {
            numeric_arg(&args, index, name).map(NumericArg::as_float)
        };
        match name {
            "getE" | "getEulerNumber" => Ok(RuntimeValue::Float(std::f64::consts::E)),
            "getPi" => Ok(RuntimeValue::Float(std::f64::consts::PI)),
            "getNaturalLogarithmOf2" => Ok(RuntimeValue::Float(std::f64::consts::LN_2)),
            "getNaturalLogarithmOf10" => Ok(RuntimeValue::Float(std::f64::consts::LN_10)),
            "getLogarithm2OfE" => Ok(RuntimeValue::Float(std::f64::consts::LOG2_E)),
            "getLogarithm10OfE" => Ok(RuntimeValue::Float(std::f64::consts::LOG10_E)),
            "getSquareRootOf2" => Ok(RuntimeValue::Float(std::f64::consts::SQRT_2)),
            "getSquareRootOfHalf" => Ok(RuntimeValue::Float(std::f64::consts::FRAC_1_SQRT_2)),
            "absolute" | "abs" => match arg(0)? {
                NumericArg::Int(value) => {
                    value.checked_abs().map(RuntimeValue::Int).ok_or_else(|| {
                        Signal::Error(EvalError::Trap(
                            "Int absolute value overflows for the minimum Int".to_string(),
                        ))
                    })
                }
                NumericArg::Float(value) => Ok(RuntimeValue::Float(value.abs())),
            },
            "sign" => match arg(0)? {
                NumericArg::Int(value) => Ok(RuntimeValue::Int(value.signum())),
                NumericArg::Float(value) => {
                    let result = if value == 0.0 { value } else { value.signum() };
                    Ok(RuntimeValue::Float(result))
                }
            },
            "minimum" | "min" => self.math_minimum(args),
            "maximum" | "max" => self.math_maximum(args),
            "clamp" => {
                let value = arg(0)?;
                let minimum = arg(1)?;
                let maximum = arg(2)?;
                match (value, minimum, maximum) {
                    (NumericArg::Int(value), NumericArg::Int(min), NumericArg::Int(max)) => {
                        if min > max {
                            return Err(Signal::Error(EvalError::Trap(
                                "clamp minimum is greater than maximum".to_string(),
                            )));
                        }
                        Ok(RuntimeValue::Int(value.clamp(min, max)))
                    }
                    (value, min, max) => {
                        let (value, min, max) = (value.as_float(), min.as_float(), max.as_float());
                        if min > max {
                            return Err(Signal::Error(EvalError::Trap(
                                "clamp minimum is greater than maximum".to_string(),
                            )));
                        }
                        Ok(RuntimeValue::Float(float_maximum(
                            min,
                            float_minimum(max, value),
                        )))
                    }
                }
            }
            "ceiling" | "ceil" => Ok(RuntimeValue::Float(float_arg(0)?.ceil())),
            "floor" => Ok(RuntimeValue::Float(float_arg(0)?.floor())),
            "round" => Ok(RuntimeValue::Float(round_half_up(float_arg(0)?))),
            "truncate" | "trunc" => Ok(RuntimeValue::Float(float_arg(0)?.trunc())),
            "power" | "pow" => Ok(RuntimeValue::Float(float_arg(0)?.powf(float_arg(1)?))),
            "squareRoot" | "sqrt" => Ok(RuntimeValue::Float(float_arg(0)?.sqrt())),
            "cubeRoot" | "cbrt" => Ok(RuntimeValue::Float(float_arg(0)?.cbrt())),
            "hypotenuse" => {
                let mut total: f64 = 0.0;
                for index in 0..args.len() {
                    total = total.hypot(float_arg(index)?);
                }
                Ok(RuntimeValue::Float(total))
            }
            "sumPrecise" => {
                let items = sum_precise_items(args.first())?;
                Ok(RuntimeValue::Float(sum_precise(&items)))
            }
            "exponential" | "exp" => Ok(RuntimeValue::Float(float_arg(0)?.exp())),
            "exponentialMinusOne" => Ok(RuntimeValue::Float(float_arg(0)?.exp_m1())),
            "naturalLogarithm" | "log" => Ok(RuntimeValue::Float(float_arg(0)?.ln())),
            "naturalLogarithmOnePlus" => Ok(RuntimeValue::Float(float_arg(0)?.ln_1p())),
            "logarithm2" | "log2" => Ok(RuntimeValue::Float(float_arg(0)?.log2())),
            "logarithm10" | "log10" => Ok(RuntimeValue::Float(float_arg(0)?.log10())),
            "sine" | "sin" => Ok(RuntimeValue::Float(float_arg(0)?.sin())),
            "cosine" | "cos" => Ok(RuntimeValue::Float(float_arg(0)?.cos())),
            "tangent" | "tan" => Ok(RuntimeValue::Float(float_arg(0)?.tan())),
            "arcSine" | "asin" => Ok(RuntimeValue::Float(float_arg(0)?.asin())),
            "arcCosine" | "acos" => Ok(RuntimeValue::Float(float_arg(0)?.acos())),
            "arcTangent" | "atan" => Ok(RuntimeValue::Float(float_arg(0)?.atan())),
            "arcTangent2" | "atan2" => Ok(RuntimeValue::Float(float_arg(0)?.atan2(float_arg(1)?))),
            "hyperbolicSine" => Ok(RuntimeValue::Float(float_arg(0)?.sinh())),
            "hyperbolicCosine" => Ok(RuntimeValue::Float(float_arg(0)?.cosh())),
            "hyperbolicTangent" => Ok(RuntimeValue::Float(float_arg(0)?.tanh())),
            "inverseHyperbolicSine" => Ok(RuntimeValue::Float(float_arg(0)?.asinh())),
            "inverseHyperbolicCosine" => Ok(RuntimeValue::Float(float_arg(0)?.acosh())),
            "inverseHyperbolicTangent" => Ok(RuntimeValue::Float(float_arg(0)?.atanh())),
            "random" => self.math_random(&args),
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown Math function `{name}`"
            )))),
        }
    }

    pub(super) fn math_method(
        &mut self,
        _module: &str,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        self.call_std_math(method, args)
    }

    fn math_minimum(&mut self, args: Vec<RuntimeValue>) -> EvalResult<RuntimeValue> {
        if args.is_empty() {
            return Ok(RuntimeValue::Float(f64::INFINITY));
        }
        if args
            .iter()
            .all(|value| matches!(value, RuntimeValue::Int(_)))
        {
            let mut best = int_from_value(&args[0])?;
            for value in &args[1..] {
                best = best.min(int_from_value(value)?);
            }
            return Ok(RuntimeValue::Int(best));
        }
        let mut best = f64::INFINITY;
        for value in &args {
            let number = number_or_nan(value);
            best = float_minimum(best, number);
        }
        Ok(RuntimeValue::Float(best))
    }

    fn math_maximum(&mut self, args: Vec<RuntimeValue>) -> EvalResult<RuntimeValue> {
        if args.is_empty() {
            return Ok(RuntimeValue::Float(f64::NEG_INFINITY));
        }
        if args
            .iter()
            .all(|value| matches!(value, RuntimeValue::Int(_)))
        {
            let mut best = int_from_value(&args[0])?;
            for value in &args[1..] {
                best = best.max(int_from_value(value)?);
            }
            return Ok(RuntimeValue::Int(best));
        }
        let mut best = f64::NEG_INFINITY;
        for value in &args {
            let number = number_or_nan(value);
            best = float_maximum(best, number);
        }
        Ok(RuntimeValue::Float(best))
    }

    fn math_random(&mut self, args: &[RuntimeValue]) -> EvalResult<RuntimeValue> {
        if !self.capabilities.allow_time {
            return Err(Signal::Error(EvalError::CapabilityDenied("time")));
        }
        if args.len() < 2 {
            let sample = random_u128() as f64 / (u128::MAX as f64);
            return Ok(RuntimeValue::Float(sample.min(1.0 - f64::EPSILON)));
        }
        let minimum = int_from_value(&args[0])?;
        let maximum = int_from_value(&args[1])?;
        if minimum > maximum {
            return Err(Signal::Error(EvalError::Trap(
                "random minimum is greater than maximum".to_string(),
            )));
        }
        let span = (maximum as i128 - minimum as i128 + 1) as u128;
        let offset = random_u128() % span;
        let value = minimum as i128 + offset as i128;
        Ok(RuntimeValue::Int(value as i64))
    }
}

impl NumericArg {
    fn as_float(self) -> f64 {
        match self {
            NumericArg::Int(value) => value as f64,
            NumericArg::Float(value) => value,
        }
    }
}

fn numeric_arg(args: &[RuntimeValue], index: usize, callee: &str) -> EvalResult<NumericArg> {
    match args.get(index) {
        Some(RuntimeValue::Int(value)) => Ok(NumericArg::Int(*value)),
        Some(RuntimeValue::Float(value)) => Ok(NumericArg::Float(*value)),
        Some(other) => Err(Signal::Error(EvalError::Trap(format!(
            "{callee} expects a number, got {}",
            other.type_name()
        )))),
        None => Err(Signal::Error(EvalError::Trap(format!(
            "{callee} expects an argument at position {index}"
        )))),
    }
}

fn number_or_nan(value: &RuntimeValue) -> f64 {
    value.as_number().unwrap_or(f64::NAN)
}

fn float_minimum(left: f64, right: f64) -> f64 {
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
    if left <= right {
        left
    } else {
        right
    }
}

fn float_maximum(left: f64, right: f64) -> f64 {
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
    if left >= right {
        left
    } else {
        right
    }
}

fn round_half_up(value: f64) -> f64 {
    if !value.is_finite() || value == 0.0 {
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

fn sum_precise_items(value: Option<&RuntimeValue>) -> EvalResult<Vec<f64>> {
    let Some(value) = value else {
        return Ok(Vec::new());
    };
    let items: Vec<RuntimeValue> = match value {
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => items.borrow().clone(),
        RuntimeValue::Object(handle) => match &handle.borrow().internal {
            InternalState::Set(set) => set.iter().collect(),
            InternalState::Map(map) => map.iter().flat_map(|(key, value)| [key, value]).collect(),
            _ => {
                return Err(Signal::Error(EvalError::Trap(
                    "sumPrecise expects an iterable of numbers".to_string(),
                )))
            }
        },
        _ => {
            return Err(Signal::Error(EvalError::Trap(
                "sumPrecise expects an iterable of numbers".to_string(),
            )))
        }
    };
    items
        .iter()
        .map(|item| {
            item.as_number().ok_or_else(|| {
                Signal::Error(EvalError::Trap(format!(
                    "sumPrecise expects numbers, got {}",
                    item.type_name()
                )))
            })
        })
        .collect()
}

fn sum_precise(items: &[f64]) -> f64 {
    let mut sum = 0.0;
    let mut compensation = 0.0;
    let mut positive_infinity = false;
    let mut negative_infinity = false;
    let mut all_negative_zero = true;
    for &value in items {
        if value.is_nan() {
            return f64::NAN;
        }
        if value == f64::INFINITY {
            positive_infinity = true;
            all_negative_zero = false;
            continue;
        }
        if value == f64::NEG_INFINITY {
            negative_infinity = true;
            all_negative_zero = false;
            continue;
        }
        if value != 0.0 || value.is_sign_positive() {
            all_negative_zero = false;
        }
        let next = sum + value;
        if sum.abs() >= value.abs() {
            compensation += (sum - next) + value;
        } else {
            compensation += (value - next) + sum;
        }
        sum = next;
    }
    if positive_infinity && negative_infinity {
        return f64::NAN;
    }
    if positive_infinity {
        return f64::INFINITY;
    }
    if negative_infinity {
        return f64::NEG_INFINITY;
    }
    let result = sum + compensation;
    if result == 0.0 && all_negative_zero {
        -0.0
    } else {
        result
    }
}

fn random_u128() -> u128 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let mut state = nanos as u64 ^ (std::process::id() as u64).rotate_left(32);
    state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let high = splitmix64(&mut state);
    let low = splitmix64(&mut state);
    (u128::from(high) << 64) | u128::from(low)
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut value = *state;
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}
