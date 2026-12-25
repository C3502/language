//! Standard-library constants, constructors, and builtin methods.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::helpers::*;
use super::*;

impl Evaluator<'_> {
    pub(super) fn builtin_constant(
        &self,
        module: &str,
        name: &str,
        member: &str,
    ) -> Option<RuntimeValue> {
        match (name, member) {
            ("Math", "PI" | "pi" | "getPi") => Some(RuntimeValue::Float(std::f64::consts::PI)),
            ("Math", "E" | "e" | "getEulerNumber") => {
                Some(RuntimeValue::Float(std::f64::consts::E))
            }
            ("Number" | "Int" | "Float", "MAX_SAFE_INTEGER") => {
                Some(RuntimeValue::Int(9_007_199_254_740_991))
            }
            ("Number" | "Int" | "Float", "MIN_SAFE_INTEGER") => {
                Some(RuntimeValue::Int(-9_007_199_254_740_991))
            }
            ("DiagnosticSeverity", "Info") => Some(RuntimeValue::Int(0)),
            ("DiagnosticSeverity", "Error") => Some(RuntimeValue::Int(1)),
            ("DiagnosticSeverity", "Warning") => Some(RuntimeValue::Int(2)),
            ("PlatformTarget", "Windows") => Some(RuntimeValue::Int(0)),
            ("PlatformTarget", "MacOS") => Some(RuntimeValue::Int(1)),
            ("PlatformTarget", "Linux") => Some(RuntimeValue::Int(2)),
            ("PlatformTarget", "Android") => Some(RuntimeValue::Int(3)),
            ("PlatformTarget", "IOS") => Some(RuntimeValue::Int(4)),
            ("PlatformTarget", "HarmonyOS") => Some(RuntimeValue::Int(5)),
            ("PlatformTarget", "OpenHarmony") => Some(RuntimeValue::Int(6)),
            ("PlatformTarget", "FreeBSD") => Some(RuntimeValue::Int(7)),
            ("ArchitectureTarget", "X64") => Some(RuntimeValue::Int(0)),
            ("ArchitectureTarget", "ARM64") => Some(RuntimeValue::Int(1)),
            ("ArchitectureTarget", "X86") => Some(RuntimeValue::Int(2)),
            ("ArchitectureTarget", "ARM") => Some(RuntimeValue::Int(3)),
            ("ArchitectureTarget", "RISCV64") => Some(RuntimeValue::Int(4)),
            ("ArchitectureTarget", "WASM32") => Some(RuntimeValue::Int(5)),
            ("ArchitectureTarget", "WASM64") => Some(RuntimeValue::Int(6)),
            _ => {
                if module == "std/math" && member == "getPi" {
                    Some(RuntimeValue::Float(std::f64::consts::PI))
                } else {
                    None
                }
            }
        }
    }

    pub(super) fn call_builtin(
        &mut self,
        module: &str,
        name: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        if module == "std/ast"
            && matches!(
                name,
                "__tsp_quote" | "__tsp_quote_spread" | "useMacroContext"
            )
        {
            return self.call_std_ast_builtin(name, args);
        }
        match name {
            "Console" => {
                if !self.capabilities.allow_io {
                    return Err(Signal::Error(EvalError::CapabilityDenied("io")));
                }
                let line = args
                    .iter()
                    .map(RuntimeValue::stringify)
                    .collect::<Vec<_>>()
                    .join(" ");
                self.output.push(line);
                Ok(RuntimeValue::Undefined)
            }
            "Int" => {
                let value = match args.first() {
                    None | Some(RuntimeValue::Undefined) => 0,
                    Some(RuntimeValue::Int(value)) => *value,
                    Some(RuntimeValue::Float(value)) => *value as i64,
                    Some(RuntimeValue::Bool(value)) => i64::from(*value),
                    Some(RuntimeValue::String(text)) => text.parse().map_err(|_| {
                        Signal::Error(EvalError::Trap(format!("cannot parse Int from `{text}`")))
                    })?,
                    Some(other) => {
                        return Err(Signal::Error(EvalError::Trap(format!(
                            "cannot convert {} to Int",
                            other.type_name()
                        ))))
                    }
                };
                Ok(RuntimeValue::Int(value))
            }
            "Float" => {
                let value = match args.first() {
                    None | Some(RuntimeValue::Undefined) => 0.0,
                    Some(RuntimeValue::Int(value)) => *value as f64,
                    Some(RuntimeValue::Float(value)) => *value,
                    Some(RuntimeValue::Bool(value)) => f64::from(u8::from(*value)),
                    Some(RuntimeValue::String(text)) => text.parse().map_err(|_| {
                        Signal::Error(EvalError::Trap(format!("cannot parse Float from `{text}`")))
                    })?,
                    Some(other) => {
                        return Err(Signal::Error(EvalError::Trap(format!(
                            "cannot convert {} to Float",
                            other.type_name()
                        ))))
                    }
                };
                Ok(RuntimeValue::Float(value))
            }
            "String" => Ok(RuntimeValue::String(
                args.first()
                    .map(RuntimeValue::stringify)
                    .unwrap_or_default(),
            )),
            "Boolean" => Ok(RuntimeValue::Bool(
                args.first().is_some_and(RuntimeValue::is_truthy),
            )),
            "Error" => {
                let mut object = RuntimeObject::new(None);
                object.set(
                    "message",
                    RuntimeValue::String(
                        args.first()
                            .map(RuntimeValue::stringify)
                            .unwrap_or_default(),
                    ),
                );
                object.set("name", RuntimeValue::String("Error".to_string()));
                object.set("__builtin", RuntimeValue::String("Error".to_string()));
                object.set("__builtin_module", RuntimeValue::String(module.to_string()));
                Ok(RuntimeValue::Object(std::rc::Rc::new(
                    std::cell::RefCell::new(object),
                )))
            }
            "Array" => {
                if let [RuntimeValue::Int(length)] = args.as_slice() {
                    if *length < 0 {
                        return Err(Signal::Error(EvalError::Trap(
                            "negative array length".to_string(),
                        )));
                    }
                    return Ok(RuntimeValue::Array(vec![
                        RuntimeValue::Undefined;
                        *length as usize
                    ]));
                }
                Ok(RuntimeValue::Array(args))
            }
            "Map" | "Set" => {
                let mut object = RuntimeObject::new(None);
                object.set("__builtin", RuntimeValue::String(name.to_string()));
                object.set("__builtin_module", RuntimeValue::String(module.to_string()));
                object.set("__entries", RuntimeValue::Array(args));
                Ok(RuntimeValue::Object(std::rc::Rc::new(
                    std::cell::RefCell::new(object),
                )))
            }
            "RegExp" => {
                let mut object = RuntimeObject::new(None);
                object.set(
                    "pattern",
                    RuntimeValue::String(
                        args.first()
                            .map(RuntimeValue::stringify)
                            .unwrap_or_default(),
                    ),
                );
                object.set(
                    "flags",
                    RuntimeValue::String(
                        args.get(1).map(RuntimeValue::stringify).unwrap_or_default(),
                    ),
                );
                object.set("__builtin", RuntimeValue::String("RegExp".to_string()));
                Ok(RuntimeValue::Object(std::rc::Rc::new(
                    std::cell::RefCell::new(object),
                )))
            }
            "Promise" => match args.first() {
                Some(RuntimeValue::PromiseRejected(value)) => {
                    Ok(RuntimeValue::PromiseRejected(value.clone()))
                }
                Some(value) => Ok(RuntimeValue::PromiseResolved(Box::new(value.clone()))),
                None => Ok(RuntimeValue::PromiseResolved(Box::new(
                    RuntimeValue::Undefined,
                ))),
            },
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown builtin function `{module}::{name}`"
            )))),
        }
    }

    pub(super) fn call_builtin_method(
        &mut self,
        module: &str,
        name: &str,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        match name {
            "Console" => {
                if !self.capabilities.allow_io {
                    return Err(Signal::Error(EvalError::CapabilityDenied("io")));
                }
                let line = args
                    .iter()
                    .map(RuntimeValue::stringify)
                    .collect::<Vec<_>>()
                    .join(" ");
                self.output.push(line);
                Ok(RuntimeValue::Undefined)
            }
            "Math" => self.math_method(module, method, args),
            "Int" | "Float" => self.number_method(name, method, args),
            "Array" => match method {
                "isArray" => Ok(RuntimeValue::Bool(matches!(
                    args.first(),
                    Some(RuntimeValue::Array(_))
                ))),
                _ => Err(Signal::Error(EvalError::Trap(format!(
                    "unknown Array static method `{method}`"
                )))),
            },
            "Promise" => match method {
                "resolve" => Ok(RuntimeValue::PromiseResolved(Box::new(
                    args.first().cloned().unwrap_or(RuntimeValue::Undefined),
                ))),
                "reject" => Ok(RuntimeValue::PromiseRejected(Box::new(
                    args.first().cloned().unwrap_or(RuntimeValue::Undefined),
                ))),
                _ => Err(Signal::Error(EvalError::Trap(format!(
                    "unknown Promise static method `{method}`"
                )))),
            },
            "Json" | "JSON" => match method {
                "stringify" => Ok(RuntimeValue::String(
                    args.first()
                        .map(RuntimeValue::stringify)
                        .unwrap_or_else(|| "null".to_string()),
                )),
                _ => Err(Signal::Error(EvalError::Trap(format!(
                    "unknown Json method `{method}`"
                )))),
            },
            "Date" => match method {
                "now" => Ok(RuntimeValue::Int(0)),
                _ => Ok(RuntimeValue::Undefined),
            },
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown builtin method `{module}::{name}.{method}`"
            )))),
        }
    }

    pub(super) fn math_method(
        &mut self,
        _module: &str,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        let arg = |index: usize| -> EvalResult<NumericArg> {
            let value = args.get(index).cloned().unwrap_or(RuntimeValue::Undefined);
            if let RuntimeValue::Int(value) = value {
                Ok(NumericArg::Int(value))
            } else {
                Ok(NumericArg::Float(value.as_number().ok_or_else(|| {
                    Signal::Error(EvalError::Trap(format!(
                        "Math.{method} expects a number, got {}",
                        value.type_name()
                    )))
                })?))
            }
        };
        let as_float = |value: NumericArg| match value {
            NumericArg::Int(value) => value as f64,
            NumericArg::Float(value) => value,
        };
        match method {
            "absolute" | "abs" => match arg(0)? {
                NumericArg::Int(value) => Ok(RuntimeValue::Int(value.abs())),
                NumericArg::Float(value) => Ok(RuntimeValue::Float(value.abs())),
            },
            "sign" => match arg(0)? {
                NumericArg::Int(value) => Ok(RuntimeValue::Int(value.signum())),
                NumericArg::Float(value) => Ok(RuntimeValue::Float(if value == 0.0 {
                    0.0
                } else {
                    value.signum()
                })),
            },
            "minimum" | "min" => {
                let mut iter = args.iter();
                let Some(first) = iter.next() else {
                    return Ok(RuntimeValue::Float(f64::INFINITY));
                };
                let all_int = matches!(first, RuntimeValue::Int(_));
                if all_int {
                    let mut best = int_from_value(first)?;
                    for value in iter {
                        best = best.min(int_from_value(value)?);
                    }
                    Ok(RuntimeValue::Int(best))
                } else {
                    let mut best = first.as_number().unwrap_or(f64::NAN);
                    for value in iter {
                        best = best.min(value.as_number().unwrap_or(f64::NAN));
                    }
                    Ok(RuntimeValue::Float(best))
                }
            }
            "maximum" | "max" => {
                let mut iter = args.iter();
                let Some(first) = iter.next() else {
                    return Ok(RuntimeValue::Float(f64::NEG_INFINITY));
                };
                let all_int = matches!(first, RuntimeValue::Int(_));
                if all_int {
                    let mut best = int_from_value(first)?;
                    for value in iter {
                        best = best.max(int_from_value(value)?);
                    }
                    Ok(RuntimeValue::Int(best))
                } else {
                    let mut best = first.as_number().unwrap_or(f64::NAN);
                    for value in iter {
                        best = best.max(value.as_number().unwrap_or(f64::NAN));
                    }
                    Ok(RuntimeValue::Float(best))
                }
            }
            "clamp" => {
                let value = arg(0)?;
                let minimum = arg(1)?;
                let maximum = arg(2)?;
                match (value, minimum, maximum) {
                    (NumericArg::Int(value), NumericArg::Int(min), NumericArg::Int(max)) => {
                        Ok(RuntimeValue::Int(value.clamp(min, max)))
                    }
                    _ => {
                        let value = as_float(value);
                        let min = as_float(minimum);
                        let max = as_float(maximum);
                        Ok(RuntimeValue::Float(value.clamp(min, max)))
                    }
                }
            }
            "ceiling" | "ceil" => Ok(RuntimeValue::Float(as_float(arg(0)?).ceil())),
            "floor" => Ok(RuntimeValue::Float(as_float(arg(0)?).floor())),
            "round" => Ok(RuntimeValue::Float(as_float(arg(0)?).round())),
            "truncate" | "trunc" => Ok(RuntimeValue::Float(as_float(arg(0)?).trunc())),
            "power" | "pow" => Ok(RuntimeValue::Float(
                as_float(arg(0)?).powf(as_float(arg(1)?)),
            )),
            "squareRoot" | "sqrt" => Ok(RuntimeValue::Float(as_float(arg(0)?).sqrt())),
            "cubeRoot" | "cbrt" => Ok(RuntimeValue::Float(as_float(arg(0)?).cbrt())),
            "exponential" | "exp" => Ok(RuntimeValue::Float(as_float(arg(0)?).exp())),
            "naturalLogarithm" | "log" => Ok(RuntimeValue::Float(as_float(arg(0)?).ln())),
            "logarithm2" | "log2" => Ok(RuntimeValue::Float(as_float(arg(0)?).log2())),
            "logarithm10" | "log10" => Ok(RuntimeValue::Float(as_float(arg(0)?).log10())),
            "sine" | "sin" => Ok(RuntimeValue::Float(as_float(arg(0)?).sin())),
            "cosine" | "cos" => Ok(RuntimeValue::Float(as_float(arg(0)?).cos())),
            "tangent" | "tan" => Ok(RuntimeValue::Float(as_float(arg(0)?).tan())),
            "arcSine" | "asin" => Ok(RuntimeValue::Float(as_float(arg(0)?).asin())),
            "arcCosine" | "acos" => Ok(RuntimeValue::Float(as_float(arg(0)?).acos())),
            "arcTangent" | "atan" => Ok(RuntimeValue::Float(as_float(arg(0)?).atan())),
            "arcTangent2" | "atan2" => Ok(RuntimeValue::Float(
                as_float(arg(0)?).atan2(as_float(arg(1)?)),
            )),
            "hypotenuse" => {
                let mut sum = 0.0f64;
                for value in args {
                    let number = value.as_number().unwrap_or(f64::NAN);
                    sum += number * number;
                }
                Ok(RuntimeValue::Float(sum.sqrt()))
            }
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown Math method `{method}`"
            )))),
        }
    }

    pub(super) fn number_method(
        &mut self,
        name: &str,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        match method {
            "parse" => {
                let text = args
                    .first()
                    .cloned()
                    .unwrap_or(RuntimeValue::Undefined)
                    .stringify();
                if name == "Int" {
                    text.parse::<i64>().map(RuntimeValue::Int).map_err(|_| {
                        Signal::Error(EvalError::Trap(format!("invalid Int `{text}`")))
                    })
                } else {
                    text.parse::<f64>().map(RuntimeValue::Float).map_err(|_| {
                        Signal::Error(EvalError::Trap(format!("invalid Float `{text}`")))
                    })
                }
            }
            _ => self.call_builtin("std", name, args),
        }
    }
}
