//! Int and Float instance methods.

use super::helpers::*;
use super::*;
use tsp_runtime::core::{float_fmt, int_fmt};

impl Evaluator<'_> {
    pub(super) fn int_method(
        &mut self,
        value: i64,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        let receiver = RuntimeValue::Int(value);
        match method {
            "toString" => {
                let radix = int_arg(&args, 0, 10)?;
                int_fmt::to_string_radix(value, radix)
                    .map(RuntimeValue::String)
                    .ok_or_else(|| {
                        Signal::Error(EvalError::Trap(format!(
                            "radix {radix} is outside the range 2..=36"
                        )))
                    })
            }
            "toFloat" => Ok(RuntimeValue::Float(value as f64)),
            "add" => {
                let rhs = required_arg(&args, 0, "Int.add")?;
                int_binary(&receiver, rhs, |a, b| a.checked_add(b), "add")
            }
            "subtract" | "sub" => {
                let rhs = required_arg(&args, 0, "Int.subtract")?;
                int_binary(&receiver, rhs, |a, b| a.checked_sub(b), "subtract")
            }
            "multiply" | "mul" => {
                let rhs = required_arg(&args, 0, "Int.multiply")?;
                int_binary(&receiver, rhs, |a, b| a.checked_mul(b), "multiply")
            }
            "divide" | "div" => {
                let rhs = expect_int(required_arg(&args, 0, "Int.divide")?)?;
                if rhs == 0 {
                    return Err(Signal::Error(EvalError::Trap(
                        "division by zero".to_string(),
                    )));
                }
                value
                    .checked_div(rhs)
                    .map(RuntimeValue::Int)
                    .ok_or_else(|| {
                        Signal::Error(EvalError::Trap("integer overflow in division".to_string()))
                    })
            }
            "remainder" | "rem" => {
                let rhs = expect_int(required_arg(&args, 0, "Int.remainder")?)?;
                if rhs == 0 {
                    return Err(Signal::Error(EvalError::Trap(
                        "division by zero".to_string(),
                    )));
                }
                value
                    .checked_rem(rhs)
                    .map(RuntimeValue::Int)
                    .ok_or_else(|| {
                        Signal::Error(EvalError::Trap("integer overflow in remainder".to_string()))
                    })
            }
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown Int method `{method}`"
            )))),
        }
    }

    pub(super) fn float_method(
        &mut self,
        value: f64,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        let receiver = RuntimeValue::Float(value);
        match method {
            "toString" => {
                let radix = int_arg(&args, 0, 10)?;
                let text = u32::try_from(radix)
                    .ok()
                    .and_then(|radix| float_fmt::to_string_radix(value, radix).ok())
                    .ok_or_else(|| {
                        Signal::Error(EvalError::Trap(format!(
                            "radix {radix} is outside the range 2..=36"
                        )))
                    })?;
                Ok(RuntimeValue::String(text))
            }
            "add" => {
                let rhs = required_arg(&args, 0, "Float.add")?;
                float_binary(&receiver, rhs, |a, b| a + b)
            }
            "subtract" | "sub" => {
                let rhs = required_arg(&args, 0, "Float.subtract")?;
                float_binary(&receiver, rhs, |a, b| a - b)
            }
            "multiply" | "mul" => {
                let rhs = required_arg(&args, 0, "Float.multiply")?;
                float_binary(&receiver, rhs, |a, b| a * b)
            }
            "divide" | "div" => {
                let rhs = required_arg(&args, 0, "Float.divide")?;
                float_binary(&receiver, rhs, |a, b| a / b)
            }
            "remainder" | "rem" => {
                let rhs = required_arg(&args, 0, "Float.remainder")?;
                float_binary(&receiver, rhs, |a, b| a % b)
            }
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown Float method `{method}`"
            )))),
        }
    }
}
