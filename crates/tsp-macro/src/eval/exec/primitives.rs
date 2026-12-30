//! Built-in array, string, int, float, and iterator operations.
//!
//! Input: the active evaluator state, a frame, and lowered Core IR nodes.
//! Output: runtime values or structured evaluator signals for this responsibility.

use super::helpers::*;
use super::*;
use crate::eval::utf16::{scalar_string, utf16_index_of, utf16_slice};
use tsp_runtime::core::{string, unicode};

impl Evaluator<'_> {
    // ------------------------------------------------------------------
    // Iteration and built-in methods
    // ------------------------------------------------------------------

    pub(super) fn array_method(
        &mut self,
        receiver: RuntimeArray,
        is_tuple: bool,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        match method {
            "push" | "pop" | "shift" | "unshift" | "reverse" | "sort" | "splice" if is_tuple => {
                Err(Signal::Error(EvalError::Trap(format!(
                    "cannot mutate Tuple with `{method}`"
                ))))
            }
            "push" => {
                if !self.capabilities.allow_mutation {
                    return Err(Signal::Error(EvalError::CapabilityDenied("mutation")));
                }
                let mut items = receiver.borrow_mut();
                let new_len = items.len().checked_add(args.len()).ok_or_else(|| {
                    Signal::Error(EvalError::Trap("array length overflow".to_string()))
                })?;
                if new_len > MAX_EVAL_ARRAY_LEN {
                    return Err(Signal::Error(EvalError::Trap(format!(
                        "array length {new_len} exceeds the {MAX_EVAL_ARRAY_LEN}-element limit"
                    ))));
                }
                items.extend(args);
                Ok(RuntimeValue::Int(items.len() as i64))
            }
            "pop" => {
                if !self.capabilities.allow_mutation {
                    return Err(Signal::Error(EvalError::CapabilityDenied("mutation")));
                }
                Ok(receiver
                    .borrow_mut()
                    .pop()
                    .unwrap_or(RuntimeValue::Undefined))
            }
            "shift" => {
                if !self.capabilities.allow_mutation {
                    return Err(Signal::Error(EvalError::CapabilityDenied("mutation")));
                }
                let mut items = receiver.borrow_mut();
                if items.is_empty() {
                    Ok(RuntimeValue::Undefined)
                } else {
                    Ok(items.remove(0))
                }
            }
            "unshift" => {
                if !self.capabilities.allow_mutation {
                    return Err(Signal::Error(EvalError::CapabilityDenied("mutation")));
                }
                let mut items = receiver.borrow_mut();
                let new_len = items.len().checked_add(args.len()).ok_or_else(|| {
                    Signal::Error(EvalError::Trap("array length overflow".to_string()))
                })?;
                if new_len > MAX_EVAL_ARRAY_LEN {
                    return Err(Signal::Error(EvalError::Trap(format!(
                        "array length {new_len} exceeds the {MAX_EVAL_ARRAY_LEN}-element limit"
                    ))));
                }
                items.splice(0..0, args);
                Ok(RuntimeValue::Int(items.len() as i64))
            }
            "reverse" => {
                if !self.capabilities.allow_mutation {
                    return Err(Signal::Error(EvalError::CapabilityDenied("mutation")));
                }
                receiver.borrow_mut().reverse();
                Ok(RuntimeValue::Array(receiver))
            }
            "sort" => {
                if !self.capabilities.allow_mutation {
                    return Err(Signal::Error(EvalError::CapabilityDenied("mutation")));
                }
                let mut items = receiver.borrow().clone();
                items.sort_by(|left, right| {
                    left.compare(right)
                        .unwrap_or_else(|| left.stringify().cmp(&right.stringify()))
                });
                *receiver.borrow_mut() = items;
                Ok(RuntimeValue::Array(receiver))
            }
            "splice" => {
                if !self.capabilities.allow_mutation {
                    return Err(Signal::Error(EvalError::CapabilityDenied("mutation")));
                }
                let len = receiver.borrow().len();
                let start = int_arg(&args, 0, 0)?;
                let start_index = normalize_array_index(start, len);
                let delete_count = match args.get(1) {
                    Some(value) => int_from_value(value)?.max(0) as usize,
                    None => len.saturating_sub(start_index),
                };
                let end = start_index.saturating_add(delete_count).min(len);
                let additions: Vec<RuntimeValue> = args.into_iter().skip(2).collect();
                let new_len = len
                    .saturating_sub(end.saturating_sub(start_index))
                    .checked_add(additions.len())
                    .ok_or_else(|| {
                        Signal::Error(EvalError::Trap("array length overflow".to_string()))
                    })?;
                if new_len > MAX_EVAL_ARRAY_LEN {
                    return Err(Signal::Error(EvalError::Trap(format!(
                        "array length {new_len} exceeds the {MAX_EVAL_ARRAY_LEN}-element limit"
                    ))));
                }
                let removed: Vec<RuntimeValue> = receiver
                    .borrow_mut()
                    .splice(start_index..end, additions)
                    .collect();
                Ok(RuntimeValue::array(removed))
            }
            _ => self.array_read_method(receiver, method, args),
        }
    }

    /// Snapshot-receiving methods that do not mutate the underlying array.
    fn array_read_method(
        &mut self,
        receiver: RuntimeArray,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        let items = receiver.borrow().clone();
        match method {
            "slice" => {
                let start = normalize_array_index(int_arg(&args, 0, 0)?, items.len());
                let end = match args.get(1) {
                    Some(value) => normalize_array_index(int_from_value(value)?, items.len()),
                    None => items.len(),
                };
                let end = end.max(start);
                Ok(RuntimeValue::array(items[start..end].to_vec()))
            }
            "concat" => {
                let mut result = items;
                for arg in args {
                    match arg {
                        RuntimeValue::Array(other) | RuntimeValue::Tuple(other) => {
                            let new_len = result
                                .len()
                                .checked_add(other.borrow().len())
                                .ok_or_else(|| {
                                    Signal::Error(EvalError::Trap(
                                        "array length overflow".to_string(),
                                    ))
                                })?;
                            if new_len > MAX_EVAL_ARRAY_LEN {
                                return Err(Signal::Error(EvalError::Trap(format!(
                                    "array length {new_len} exceeds the {MAX_EVAL_ARRAY_LEN}-element limit"
                                ))));
                            }
                            result.extend(other.borrow().iter().cloned());
                        }
                        other => {
                            if result.len() == MAX_EVAL_ARRAY_LEN {
                                return Err(Signal::Error(EvalError::Trap(format!(
                                    "array length {} exceeds the {MAX_EVAL_ARRAY_LEN}-element limit",
                                    MAX_EVAL_ARRAY_LEN + 1
                                ))));
                            }
                            result.push(other)
                        }
                    }
                }
                Ok(RuntimeValue::array(result))
            }
            "join" => {
                let separator = match args.first() {
                    Some(value) => value.stringify(),
                    None => ",".to_string(),
                };
                let mut text = String::new();
                for (index, item) in items.iter().enumerate() {
                    if index != 0 {
                        append_checked_string(&mut text, &separator)?;
                    }
                    let item = item.stringify();
                    append_checked_string(&mut text, &item)?;
                }
                Ok(RuntimeValue::String(text))
            }
            "includes" => {
                let needle = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                Ok(RuntimeValue::Bool(
                    items.iter().any(|item| item.same_value_zero(&needle)),
                ))
            }
            "indexOf" => {
                let needle = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                let index = items
                    .iter()
                    .position(|item| item.same_value_zero(&needle))
                    .map(|index| index as i64)
                    .unwrap_or(-1);
                Ok(RuntimeValue::Int(index))
            }
            "map" | "filter" | "forEach" => {
                let callback = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                match method {
                    "map" => {
                        let mut mapped = Vec::with_capacity(items.len());
                        for (index, item) in items.into_iter().enumerate() {
                            mapped.push(self.invoke_callback(
                                callback.clone(),
                                vec![item, RuntimeValue::Int(index as i64)],
                            )?);
                        }
                        Ok(RuntimeValue::array(mapped))
                    }
                    "filter" => {
                        let mut kept = Vec::new();
                        for (index, item) in items.into_iter().enumerate() {
                            let keep = self.invoke_callback(
                                callback.clone(),
                                vec![item.clone(), RuntimeValue::Int(index as i64)],
                            )?;
                            if keep.is_truthy() {
                                kept.push(item);
                            }
                        }
                        Ok(RuntimeValue::array(kept))
                    }
                    "forEach" => {
                        for (index, item) in items.into_iter().enumerate() {
                            self.invoke_callback(
                                callback.clone(),
                                vec![item, RuntimeValue::Int(index as i64)],
                            )?;
                        }
                        Ok(RuntimeValue::Undefined)
                    }
                    other => Err(Signal::Error(EvalError::Trap(format!(
                        "unknown array callback method `{other}`"
                    )))),
                }
            }
            "reduce" => {
                let callback = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                let mut iter = items.into_iter();
                let mut accumulator = if let Some(initial) = args.get(1).cloned() {
                    initial
                } else {
                    iter.next().unwrap_or(RuntimeValue::Undefined)
                };
                for item in iter {
                    accumulator =
                        self.invoke_callback(callback.clone(), vec![accumulator, item])?;
                }
                Ok(accumulator)
            }
            "toString" => Ok(RuntimeValue::String(
                RuntimeValue::Array(Rc::clone(&receiver)).stringify(),
            )),
            "iterator" | "values" => Ok(iterator_object(RuntimeValue::Array(receiver))),
            "keys" => Ok(RuntimeValue::array(
                (0..items.len())
                    .map(|index| RuntimeValue::Int(index as i64))
                    .collect(),
            )),
            "at" => {
                let index = int_arg(&args, 0, 0)?;
                let index = if index < 0 {
                    items.len() as i64 + index
                } else {
                    index
                };
                if index < 0 {
                    Ok(RuntimeValue::Undefined)
                } else {
                    Ok(items
                        .get(index as usize)
                        .cloned()
                        .unwrap_or(RuntimeValue::Undefined))
                }
            }
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown Array method `{method}`"
            )))),
        }
    }

    pub(super) fn string_method(
        &mut self,
        text: &str,
        method: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        match method {
            "toString" => Ok(RuntimeValue::String(text.to_string())),
            "toUpperCase" => Ok(RuntimeValue::String(scalar_string(unicode::to_uppercase(
                text.as_bytes(),
            )))),
            "toLowerCase" => Ok(RuntimeValue::String(scalar_string(unicode::to_lowercase(
                text.as_bytes(),
            )))),
            "trim" => Ok(RuntimeValue::String(scalar_string(unicode::trim(
                text.as_bytes(),
            )))),
            "includes" => Ok(RuntimeValue::Bool(
                text.contains(
                    &args
                        .first()
                        .cloned()
                        .unwrap_or(RuntimeValue::Undefined)
                        .stringify(),
                ),
            )),
            "startsWith" => Ok(RuntimeValue::Bool(
                text.starts_with(
                    &args
                        .first()
                        .cloned()
                        .unwrap_or(RuntimeValue::Undefined)
                        .stringify(),
                ),
            )),
            "endsWith" => Ok(RuntimeValue::Bool(
                text.ends_with(
                    &args
                        .first()
                        .cloned()
                        .unwrap_or(RuntimeValue::Undefined)
                        .stringify(),
                ),
            )),
            "indexOf" => {
                let needle = args
                    .first()
                    .cloned()
                    .unwrap_or(RuntimeValue::Undefined)
                    .stringify();
                let position = int_arg(&args, 1, 0)?;
                Ok(RuntimeValue::Int(
                    utf16_index_of(text, &needle, position)
                        .map(|index| index as i64)
                        .unwrap_or(-1),
                ))
            }
            "slice" => {
                let start = int_arg(&args, 0, 0)?;
                let end = match args.get(1) {
                    Some(value) => Some(int_from_value(value)?),
                    None => None,
                };
                Ok(RuntimeValue::String(utf16_slice(text, start, end)))
            }
            "split" => {
                let separator = args
                    .first()
                    .cloned()
                    .unwrap_or(RuntimeValue::Undefined)
                    .stringify();
                let limit = int_arg(&args, 1, -1)?;
                Ok(RuntimeValue::array(
                    string::split(text.as_bytes(), Some(separator.as_bytes()), limit)
                        .into_iter()
                        .map(scalar_string)
                        .map(RuntimeValue::String)
                        .collect(),
                ))
            }
            "repeat" => {
                let count = int_arg(&args, 0, 0)?;
                if count < 0 {
                    return Err(Signal::Error(EvalError::Trap(
                        "String.repeat count cannot be negative".to_string(),
                    )));
                }
                let count = usize::try_from(count).map_err(|_| {
                    Signal::Error(EvalError::Trap(
                        "String.repeat count is out of range".to_string(),
                    ))
                })?;
                let bytes = text.len().checked_mul(count).ok_or_else(|| {
                    Signal::Error(EvalError::Trap(
                        "String.repeat result exceeds the maximum string size".to_string(),
                    ))
                })?;
                if bytes > MAX_EVAL_STRING_BYTES {
                    return Err(Signal::Error(EvalError::Trap(format!(
                        "String.repeat result of {bytes} bytes exceeds the {MAX_EVAL_STRING_BYTES}-byte limit"
                    ))));
                }
                let result = string::repeat(text.as_bytes(), count as i64).map_err(|_| {
                    Signal::Error(EvalError::Trap(
                        "String.repeat result exceeds the maximum string size".to_string(),
                    ))
                })?;
                Ok(RuntimeValue::String(scalar_string(result)))
            }
            "iterator" => Ok(iterator_object(RuntimeValue::array(
                text.chars()
                    .map(|ch| RuntimeValue::String(ch.to_string()))
                    .collect(),
            ))),
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown String method `{method}`"
            )))),
        }
    }

    pub(super) fn iterator_next(
        &mut self,
        receiver: &RuntimeValue,
    ) -> EvalResult<Option<RuntimeValue>> {
        let Some(handle) = receiver.as_object() else {
            return Ok(None);
        };
        let (source, index) = {
            let mut object = handle.borrow_mut();
            let InternalState::Iterator { source, index } = &mut object.internal else {
                return Ok(None);
            };
            let current = *index;
            *index += 1;
            (source.clone(), current)
        };
        let item = match &source {
            RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
                items.borrow().get(index).cloned()
            }
            _ => None,
        };
        if let Some(item) = item {
            Ok(Some(RuntimeValue::Enum {
                enum_id: ITERATOR_RESULT_ENUM,
                variant: 0,
                payload: vec![item],
            }))
        } else {
            Ok(Some(RuntimeValue::Enum {
                enum_id: ITERATOR_RESULT_ENUM,
                variant: 1,
                payload: vec![RuntimeValue::Undefined],
            }))
        }
    }
}

pub(super) fn iterator_object(source: RuntimeValue) -> RuntimeValue {
    RuntimeValue::with_internal(None, InternalState::Iterator { source, index: 0 })
}

fn normalize_array_index(index: i64, len: usize) -> usize {
    if index < 0 {
        (len as i64 + index).max(0) as usize
    } else {
        (index as usize).min(len)
    }
}
