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
                    return Ok(RuntimeValue::array(vec![
                        RuntimeValue::Undefined;
                        *length as usize
                    ]));
                }
                Ok(RuntimeValue::array(args))
            }
            "Map" | "Set" => {
                let entries = collection_constructor_entries(name, args)?;
                Ok(collection_object(module, name, entries))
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

    /// Dispatches methods on `Map` and `Set` builtin objects.
    pub(super) fn collection_method(
        &mut self,
        receiver: &Rc<RefCell<RuntimeObject>>,
        name: &str,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        if name == "Map" {
            self.map_method(receiver, method, args)
        } else {
            self.set_method(receiver, method, args)
        }
    }

    /// Returns the number of entries currently stored in a `Map` or `Set`.
    pub(super) fn collection_size(&self, receiver: &Rc<RefCell<RuntimeObject>>) -> i64 {
        collection_entries(receiver)
            .map(|entries| entries.borrow().len() as i64)
            .unwrap_or(0)
    }

    fn require_mutation(&self) -> EvalResult<()> {
        if self.capabilities.allow_mutation {
            Ok(())
        } else {
            Err(Signal::Error(EvalError::CapabilityDenied("mutation")))
        }
    }

    fn map_method(
        &mut self,
        receiver: &Rc<RefCell<RuntimeObject>>,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        let key = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
        match method {
            "set" => {
                self.require_mutation()?;
                let value = args.get(1).cloned().unwrap_or(RuntimeValue::Undefined);
                let entries = collection_entries(receiver).ok_or_else(|| {
                    Signal::Error(EvalError::Trap("Map receiver has no entries".to_string()))
                })?;
                map_insert(&entries, key, value);
                Ok(RuntimeValue::Object(Rc::clone(receiver)))
            }
            "get" => {
                let entries = collection_entries(receiver);
                let value = entries.and_then(|entries| {
                    entries.borrow().iter().find_map(|entry| {
                        let (stored_key, stored_value) = entry_pair(entry)?;
                        key_equals(&stored_key, &key).then_some(stored_value)
                    })
                });
                Ok(value.unwrap_or(RuntimeValue::Undefined))
            }
            "has" => {
                let found = collection_entries(receiver).is_some_and(|entries| {
                    entries.borrow().iter().any(|entry| {
                        entry_pair(entry)
                            .is_some_and(|(stored_key, _)| key_equals(&stored_key, &key))
                    })
                });
                Ok(RuntimeValue::Bool(found))
            }
            "delete" => {
                self.require_mutation()?;
                let entries = collection_entries(receiver).ok_or_else(|| {
                    Signal::Error(EvalError::Trap("Map receiver has no entries".to_string()))
                })?;
                let mut entries = entries.borrow_mut();
                let position = entries.iter().position(|entry| {
                    entry_pair(entry).is_some_and(|(stored_key, _)| key_equals(&stored_key, &key))
                });
                let removed = match position {
                    Some(index) => {
                        entries.remove(index);
                        true
                    }
                    None => false,
                };
                Ok(RuntimeValue::Bool(removed))
            }
            "clear" => {
                self.require_mutation()?;
                if let Some(entries) = collection_entries(receiver) {
                    entries.borrow_mut().clear();
                }
                Ok(RuntimeValue::Undefined)
            }
            "getOrInsert" => {
                let existing = collection_entries(receiver).and_then(|entries| {
                    entries.borrow().iter().find_map(|entry| {
                        let (stored_key, stored_value) = entry_pair(entry)?;
                        key_equals(&stored_key, &key).then_some(stored_value)
                    })
                });
                if let Some(value) = existing {
                    return Ok(value);
                }
                self.require_mutation()?;
                let value = args.get(1).cloned().unwrap_or(RuntimeValue::Undefined);
                let entries = collection_entries(receiver).ok_or_else(|| {
                    Signal::Error(EvalError::Trap("Map receiver has no entries".to_string()))
                })?;
                map_insert(&entries, key, value.clone());
                Ok(value)
            }
            "getOrInsertComputed" => {
                let existing = collection_entries(receiver).and_then(|entries| {
                    entries.borrow().iter().find_map(|entry| {
                        let (stored_key, stored_value) = entry_pair(entry)?;
                        key_equals(&stored_key, &key).then_some(stored_value)
                    })
                });
                if let Some(value) = existing {
                    return Ok(value);
                }
                let callback = args.get(1).cloned().unwrap_or(RuntimeValue::Undefined);
                let computed = self.invoke_callback(callback, vec![key.clone()])?;
                self.require_mutation()?;
                let entries = collection_entries(receiver).ok_or_else(|| {
                    Signal::Error(EvalError::Trap("Map receiver has no entries".to_string()))
                })?;
                map_insert(&entries, key, computed.clone());
                Ok(computed)
            }
            "keys" | "values" | "entries" | "iterator" => {
                let items: Vec<RuntimeValue> = collection_entries(receiver)
                    .map(|entries| {
                        entries
                            .borrow()
                            .iter()
                            .filter_map(|entry| {
                                let (stored_key, stored_value) = entry_pair(entry)?;
                                Some(match method {
                                    "keys" => stored_key,
                                    "values" => stored_value,
                                    _ => RuntimeValue::tuple(vec![stored_key, stored_value]),
                                })
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                Ok(iterator_object(items))
            }
            "forEach" => {
                let callback = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                let entries: Vec<(RuntimeValue, RuntimeValue)> = collection_entries(receiver)
                    .map(|entries| entries.borrow().iter().filter_map(entry_pair).collect())
                    .unwrap_or_default();
                for (stored_key, stored_value) in entries {
                    self.invoke_callback(
                        callback.clone(),
                        vec![
                            stored_value,
                            stored_key,
                            RuntimeValue::Object(Rc::clone(receiver)),
                        ],
                    )?;
                }
                Ok(RuntimeValue::Undefined)
            }
            "clone" => {
                let entries = collection_entries(receiver)
                    .map(|entries| entries.borrow().iter().cloned().collect::<Vec<_>>())
                    .unwrap_or_default();
                let module = receiver
                    .borrow()
                    .get("__builtin_module")
                    .and_then(|value| match value {
                        RuntimeValue::String(module) => Some(module),
                        _ => None,
                    })
                    .unwrap_or_else(|| "std/collections".to_string());
                Ok(collection_object(&module, "Map", entries))
            }
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown Map method `{method}`"
            )))),
        }
    }

    fn set_method(
        &mut self,
        receiver: &Rc<RefCell<RuntimeObject>>,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        let value = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
        match method {
            "add" => {
                self.require_mutation()?;
                let entries = collection_entries(receiver).ok_or_else(|| {
                    Signal::Error(EvalError::Trap("Set receiver has no entries".to_string()))
                })?;
                let present = entries
                    .borrow()
                    .iter()
                    .any(|stored| key_equals(stored, &value));
                if !present {
                    entries.borrow_mut().push(value);
                }
                Ok(RuntimeValue::Object(Rc::clone(receiver)))
            }
            "has" => {
                let found = collection_entries(receiver).is_some_and(|entries| {
                    entries
                        .borrow()
                        .iter()
                        .any(|stored| key_equals(stored, &value))
                });
                Ok(RuntimeValue::Bool(found))
            }
            "delete" => {
                self.require_mutation()?;
                let entries = collection_entries(receiver).ok_or_else(|| {
                    Signal::Error(EvalError::Trap("Set receiver has no entries".to_string()))
                })?;
                let mut entries = entries.borrow_mut();
                let position = entries.iter().position(|stored| key_equals(stored, &value));
                let removed = match position {
                    Some(index) => {
                        entries.remove(index);
                        true
                    }
                    None => false,
                };
                Ok(RuntimeValue::Bool(removed))
            }
            "clear" => {
                self.require_mutation()?;
                if let Some(entries) = collection_entries(receiver) {
                    entries.borrow_mut().clear();
                }
                Ok(RuntimeValue::Undefined)
            }
            "values" | "keys" | "iterator" | "entries" => {
                let values: Vec<RuntimeValue> = collection_entries(receiver)
                    .map(|entries| entries.borrow().clone())
                    .unwrap_or_default();
                let items = if method == "entries" {
                    values
                        .into_iter()
                        .map(|item| RuntimeValue::tuple(vec![item.clone(), item]))
                        .collect()
                } else {
                    values
                };
                Ok(iterator_object(items))
            }
            "forEach" => {
                let callback = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                let values: Vec<RuntimeValue> = collection_entries(receiver)
                    .map(|entries| entries.borrow().clone())
                    .unwrap_or_default();
                for stored in values {
                    self.invoke_callback(
                        callback.clone(),
                        vec![
                            stored.clone(),
                            stored,
                            RuntimeValue::Object(Rc::clone(receiver)),
                        ],
                    )?;
                }
                Ok(RuntimeValue::Undefined)
            }
            "clone" => {
                let entries = collection_entries(receiver)
                    .map(|entries| entries.borrow().clone())
                    .unwrap_or_default();
                let module = receiver
                    .borrow()
                    .get("__builtin_module")
                    .and_then(|value| match value {
                        RuntimeValue::String(module) => Some(module),
                        _ => None,
                    })
                    .unwrap_or_else(|| "std/collections".to_string());
                Ok(collection_object(&module, "Set", entries))
            }
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown Set method `{method}`"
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

fn collection_object(module: &str, name: &str, entries: Vec<RuntimeValue>) -> RuntimeValue {
    let mut object = RuntimeObject::new(None);
    object.set("__builtin", RuntimeValue::String(name.to_string()));
    object.set("__builtin_module", RuntimeValue::String(module.to_string()));
    object.set("__entries", RuntimeValue::array(entries));
    RuntimeValue::Object(Rc::new(RefCell::new(object)))
}

fn collection_entries(receiver: &Rc<RefCell<RuntimeObject>>) -> Option<RuntimeArray> {
    match receiver.borrow().get("__entries") {
        Some(RuntimeValue::Array(entries)) | Some(RuntimeValue::Tuple(entries)) => Some(entries),
        _ => None,
    }
}

fn collection_constructor_entries(
    name: &str,
    args: Vec<RuntimeValue>,
) -> EvalResult<Vec<RuntimeValue>> {
    let Some(source) = args.into_iter().next() else {
        return Ok(Vec::new());
    };
    let items = match &source {
        RuntimeValue::Undefined | RuntimeValue::Null => Vec::new(),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => items.borrow().clone(),
        RuntimeValue::Object(handle) => {
            if let Some(entries) = collection_entries(handle) {
                entries.borrow().clone()
            } else {
                return Err(Signal::Error(EvalError::Trap(format!(
                    "{name} constructor expects an iterable"
                ))));
            }
        }
        other => {
            return Err(Signal::Error(EvalError::Trap(format!(
                "{name} constructor expects an iterable, got {}",
                other.type_name()
            ))));
        }
    };
    if name == "Map" {
        let mut entries = Vec::with_capacity(items.len());
        for item in items {
            let pair = entry_pair(&item).ok_or_else(|| {
                Signal::Error(EvalError::Trap(
                    "Map entry must be a two-element key-value pair".to_string(),
                ))
            })?;
            entries.push(RuntimeValue::tuple(vec![pair.0, pair.1]));
        }
        Ok(entries)
    } else {
        let mut entries = Vec::new();
        for item in items {
            if !entries.iter().any(|stored| key_equals(stored, &item)) {
                entries.push(item);
            }
        }
        Ok(entries)
    }
}

fn entry_pair(value: &RuntimeValue) -> Option<(RuntimeValue, RuntimeValue)> {
    let handle = value.as_sequence()?;
    let items = handle.borrow();
    if items.len() != 2 {
        return None;
    }
    Some((items[0].clone(), items[1].clone()))
}

fn map_insert(entries: &RuntimeArray, key: RuntimeValue, value: RuntimeValue) {
    let mut entries = entries.borrow_mut();
    for entry in entries.iter_mut() {
        let Some((stored_key, _)) = entry_pair(entry) else {
            continue;
        };
        if key_equals(&stored_key, &key) {
            *entry = RuntimeValue::tuple(vec![stored_key, value]);
            return;
        }
    }
    entries.push(RuntimeValue::tuple(vec![key, value]));
}

fn key_equals(left: &RuntimeValue, right: &RuntimeValue) -> bool {
    match (left, right) {
        (RuntimeValue::Float(a), RuntimeValue::Float(b)) if a.is_nan() && b.is_nan() => true,
        _ => left.equals(right),
    }
}

fn iterator_object(items: Vec<RuntimeValue>) -> RuntimeValue {
    let mut object = RuntimeObject::new(None);
    object.set("__iterator_source", RuntimeValue::array(items));
    object.set("__iterator_index", RuntimeValue::Int(0));
    object.set("__iterator_done", RuntimeValue::Bool(false));
    RuntimeValue::Object(Rc::new(RefCell::new(object)))
}

/// Serializes a runtime value to JSON with proper string escaping.
fn json_stringify(value: &RuntimeValue) -> String {
    json_value(value, 0)
}

fn json_value(value: &RuntimeValue, depth: u32) -> String {
    if depth > 128 {
        return "null".to_string();
    }
    match value {
        RuntimeValue::Int(value) => value.to_string(),
        RuntimeValue::Float(value) => {
            if !value.is_finite() {
                "null".to_string()
            } else if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
                format!("{}", *value as i64)
            } else {
                value.to_string()
            }
        }
        RuntimeValue::String(text) => json_string(text),
        RuntimeValue::Bool(value) => value.to_string(),
        RuntimeValue::Null | RuntimeValue::Undefined => "null".to_string(),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
            let items = items
                .borrow()
                .iter()
                .map(|item| json_value(item, depth + 1))
                .collect::<Vec<_>>()
                .join(",");
            format!("[{items}]")
        }
        RuntimeValue::Object(handle) => {
            if let Some(name) = value.builtin_name() {
                if name == "Map" {
                    let fields = collection_entries(handle)
                        .map(|entries| {
                            entries
                                .borrow()
                                .iter()
                                .filter_map(entry_pair)
                                .map(|(key, stored)| {
                                    format!(
                                        "{}:{}",
                                        json_string(&key.stringify()),
                                        json_value(&stored, depth + 1)
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(",")
                        })
                        .unwrap_or_default();
                    return format!("{{{fields}}}");
                }
                if name == "Set" {
                    let items = collection_entries(handle)
                        .map(|entries| {
                            entries
                                .borrow()
                                .iter()
                                .map(|item| json_value(item, depth + 1))
                                .collect::<Vec<_>>()
                                .join(",")
                        })
                        .unwrap_or_default();
                    return format!("[{items}]");
                }
            }
            let mut fields: Vec<(String, RuntimeValue)> = handle
                .borrow()
                .fields
                .iter()
                .filter(|(name, _)| !name.starts_with("__"))
                .map(|(name, value)| (name.clone(), value.clone()))
                .collect();
            fields.sort_by(|left, right| left.0.cmp(&right.0));
            let fields = fields
                .into_iter()
                .map(|(name, field)| {
                    format!("{}:{}", json_string(&name), json_value(&field, depth + 1))
                })
                .collect::<Vec<_>>()
                .join(",");
            format!("{{{fields}}}")
        }
        RuntimeValue::Enum {
            enum_id,
            variant,
            payload,
        } if *enum_id == JSON_VALUE_ENUM => {
            let field = |index: usize| payload.get(index);
            match *variant {
                // JsonValue: Null, Boolean, Number, String, Array, Object
                0 => "null".to_string(),
                1 => field(0)
                    .map(|value| json_value(value, depth + 1))
                    .unwrap_or_else(|| "null".to_string()),
                2 => match field(0) {
                    Some(RuntimeValue::Float(value)) if !value.is_finite() => "null".to_string(),
                    Some(RuntimeValue::Int(value)) => value.to_string(),
                    Some(RuntimeValue::Float(value)) => {
                        if value.fract() == 0.0 && value.abs() < 9_007_199_254_740_992.0 {
                            format!("{}", *value as i64)
                        } else {
                            value.to_string()
                        }
                    }
                    _ => "null".to_string(),
                },
                3 => match field(0) {
                    Some(RuntimeValue::String(text)) => json_string(text),
                    Some(other) => json_string(&other.stringify()),
                    None => "\"\"".to_string(),
                },
                4 => match field(0) {
                    Some(RuntimeValue::Array(items)) | Some(RuntimeValue::Tuple(items)) => {
                        let items = items
                            .borrow()
                            .iter()
                            .map(|item| json_value(item, depth + 1))
                            .collect::<Vec<_>>()
                            .join(",");
                        format!("[{items}]")
                    }
                    _ => "[]".to_string(),
                },
                5 => match field(0) {
                    Some(value @ RuntimeValue::Object(_)) => json_value(value, depth + 1),
                    _ => "{}".to_string(),
                },
                _ => "null".to_string(),
            }
        }
        RuntimeValue::Enum { .. } | RuntimeValue::Closure { .. } => "null".to_string(),
        RuntimeValue::PromiseResolved(_) | RuntimeValue::PromiseRejected(_) => "null".to_string(),
    }
}

fn json_string(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len() + 2);
    escaped.push('"');
    for ch in text.chars() {
        match ch {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\u{08}' => escaped.push_str("\\b"),
            '\u{0c}' => escaped.push_str("\\f"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            ch if (ch as u32) < 0x20 => {
                escaped.push_str(&format!("\\u{:04x}", ch as u32));
            }
            ch => escaped.push(ch),
        }
    }
    escaped.push('"');
    escaped
}
