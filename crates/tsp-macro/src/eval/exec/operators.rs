//! Unary and binary operator evaluation with checked arithmetic.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::helpers::*;
use super::*;

impl Evaluator<'_> {
    pub(super) fn eval_unary(
        &self,
        op: CoreUnaryOp,
        value: RuntimeValue,
    ) -> EvalResult<RuntimeValue> {
        match op {
            CoreUnaryOp::IntNeg => {
                let value = expect_int(&value)?;
                value.checked_neg().map(RuntimeValue::Int).ok_or_else(|| {
                    Signal::Error(EvalError::Trap("integer overflow in negation".into()))
                })
            }
            CoreUnaryOp::FloatNeg => match value {
                RuntimeValue::Float(value) => Ok(RuntimeValue::Float(-value)),
                RuntimeValue::Int(value) => Ok(RuntimeValue::Float(-(value as f64))),
                other => Err(Signal::Error(EvalError::Trap(format!(
                    "FloatNeg expects a number, got {}",
                    other.type_name()
                )))),
            },
            CoreUnaryOp::BoolNot => Ok(RuntimeValue::Bool(!value.is_truthy())),
            CoreUnaryOp::IntBitNot => Ok(RuntimeValue::Int(!expect_int(&value)?)),
        }
    }

    pub(super) fn eval_binary(
        &mut self,
        frame: &mut Frame,
        op: CoreBinaryOp,
        left: &CoreExpr,
        right: &CoreExpr,
    ) -> EvalResult<RuntimeValue> {
        let left_value = self.eval_expr(frame, left)?;
        match op {
            CoreBinaryOp::LogicalAnd => {
                if !left_value.is_truthy() {
                    return Ok(left_value);
                }
                return self.eval_expr(frame, right);
            }
            CoreBinaryOp::LogicalOr => {
                if left_value.is_truthy() {
                    return Ok(left_value);
                }
                return self.eval_expr(frame, right);
            }
            CoreBinaryOp::NullishCoalesce => {
                if !left_value.is_nullish() {
                    return Ok(left_value);
                }
                return self.eval_expr(frame, right);
            }
            _ => {}
        }
        let right_value = self.eval_expr(frame, right)?;
        match op {
            CoreBinaryOp::IntAdd => int_binary(&left_value, &right_value, i64::checked_add, "add"),
            CoreBinaryOp::IntSub => int_binary(&left_value, &right_value, i64::checked_sub, "sub"),
            CoreBinaryOp::IntMul => int_binary(&left_value, &right_value, i64::checked_mul, "mul"),
            CoreBinaryOp::IntDiv => {
                let left = expect_int(&left_value)?;
                let right = expect_int(&right_value)?;
                let result = left.checked_div(right).ok_or_else(|| {
                    Signal::Error(EvalError::Trap(if right == 0 {
                        "division by zero".to_string()
                    } else {
                        "integer overflow in division".to_string()
                    }))
                })?;
                Ok(RuntimeValue::Int(result))
            }
            CoreBinaryOp::IntRem => {
                let left = expect_int(&left_value)?;
                let right = expect_int(&right_value)?;
                let result = left.checked_rem(right).ok_or_else(|| {
                    Signal::Error(EvalError::Trap(if right == 0 {
                        "remainder by zero".to_string()
                    } else {
                        "integer overflow in remainder".to_string()
                    }))
                })?;
                Ok(RuntimeValue::Int(result))
            }
            CoreBinaryOp::IntPow => {
                let left = expect_int(&left_value)?;
                let right = expect_int(&right_value)?;
                if right < 0 {
                    return Err(Signal::Error(EvalError::Trap(
                        "negative integer exponent".to_string(),
                    )));
                }
                let exponent = u32::try_from(right).map_err(|_| {
                    Signal::Error(EvalError::Trap("integer exponent out of range".to_string()))
                })?;
                let result = left.checked_pow(exponent).ok_or_else(|| {
                    Signal::Error(EvalError::Trap("integer overflow in power".to_string()))
                })?;
                Ok(RuntimeValue::Int(result))
            }
            CoreBinaryOp::FloatAdd => float_binary(&left_value, &right_value, |a, b| a + b),
            CoreBinaryOp::FloatSub => float_binary(&left_value, &right_value, |a, b| a - b),
            CoreBinaryOp::FloatMul => float_binary(&left_value, &right_value, |a, b| a * b),
            CoreBinaryOp::FloatDiv => float_binary(&left_value, &right_value, |a, b| a / b),
            CoreBinaryOp::FloatRem => float_binary(&left_value, &right_value, |a, b| a % b),
            CoreBinaryOp::FloatPow => {
                float_binary(&left_value, &right_value, tsp_runtime::core::math::pow)
            }
            CoreBinaryOp::IntBitAnd => Ok(RuntimeValue::Int(
                expect_int(&left_value)? & expect_int(&right_value)?,
            )),
            CoreBinaryOp::IntBitOr => Ok(RuntimeValue::Int(
                expect_int(&left_value)? | expect_int(&right_value)?,
            )),
            CoreBinaryOp::IntBitXor => Ok(RuntimeValue::Int(
                expect_int(&left_value)? ^ expect_int(&right_value)?,
            )),
            CoreBinaryOp::IntShl => {
                let left = expect_int(&left_value)?;
                let right = expect_int(&right_value)?;
                let shift = shift_amount(right)?;
                let result = left.checked_shl(shift).ok_or_else(|| {
                    Signal::Error(EvalError::Trap(
                        "integer overflow in left shift".to_string(),
                    ))
                })?;
                Ok(RuntimeValue::Int(result))
            }
            CoreBinaryOp::IntShr => {
                let left = expect_int(&left_value)?;
                let right = expect_int(&right_value)?;
                let shift = shift_amount(right)?;
                Ok(RuntimeValue::Int(left >> shift))
            }
            CoreBinaryOp::IntUshr => {
                let left = expect_int(&left_value)?;
                let right = expect_int(&right_value)?;
                let shift = shift_amount(right)?;
                Ok(RuntimeValue::Int(((left as u64) >> shift) as i64))
            }
            CoreBinaryOp::StringConcat => {
                let left = left_value
                    .stringify_checked(MAX_EVAL_STRING_BYTES, 256)
                    .map_err(Signal::Error)?;
                let right = right_value
                    .stringify_checked(MAX_EVAL_STRING_BYTES, 256)
                    .map_err(Signal::Error)?;
                let mut result = String::new();
                append_checked_string(&mut result, &left)?;
                append_checked_string(&mut result, &right)?;
                Ok(RuntimeValue::String(result))
            }
            CoreBinaryOp::Eq => Ok(RuntimeValue::Bool(left_value.equals(&right_value))),
            CoreBinaryOp::Ne => Ok(RuntimeValue::Bool(!left_value.equals(&right_value))),
            CoreBinaryOp::Lt => Ok(RuntimeValue::Bool(
                left_value
                    .compare(&right_value)
                    .is_some_and(|ordering| ordering.is_lt()),
            )),
            CoreBinaryOp::Le => Ok(RuntimeValue::Bool(
                left_value
                    .compare(&right_value)
                    .is_some_and(|ordering| ordering.is_le()),
            )),
            CoreBinaryOp::Gt => Ok(RuntimeValue::Bool(
                left_value
                    .compare(&right_value)
                    .is_some_and(|ordering| ordering.is_gt()),
            )),
            CoreBinaryOp::Ge => Ok(RuntimeValue::Bool(
                left_value
                    .compare(&right_value)
                    .is_some_and(|ordering| ordering.is_ge()),
            )),
            CoreBinaryOp::LogicalAnd | CoreBinaryOp::LogicalOr | CoreBinaryOp::NullishCoalesce => {
                Err(Signal::Error(EvalError::Trap(
                    "logical operator evaluated without short-circuiting".to_string(),
                )))
            }
        }
    }
}
