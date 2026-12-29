//! `std/math` constants/functions and legacy `Math` namespace dispatch.

use super::helpers::*;
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};
use tsp_runtime::core::math;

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
                NumericArg::Float(value) => Ok(RuntimeValue::Float(math::absolute(value))),
            },
            "sign" => match arg(0)? {
                NumericArg::Int(value) => Ok(RuntimeValue::Int(value.signum())),
                NumericArg::Float(value) => Ok(RuntimeValue::Float(math::sign(value))),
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
                        math::clamp(value, min, max)
                            .map(RuntimeValue::Float)
                            .map_err(|_| {
                                Signal::Error(EvalError::Trap(
                                    "clamp minimum is greater than maximum".to_string(),
                                ))
                            })
                    }
                }
            }
            "ceiling" | "ceil" => Ok(RuntimeValue::Float(math::ceiling(float_arg(0)?))),
            "floor" => Ok(RuntimeValue::Float(math::floor(float_arg(0)?))),
            "round" => Ok(RuntimeValue::Float(math::round(float_arg(0)?))),
            "truncate" | "trunc" => Ok(RuntimeValue::Float(math::truncate(float_arg(0)?))),
            "power" | "pow" => Ok(RuntimeValue::Float(math::pow(float_arg(0)?, float_arg(1)?))),
            "squareRoot" | "sqrt" => Ok(RuntimeValue::Float(math::square_root(float_arg(0)?))),
            "cubeRoot" | "cbrt" => Ok(RuntimeValue::Float(math::cube_root(float_arg(0)?))),
            "hypotenuse" => {
                let numbers = (0..args.len())
                    .map(float_arg)
                    .collect::<EvalResult<Vec<_>>>()?;
                Ok(RuntimeValue::Float(math::hypotenuse(&numbers)))
            }
            "sumPrecise" => {
                let items = sum_precise_items(args.first())?;
                Ok(RuntimeValue::Float(math::sum_precise(&items)))
            }
            "exponential" | "exp" => Ok(RuntimeValue::Float(math::exponential(float_arg(0)?))),
            "exponentialMinusOne" => Ok(RuntimeValue::Float(math::exponential_minus_one(
                float_arg(0)?,
            ))),
            "naturalLogarithm" | "log" => {
                Ok(RuntimeValue::Float(math::natural_logarithm(float_arg(0)?)))
            }
            "naturalLogarithmOnePlus" => Ok(RuntimeValue::Float(math::natural_logarithm_one_plus(
                float_arg(0)?,
            ))),
            "logarithm2" | "log2" => Ok(RuntimeValue::Float(math::logarithm2(float_arg(0)?))),
            "logarithm10" | "log10" => Ok(RuntimeValue::Float(math::logarithm10(float_arg(0)?))),
            "sine" | "sin" => Ok(RuntimeValue::Float(math::sine(float_arg(0)?))),
            "cosine" | "cos" => Ok(RuntimeValue::Float(math::cosine(float_arg(0)?))),
            "tangent" | "tan" => Ok(RuntimeValue::Float(math::tangent(float_arg(0)?))),
            "arcSine" | "asin" => Ok(RuntimeValue::Float(math::arc_sine(float_arg(0)?))),
            "arcCosine" | "acos" => Ok(RuntimeValue::Float(math::arc_cosine(float_arg(0)?))),
            "arcTangent" | "atan" => Ok(RuntimeValue::Float(math::arc_tangent(float_arg(0)?))),
            "arcTangent2" | "atan2" => Ok(RuntimeValue::Float(math::arc_tangent2(
                float_arg(0)?,
                float_arg(1)?,
            ))),
            "hyperbolicSine" => Ok(RuntimeValue::Float(math::hyperbolic_sine(float_arg(0)?))),
            "hyperbolicCosine" => Ok(RuntimeValue::Float(math::hyperbolic_cosine(float_arg(0)?))),
            "hyperbolicTangent" => Ok(RuntimeValue::Float(math::hyperbolic_tangent(float_arg(0)?))),
            "inverseHyperbolicSine" => Ok(RuntimeValue::Float(math::inverse_hyperbolic_sine(
                float_arg(0)?,
            ))),
            "inverseHyperbolicCosine" => Ok(RuntimeValue::Float(math::inverse_hyperbolic_cosine(
                float_arg(0)?,
            ))),
            "inverseHyperbolicTangent" => Ok(RuntimeValue::Float(
                math::inverse_hyperbolic_tangent(float_arg(0)?),
            )),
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
            best = math::minimum(best, number);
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
            best = math::maximum(best, number);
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
