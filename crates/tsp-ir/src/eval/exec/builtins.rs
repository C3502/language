//! Standard-library constants, constructors, and builtin methods.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::helpers::*;
use super::json::json_stringify;
use super::*;

impl Evaluator<'_> {
    pub(super) fn builtin_constant(
        &self,
        module: &str,
        name: &str,
        member: &str,
    ) -> Option<RuntimeValue> {
        if let Some(value) = self.math_constant(module, name, member) {
            return Some(value);
        }
        match (name, member) {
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
            _ => None,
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
        if module == "std/math" {
            return self.call_std_math(name, args);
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
                    Some(RuntimeValue::Float(value)) => float_to_int(*value)?,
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
                let value = RuntimeValue::builtin(module, "Error");
                value.set_field(
                    "message",
                    RuntimeValue::String(
                        args.first()
                            .map(RuntimeValue::stringify)
                            .unwrap_or_default(),
                    ),
                );
                value.set_field("name", RuntimeValue::String("Error".to_string()));
                Ok(value)
            }
            "Array" => {
                if let [RuntimeValue::Int(length)] = args.as_slice() {
                    if *length < 0 {
                        return Err(Signal::Error(EvalError::Trap(
                            "negative array length".to_string(),
                        )));
                    }
                    if *length as u128 > MAX_EVAL_ARRAY_LEN as u128 {
                        return Err(Signal::Error(EvalError::Trap(format!(
                            "array length {length} exceeds the {MAX_EVAL_ARRAY_LEN}-element limit"
                        ))));
                    }
                    return Ok(RuntimeValue::array(vec![
                        RuntimeValue::Undefined;
                        *length as usize
                    ]));
                }
                Ok(RuntimeValue::array(args))
            }
            "Map" | "Set" => self.collection_from_args(module, name, args),
            "RegExp" => {
                let value = RuntimeValue::builtin("", "RegExp");
                value.set_field(
                    "pattern",
                    RuntimeValue::String(
                        args.first()
                            .map(RuntimeValue::stringify)
                            .unwrap_or_default(),
                    ),
                );
                value.set_field(
                    "flags",
                    RuntimeValue::String(
                        args.get(1).map(RuntimeValue::stringify).unwrap_or_default(),
                    ),
                );
                Ok(value)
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
                        .map(json_stringify)
                        .unwrap_or_else(|| "null".to_string()),
                )),
                _ => Err(Signal::Error(EvalError::Trap(format!(
                    "unknown Json method `{method}`"
                )))),
            },
            "Date" => match method {
                "now" | "utc" | "timestamp" => {
                    if !self.capabilities.allow_time {
                        return Err(Signal::Error(EvalError::CapabilityDenied("time")));
                    }
                    let millis = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_err(|_| {
                            Signal::Error(EvalError::Trap(
                                "system clock is before the Unix epoch".to_string(),
                            ))
                        })?
                        .as_millis();
                    Ok(RuntimeValue::Int(i64::try_from(millis).unwrap_or(i64::MAX)))
                }
                _ => Ok(RuntimeValue::Undefined),
            },
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown builtin method `{module}::{name}.{method}`"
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
            "getMinValue" | "getMaxValue" if name == "Int" => {
                Ok(RuntimeValue::Int(if method == "getMinValue" {
                    i64::MIN
                } else {
                    i64::MAX
                }))
            }
            "getEpsilon" if name == "Float" => Ok(RuntimeValue::Float(f64::EPSILON)),
            "getMinValue" if name == "Float" => Ok(RuntimeValue::Float(f64::from_bits(1))),
            "getMaxValue" if name == "Float" => Ok(RuntimeValue::Float(f64::MAX)),
            "getNaN" if name == "Float" => Ok(RuntimeValue::Float(f64::NAN)),
            "getPositiveInfinity" if name == "Float" => Ok(RuntimeValue::Float(f64::INFINITY)),
            "getNegativeInfinity" if name == "Float" => Ok(RuntimeValue::Float(f64::NEG_INFINITY)),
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
