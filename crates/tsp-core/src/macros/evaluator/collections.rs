//! Macro evaluator: `std/collections` arrays, maps, sets and iterators.

use super::*;
use std::cell::RefCell;
use std::cmp::Ordering;
use std::rc::Rc;

pub(in crate::macros) enum CollectionArgs<'a> {
    Ast(&'a [CallArgument]),
    Values(&'a [MacroValue]),
}

pub(in crate::macros) fn std_collection_class(name: &str) -> Option<&'static str> {
    match name {
        "Array" => Some("Array"),
        "Map" => Some("Map"),
        "Set" => Some("Set"),
        "Iterator" => Some("Iterator"),
        _ => None,
    }
}

struct CallbackSpec {
    position: usize,
    optional: bool,
}

impl<'a, 'b> Evaluator<'a, 'b> {
    fn prepare_collection_arguments(
        &mut self,
        span: Span,
        arguments: &CollectionArgs<'_>,
        callbacks: &[CallbackSpec],
    ) -> MacroResult<(Vec<MacroValue>, Vec<Option<MacroCallable>>)> {
        let mut values = Vec::new();
        let mut callable_slots = vec![None; callbacks.len()];
        match arguments {
            CollectionArgs::Ast(arguments) => {
                for (position, argument) in arguments.iter().enumerate() {
                    if let Some(slot) = callbacks
                        .iter()
                        .position(|callback| callback.position == position)
                    {
                        let callable = self.capture_callable_argument(
                            argument,
                            callbacks[slot].optional,
                            span,
                        )?;
                        callable_slots[slot] = callable;
                        values.push(MacroValue::Undefined);
                        continue;
                    }
                    match argument {
                        CallArgument::Expression(expression) => {
                            values.push(self.evaluate_expression(expression)?);
                        }
                        CallArgument::Spread(spread) => {
                            let value = self.evaluate_expression(&spread.argument)?;
                            values.extend(self.iterable_values(&value, spread.span)?);
                        }
                    }
                }
            }
            CollectionArgs::Values(arguments) => {
                for (position, value) in arguments.iter().enumerate() {
                    if let Some(slot) = callbacks
                        .iter()
                        .position(|callback| callback.position == position)
                    {
                        callable_slots[slot] = self.callable_from_value(
                            value.clone(),
                            callbacks[slot].optional,
                            span,
                        )?;
                        values.push(MacroValue::Undefined);
                    } else {
                        values.push(value.clone());
                    }
                }
            }
        }
        Ok((values, callable_slots))
    }

    fn capture_callable_argument(
        &mut self,
        argument: &CallArgument,
        optional: bool,
        span: Span,
    ) -> MacroResult<Option<MacroCallable>> {
        let CallArgument::Expression(expression) = argument else {
            return Err(MacroError::new(
                span,
                "macro-execution",
                "collection callbacks cannot be spread arguments",
            ));
        };
        let expression = crate::compile_time::strip_parenthesized(expression);
        match &expression.kind {
            ExpressionKind::Arrow(arrow) => Ok(Some(MacroCallable::Closure(
                self.closure_from_arrow(arrow, self.this_value.clone(), self.super_value.clone()),
            ))),
            ExpressionKind::Function(function) => Ok(Some(MacroCallable::Closure(
                self.closure_from_function_expression(function),
            ))),
            ExpressionKind::Identifier(identifier) => {
                if let Some(value) = self.lookup(&identifier.name) {
                    let value = value.ok_or_else(|| {
                        MacroError::new(
                            span,
                            "macro-execution",
                            format!("macro binding `{}` is uninitialized", identifier.name),
                        )
                    })?;
                    return self.callable_from_value(value, optional, span);
                }
                if let Some(ImportBinding::Function(reference)) =
                    self.resolve_expression_binding(expression)
                {
                    return Ok(Some(MacroCallable::Function(reference)));
                }
                let value = self.evaluate_expression(expression)?;
                self.callable_from_value(value, optional, span)
            }
            _ => {
                let value = self.evaluate_expression(expression)?;
                self.callable_from_value(value, optional, span)
            }
        }
    }

    fn callable_from_value(
        &self,
        value: MacroValue,
        optional: bool,
        span: Span,
    ) -> MacroResult<Option<MacroCallable>> {
        match value {
            MacroValue::Closure(closure) => Ok(Some(MacroCallable::Closure(closure))),
            MacroValue::Undefined if optional => Ok(None),
            other => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "collection callback must be a function, got {}",
                    other.type_description()
                ),
            )),
        }
    }

    fn invoke_callable(
        &mut self,
        callable: &MacroCallable,
        arguments: Vec<MacroValue>,
        span: Span,
    ) -> MacroResult<MacroValue> {
        match callable {
            MacroCallable::Closure(closure) => {
                self.invoke_closure(&closure.clone(), arguments, span)
            }
            MacroCallable::Function(reference) => {
                let function = &self.world.modules[reference.module].functions[reference.name];
                self.call_user_function(reference.module, function, arguments, span)
            }
        }
    }

    pub(in crate::macros) fn iterable_values(
        &mut self,
        value: &MacroValue,
        span: Span,
    ) -> MacroResult<Vec<MacroValue>> {
        match value {
            MacroValue::Array(array) => Ok(array.snapshot().iter().cloned().collect()),
            MacroValue::String(_) | MacroValue::UnpairedString(_) => {
                let units = value.string_units().map(|units| units.collect::<Vec<_>>());
                crate::evaluation::iteration_values(
                    None,
                    units.map(|units| units.into_iter()),
                    MacroValue::from_utf16_string,
                )
                .map(|values| values.collect())
                .ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-execution",
                        "macro iterable String could not be decoded",
                    )
                })
            }
            MacroValue::Map(map) => Ok(map
                .borrow()
                .iter()
                .map(|(key, value)| MacroValue::Array(vec![key.clone(), value.clone()].into()))
                .collect()),
            MacroValue::Set(set) => Ok(set.borrow().clone()),
            MacroValue::Iterator(iterator) => {
                let mut values = Vec::new();
                while let Some(value) = self.iterator_next(&iterator.clone(), span)? {
                    values.push(value);
                }
                Ok(values)
            }
            other => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "macro operation requires an iterable value, got {}",
                    other.type_description()
                ),
            )),
        }
    }

    pub(in crate::macros) fn make_iterator(
        &mut self,
        value: &MacroValue,
        span: Span,
    ) -> MacroResult<Rc<RefCell<MacroIterator>>> {
        Ok(match value {
            MacroValue::Iterator(iterator) => iterator.clone(),
            MacroValue::Array(array) => new_iterator(MacroIteratorKind::Array {
                array: array.clone(),
                index: 0,
                mode: ArrayIterMode::Values,
            }),
            MacroValue::Map(map) => new_iterator(MacroIteratorKind::Map {
                map: map.clone(),
                index: 0,
                mode: MapIterMode::Entries,
            }),
            MacroValue::Set(set) => new_iterator(MacroIteratorKind::Set {
                set: set.clone(),
                index: 0,
                mode: SetIterMode::Values,
            }),
            MacroValue::String(_) | MacroValue::UnpairedString(_) => {
                let values = self.iterable_values(value, span)?;
                new_iterator(MacroIteratorKind::Values { values, index: 0 })
            }
            other => {
                return Err(MacroError::new(
                    span,
                    "macro-execution",
                    format!(
                        "Iterator requires an iterable source, got {}",
                        other.type_description()
                    ),
                ));
            }
        })
    }

    pub(in crate::macros) fn construct_collection(
        &mut self,
        span: Span,
        class: &str,
        arguments: Vec<MacroValue>,
    ) -> MacroResult<MacroValue> {
        match class {
            "Map" => {
                let entries = match arguments.first() {
                    None | Some(MacroValue::Undefined) => Vec::new(),
                    Some(MacroValue::Null) => {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "Map constructor does not accept null",
                        ));
                    }
                    Some(source) => self.iterable_values(source, span)?,
                };
                let map: Rc<RefCell<Vec<(MacroValue, MacroValue)>>> =
                    Rc::new(RefCell::new(Vec::new()));
                for entry in entries {
                    let MacroValue::Array(pair) = entry else {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "Map constructor requires an iterable of [key, value] pairs",
                        ));
                    };
                    let pair = pair.snapshot();
                    if pair.len() < 2 {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "Map constructor requires [key, value] pairs with two elements",
                        ));
                    }
                    map_insert(&map, pair[0].clone(), pair[1].clone());
                }
                Ok(MacroValue::Map(map))
            }
            "Set" => {
                let values = match arguments.first() {
                    None | Some(MacroValue::Undefined) => Vec::new(),
                    Some(MacroValue::Null) => {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "Set constructor does not accept null",
                        ));
                    }
                    Some(source) => self.iterable_values(source, span)?,
                };
                let set = Rc::new(RefCell::new(Vec::new()));
                {
                    let mut members = set.borrow_mut();
                    for value in values {
                        if !members.iter().any(|member| same_value_zero(member, &value)) {
                            members.push(value);
                        }
                    }
                }
                Ok(MacroValue::Set(set))
            }
            "Array" | "Iterator" => Err(MacroError::new(
                span,
                "macro-execution",
                format!("`{class}` cannot be constructed directly in a macro"),
            )),
            other => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown standard collection class `{other}`"),
            )),
        }
    }

    pub(in crate::macros) fn call_collection_static(
        &mut self,
        span: Span,
        class: &str,
        name: &str,
        arguments: &CollectionArgs<'_>,
    ) -> MacroResult<MacroValue> {
        match (class, name) {
            ("Array", "from") => {
                let (values, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 1,
                        optional: true,
                    }],
                )?;
                let source = values.first().cloned().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-argument-type",
                        "Array.from requires an iterable source",
                    )
                })?;
                let source_values = self.iterable_values(&source, span)?;
                let mut result = Vec::with_capacity(source_values.len());
                for (index, value) in source_values.into_iter().enumerate() {
                    let mapped = match &callbacks[0] {
                        Some(mapper) => self.invoke_callable(
                            mapper,
                            vec![value, MacroValue::Int(index as i64)],
                            span,
                        )?,
                        None => value,
                    };
                    result.push(mapped);
                }
                Ok(MacroValue::Array(result.into()))
            }
            ("Map", "groupBy") => {
                let (values, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 1,
                        optional: false,
                    }],
                )?;
                let source = values.first().cloned().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-argument-type",
                        "Map.groupBy requires an iterable source",
                    )
                })?;
                let callback = callbacks[0].clone().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-argument-type",
                        "Map.groupBy requires a key selector callback",
                    )
                })?;
                let source_values = self.iterable_values(&source, span)?;
                let map: Rc<RefCell<Vec<(MacroValue, MacroValue)>>> =
                    Rc::new(RefCell::new(Vec::new()));
                for (index, value) in source_values.into_iter().enumerate() {
                    let key = self.invoke_callable(
                        &callback,
                        vec![value.clone(), MacroValue::Int(index as i64)],
                        span,
                    )?;
                    let existing = {
                        let entries = map.borrow();
                        entries
                            .iter()
                            .position(|(candidate, _)| same_value_zero(candidate, &key))
                            .and_then(|position| entries[position].1.clone().into_array())
                    };
                    if let Some(array) = existing {
                        array
                            .push(value)
                            .map_err(|message| MacroError::new(span, "macro-execution", message))?;
                    } else {
                        let array: EvalArray<MacroValue> = vec![value].into();
                        map_insert(&map, key, MacroValue::Array(array));
                    }
                }
                Ok(MacroValue::Map(map))
            }
            ("Iterator", "from") => {
                let (values, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let source = values.first().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-argument-type",
                        "Iterator.from requires a source",
                    )
                })?;
                Ok(MacroValue::Iterator(self.make_iterator(source, span)?))
            }
            ("Iterator", "concat") => {
                let (values, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                Ok(MacroValue::Iterator(new_iterator(
                    MacroIteratorKind::Concat {
                        sources: values,
                        index: 0,
                        current: None,
                    },
                )))
            }
            (class, name) => Err(MacroError::new(
                span,
                "macro-execution",
                format!("`{class}.{name}` is not a supported standard collection static method"),
            )),
        }
    }

    pub(in crate::macros) fn call_collection_method(
        &mut self,
        span: Span,
        receiver: MacroValue,
        name: &str,
        arguments: &CollectionArgs<'_>,
    ) -> MacroResult<MacroValue> {
        match receiver {
            MacroValue::Array(values) => {
                self.call_collection_array_method(span, values, name, arguments)
            }
            MacroValue::Map(map) => self.call_collection_map_method(span, map, name, arguments),
            MacroValue::Set(set) => self.call_collection_set_method(span, set, name, arguments),
            MacroValue::Iterator(iterator) => {
                self.call_collection_iterator_method(span, iterator, name, arguments)
            }
            other => Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "{} does not support collection method `{name}`",
                    other.type_description()
                ),
            )),
        }
    }

    pub(in crate::macros) fn call_collection_method_values(
        &mut self,
        span: Span,
        receiver: MacroValue,
        name: &str,
        arguments: &[MacroValue],
    ) -> MacroResult<MacroValue> {
        self.call_collection_method(span, receiver, name, &CollectionArgs::Values(arguments))
    }

    fn call_collection_array_method(
        &mut self,
        span: Span,
        values: EvalArray<MacroValue>,
        name: &str,
        arguments: &CollectionArgs<'_>,
    ) -> MacroResult<MacroValue> {
        match name {
            "push" => {
                let (items, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                for item in items {
                    values
                        .push(item)
                        .map_err(|message| MacroError::new(span, "macro-execution", message))?;
                }
                Ok(MacroValue::Int(values.len() as i64))
            }
            "pop" => values
                .pop()
                .map(|value| value.unwrap_or(MacroValue::Undefined))
                .map_err(|message| MacroError::new(span, "macro-execution", message)),
            "shift" => values
                .shift()
                .map(|value| value.unwrap_or(MacroValue::Undefined))
                .map_err(|message| MacroError::new(span, "macro-execution", message)),
            "unshift" => {
                let (items, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                values
                    .unshift(items)
                    .map(|len| MacroValue::Int(len as i64))
                    .map_err(|message| MacroError::new(span, "macro-execution", message))
            }
            "join" | "toString" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let separator = match args.first() {
                    None | Some(MacroValue::Undefined) => ",".to_owned(),
                    Some(value) => macro_value_to_string(value, span)?
                        .to_utf8()
                        .unwrap_or_default(),
                };
                let mut parts = Vec::new();
                for value in values.snapshot().iter() {
                    if matches!(
                        value,
                        MacroValue::Undefined | MacroValue::Void | MacroValue::Null
                    ) {
                        parts.push(String::new());
                    } else {
                        parts.push(
                            macro_value_to_string(value, span)?
                                .to_utf8()
                                .unwrap_or_default(),
                        );
                    }
                }
                Ok(MacroValue::String(parts.join(&separator)))
            }
            "slice" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let snapshot = values.snapshot();
                let len = snapshot.len() as i64;
                let start = normalize_index(args.first(), len, 0, span, "Array.slice")?;
                let end = normalize_index(args.get(1), len, len, span, "Array.slice")?;
                let mut result = Vec::new();
                if start < end {
                    result.extend(snapshot[start as usize..end as usize].iter().cloned());
                }
                Ok(MacroValue::Array(result.into()))
            }
            "concat" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let mut result: Vec<MacroValue> = values.snapshot().iter().cloned().collect();
                for arg in args {
                    match arg {
                        MacroValue::Array(items) => result.extend(items.snapshot().iter().cloned()),
                        other => result.push(other),
                    }
                }
                Ok(MacroValue::Array(result.into()))
            }
            "includes" | "firstIndexOf" | "indexOf" | "lastIndexOf" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let needle = args.first().cloned().unwrap_or(MacroValue::Undefined);
                let snapshot = values.snapshot();
                let len = snapshot.len() as i64;
                if name == "lastIndexOf" {
                    let start = match args.get(1) {
                        None => len - 1,
                        Some(MacroValue::Undefined) => len - 1,
                        Some(value) => {
                            let raw = integer_argument(value, span, "Array.lastIndexOf")?;
                            if raw < 0 {
                                (len + raw).max(-1)
                            } else {
                                raw.min(len - 1)
                            }
                        }
                    };
                    let mut found = None;
                    if start >= 0 {
                        for index in (0..=start as usize).rev() {
                            if let Some(item) = snapshot.get(index) {
                                if macro_values_equal(item, &needle) {
                                    found = Some(index);
                                    break;
                                }
                            }
                        }
                    }
                    return Ok(MacroValue::Int(found.map_or(-1, |index| index as i64)));
                }
                let start = match args.get(1) {
                    None | Some(MacroValue::Undefined) => 0,
                    Some(value) => {
                        let raw = integer_argument(value, span, &format!("Array.{name}"))?;
                        if raw < 0 {
                            (len + raw).max(0)
                        } else {
                            raw.min(len)
                        }
                    }
                };
                let found = (start as usize..snapshot.len()).find(|index| {
                    if name == "includes" {
                        same_value_zero(&snapshot[*index], &needle)
                    } else {
                        macro_values_equal(&snapshot[*index], &needle)
                    }
                });
                if name == "includes" {
                    Ok(MacroValue::Boolean(found.is_some()))
                } else {
                    Ok(MacroValue::Int(found.map_or(-1, |index| index as i64)))
                }
            }
            "at" | "get" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let snapshot = values.snapshot();
                let index = match args.first() {
                    None | Some(MacroValue::Undefined) => 0,
                    Some(MacroValue::Int(index)) => *index,
                    Some(MacroValue::UInt(index)) => i64::try_from(*index).map_err(|_| {
                        MacroError::new(span, "macro-execution", "array index overflow")
                    })?,
                    Some(MacroValue::Float(index)) => {
                        if !index.is_finite() || index.fract() != 0.0 {
                            return Ok(MacroValue::Undefined);
                        }
                        *index as i64
                    }
                    Some(other) => {
                        return Err(MacroError::new(
                            span,
                            "macro-argument-type",
                            format!(
                                "Array.{name} expects an Int index, got {}",
                                other.type_description()
                            ),
                        ));
                    }
                };
                let index = if index < 0 {
                    snapshot.len() as i64 + index
                } else {
                    index
                };
                if index < 0 || index as usize >= snapshot.len() {
                    if name == "get" {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            format!("array index {index} is out of bounds"),
                        ));
                    }
                    Ok(MacroValue::Undefined)
                } else {
                    Ok(snapshot[index as usize].clone())
                }
            }
            "set" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let index = args.first().ok_or_else(|| {
                    MacroError::new(span, "macro-execution", "Array.set requires an index")
                })?;
                let index = integer_argument(index, span, "Array.set")?;
                if index < 0 || index as usize >= values.len() {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("array index {index} is out of bounds"),
                    ));
                }
                let mut snapshot = values.snapshot().to_vec();
                snapshot[index as usize] = args.get(1).cloned().unwrap_or(MacroValue::Undefined);
                values
                    .replace_elements(snapshot)
                    .map_err(|message| MacroError::new(span, "macro-execution", message))?;
                Ok(MacroValue::Undefined)
            }
            "reverse" => {
                let mut snapshot: Vec<MacroValue> = values.snapshot().iter().cloned().collect();
                snapshot.reverse();
                values
                    .replace_elements(snapshot)
                    .map_err(|message| MacroError::new(span, "macro-execution", message))?;
                Ok(MacroValue::Array(values))
            }
            "toReversed" => {
                let mut snapshot: Vec<MacroValue> = values.snapshot().iter().cloned().collect();
                snapshot.reverse();
                Ok(MacroValue::Array(snapshot.into()))
            }
            "fill" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let fill = args.first().cloned().unwrap_or(MacroValue::Undefined);
                let len = values.len() as i64;
                let start = normalize_index(args.get(1), len, 0, span, "Array.fill")?;
                let end = normalize_index(args.get(2), len, len, span, "Array.fill")?;
                let mut snapshot = values.snapshot().to_vec();
                if start < end {
                    for slot in &mut snapshot[start as usize..end as usize] {
                        *slot = fill.clone();
                    }
                }
                values
                    .replace_elements(snapshot)
                    .map_err(|message| MacroError::new(span, "macro-execution", message))?;
                Ok(MacroValue::Array(values))
            }
            "copyWithin" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let len = values.len() as i64;
                let target = normalize_index(args.first(), len, 0, span, "Array.copyWithin")?;
                let start = normalize_index(args.get(1), len, 0, span, "Array.copyWithin")?;
                let end = normalize_index(args.get(2), len, len, span, "Array.copyWithin")?;
                let snapshot = values.snapshot();
                let mut result = snapshot.to_vec();
                let count = (end - start).min(len - target);
                if count > 0 {
                    let source = snapshot[start as usize..(start + count) as usize].to_vec();
                    result[target as usize..(target + count) as usize].clone_from_slice(&source);
                }
                values
                    .replace_elements(result)
                    .map_err(|message| MacroError::new(span, "macro-execution", message))?;
                Ok(MacroValue::Array(values))
            }
            "splice" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                if args.is_empty() {
                    return Ok(MacroValue::Array(Vec::new().into()));
                }
                let len = values.len() as i64;
                let start = normalize_index(args.first(), len, 0, span, "Array.splice")?;
                let delete_count = if args.len() == 1 {
                    len - start
                } else {
                    match args.get(1) {
                        None | Some(MacroValue::Undefined) => 0,
                        Some(value) => {
                            let raw = integer_argument(value, span, "Array.splice")?;
                            if raw < 0 {
                                0
                            } else {
                                raw.min(len - start)
                            }
                        }
                    }
                };
                let snapshot = values.snapshot();
                let removed: Vec<MacroValue> =
                    snapshot[start as usize..(start + delete_count) as usize].to_vec();
                let mut result = Vec::with_capacity(
                    snapshot.len() - removed.len() + args.len().saturating_sub(2),
                );
                result.extend(snapshot[..start as usize].iter().cloned());
                result.extend(args.iter().skip(2).cloned());
                result.extend(snapshot[(start + delete_count) as usize..].iter().cloned());
                values
                    .replace_elements(result)
                    .map_err(|message| MacroError::new(span, "macro-execution", message))?;
                Ok(MacroValue::Array(removed.into()))
            }
            "toSpliced" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let snapshot = values.snapshot();
                if args.is_empty() {
                    return Ok(MacroValue::Array(snapshot.to_vec().into()));
                }
                let len = snapshot.len() as i64;
                let start = normalize_index(args.first(), len, 0, span, "Array.toSpliced")?;
                let skip_count = if args.len() == 1 {
                    len - start
                } else {
                    match args.get(1) {
                        None | Some(MacroValue::Undefined) => 0,
                        Some(value) => {
                            let raw = integer_argument(value, span, "Array.toSpliced")?;
                            if raw < 0 {
                                0
                            } else {
                                raw.min(len - start)
                            }
                        }
                    }
                };
                let mut result = Vec::new();
                result.extend(snapshot[..start as usize].iter().cloned());
                result.extend(args.iter().skip(2).cloned());
                result.extend(snapshot[(start + skip_count) as usize..].iter().cloned());
                Ok(MacroValue::Array(result.into()))
            }
            "with" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let index = args.first().ok_or_else(|| {
                    MacroError::new(span, "macro-execution", "Array.with requires an index")
                })?;
                let index = integer_argument(index, span, "Array.with")?;
                let len = values.len() as i64;
                let index = if index < 0 { len + index } else { index };
                if index < 0 || index >= len {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("array index {index} is out of bounds"),
                    ));
                }
                let mut result = values.snapshot().to_vec();
                result[index as usize] = args.get(1).cloned().unwrap_or(MacroValue::Undefined);
                Ok(MacroValue::Array(result.into()))
            }
            "flat" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let depth = match args.first() {
                    None => usize::MAX,
                    Some(MacroValue::Undefined) => 1,
                    Some(value) => {
                        let depth = integer_argument(value, span, "Array.flat")?;
                        if depth < 0 {
                            return Err(MacroError::new(
                                span,
                                "macro-execution",
                                "Array.flat depth must be non-negative",
                            ));
                        }
                        depth as usize
                    }
                };
                let mut result = Vec::new();
                flatten_array(&values, depth, &mut result);
                Ok(MacroValue::Array(result.into()))
            }
            "map" | "filter" | "flatMap" | "forEach" | "every" | "some" | "findFirst"
            | "findFirstIndex" | "find" | "findIndex" => {
                let (_, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 0,
                        optional: false,
                    }],
                )?;
                let callback = required_callback(&callbacks, 0, name, span)?;
                let initial_len = values.len();
                let mut mapped = Vec::new();
                let mut result = None;
                for index in 0..initial_len {
                    let snapshot = values.snapshot();
                    let Some(value) = snapshot.get(index).cloned() else {
                        continue;
                    };
                    self.state.tick(span)?;
                    let callback_result = self.invoke_callable(
                        &callback,
                        vec![
                            value.clone(),
                            MacroValue::Int(index as i64),
                            MacroValue::Array(values.clone()),
                        ],
                        span,
                    )?;
                    match name {
                        "map" => mapped.push(callback_result),
                        "filter" => {
                            if truthy(&callback_result) {
                                mapped.push(value);
                            }
                        }
                        "flatMap" => match callback_result {
                            MacroValue::Array(items) => {
                                mapped.extend(items.snapshot().iter().cloned());
                            }
                            other => mapped.push(other),
                        },
                        "forEach" => {}
                        "every" => {
                            if !truthy(&callback_result) {
                                result = Some(MacroValue::Boolean(false));
                                break;
                            }
                        }
                        "some" => {
                            if truthy(&callback_result) {
                                result = Some(MacroValue::Boolean(true));
                                break;
                            }
                        }
                        "findFirst" | "find" => {
                            if truthy(&callback_result) {
                                result = Some(value);
                                break;
                            }
                        }
                        "findFirstIndex" | "findIndex" => {
                            if truthy(&callback_result) {
                                result = Some(MacroValue::Int(index as i64));
                                break;
                            }
                        }
                        _ => unreachable!(),
                    }
                }
                Ok(match name {
                    "map" | "filter" | "flatMap" => MacroValue::Array(mapped.into()),
                    "forEach" => MacroValue::Undefined,
                    "every" => result.unwrap_or(MacroValue::Boolean(true)),
                    "some" => result.unwrap_or(MacroValue::Boolean(false)),
                    "findFirst" | "find" => result.unwrap_or(MacroValue::Undefined),
                    "findFirstIndex" | "findIndex" => result.unwrap_or(MacroValue::Int(-1)),
                    _ => unreachable!(),
                })
            }
            "findLast" | "findLastIndex" => {
                let (_, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 0,
                        optional: false,
                    }],
                )?;
                let callback = required_callback(&callbacks, 0, name, span)?;
                let initial_len = values.len();
                let mut result = None;
                for index in (0..initial_len).rev() {
                    let snapshot = values.snapshot();
                    let Some(value) = snapshot.get(index).cloned() else {
                        continue;
                    };
                    self.state.tick(span)?;
                    let matched = truthy(&self.invoke_callable(
                        &callback,
                        vec![
                            value.clone(),
                            MacroValue::Int(index as i64),
                            MacroValue::Array(values.clone()),
                        ],
                        span,
                    )?);
                    if matched {
                        result = Some(if name == "findLast" {
                            value
                        } else {
                            MacroValue::Int(index as i64)
                        });
                        break;
                    }
                }
                Ok(result.unwrap_or_else(|| {
                    if name == "findLast" {
                        MacroValue::Undefined
                    } else {
                        MacroValue::Int(-1)
                    }
                }))
            }
            "reduce" | "reduceRight" => {
                let (args, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 0,
                        optional: false,
                    }],
                )?;
                let callback = required_callback(&callbacks, 0, name, span)?;
                let snapshot = values.snapshot();
                let has_initial = args.len() > 1;
                let right = name == "reduceRight";
                let (mut accumulator, indices): (MacroValue, Vec<usize>) = if right {
                    if has_initial {
                        (args[1].clone(), (0..snapshot.len()).rev().collect())
                    } else {
                        let Some(last) = snapshot.last().cloned() else {
                            return Err(empty_reduce_error(span, name));
                        };
                        (last, (0..snapshot.len().saturating_sub(1)).rev().collect())
                    }
                } else if has_initial {
                    (args[1].clone(), (0..snapshot.len()).collect())
                } else {
                    let Some(first) = snapshot.first().cloned() else {
                        return Err(empty_reduce_error(span, name));
                    };
                    (first, (1..snapshot.len()).collect())
                };
                for index in indices {
                    self.state.tick(span)?;
                    accumulator = self.invoke_callable(
                        &callback,
                        vec![
                            accumulator,
                            snapshot[index].clone(),
                            MacroValue::Int(index as i64),
                            MacroValue::Array(values.clone()),
                        ],
                        span,
                    )?;
                }
                Ok(accumulator)
            }
            "sort" | "toSorted" => {
                let (_, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 0,
                        optional: true,
                    }],
                )?;
                let snapshot = values.snapshot().to_vec();
                let comparator = callbacks[0].clone();
                let sorted = stable_sort(snapshot, &mut |left, right| match &comparator {
                    Some(comparator) => {
                        let result = self.invoke_callable(
                            comparator,
                            vec![left.clone(), right.clone()],
                            span,
                        )?;
                        ordering_from_value(&result, span)
                    }
                    None => natural_compare(left, right, span),
                })?;
                if name == "sort" {
                    values
                        .replace_elements(sorted)
                        .map_err(|message| MacroError::new(span, "macro-execution", message))?;
                    Ok(MacroValue::Array(values))
                } else {
                    Ok(MacroValue::Array(sorted.into()))
                }
            }
            "entries" | "keys" | "values" | "iterator" => {
                let mode = match name {
                    "keys" => ArrayIterMode::Keys,
                    "entries" => ArrayIterMode::Entries,
                    _ => ArrayIterMode::Values,
                };
                Ok(MacroValue::Iterator(new_iterator(
                    MacroIteratorKind::Array {
                        array: values,
                        index: 0,
                        mode,
                    },
                )))
            }
            "clone" => Ok(MacroValue::Array(values.snapshot().to_vec().into())),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown Array method `{name}`"),
            )),
        }
    }

    fn call_collection_map_method(
        &mut self,
        span: Span,
        map: Rc<RefCell<Vec<(MacroValue, MacroValue)>>>,
        name: &str,
        arguments: &CollectionArgs<'_>,
    ) -> MacroResult<MacroValue> {
        match name {
            "size" => Ok(MacroValue::Int(map.borrow().len() as i64)),
            "get" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let key = args.first().cloned().unwrap_or(MacroValue::Undefined);
                Ok(map_get(&map, &key).unwrap_or(MacroValue::Undefined))
            }
            "has" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let key = args.first().cloned().unwrap_or(MacroValue::Undefined);
                Ok(MacroValue::Boolean(map_has(&map, &key)))
            }
            "set" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let key = args.first().cloned().unwrap_or(MacroValue::Undefined);
                let value = args.get(1).cloned().unwrap_or(MacroValue::Undefined);
                map_insert(&map, key, value);
                Ok(MacroValue::Map(map))
            }
            "delete" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let key = args.first().cloned().unwrap_or(MacroValue::Undefined);
                let mut entries = map.borrow_mut();
                let found = entries
                    .iter()
                    .position(|(candidate, _)| same_value_zero(candidate, &key));
                if let Some(position) = found {
                    entries.remove(position);
                    Ok(MacroValue::Boolean(true))
                } else {
                    Ok(MacroValue::Boolean(false))
                }
            }
            "clear" => {
                map.borrow_mut().clear();
                Ok(MacroValue::Undefined)
            }
            "getOrInsert" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let key = args.first().cloned().unwrap_or(MacroValue::Undefined);
                let value = args.get(1).cloned().unwrap_or(MacroValue::Undefined);
                if let Some(existing) = map_get(&map, &key) {
                    Ok(existing)
                } else {
                    map.borrow_mut().push((key, value.clone()));
                    Ok(value)
                }
            }
            "getOrInsertComputed" => {
                let (args, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 1,
                        optional: false,
                    }],
                )?;
                let key = args.first().cloned().unwrap_or(MacroValue::Undefined);
                if let Some(existing) = map_get(&map, &key) {
                    return Ok(existing);
                }
                let callback = required_callback(&callbacks, 0, name, span)?;
                let normalized_key = if let MacroValue::Float(value) = key {
                    if value == 0.0 {
                        MacroValue::Float(0.0)
                    } else {
                        MacroValue::Float(value)
                    }
                } else {
                    key.clone()
                };
                let computed =
                    self.invoke_callable(&callback, vec![normalized_key.clone()], span)?;
                let mut entries = map.borrow_mut();
                if let Some((_, value)) = entries
                    .iter_mut()
                    .find(|(candidate, _)| same_value_zero(candidate, &key))
                {
                    *value = computed.clone();
                } else {
                    entries.push((key, computed.clone()));
                }
                Ok(computed)
            }
            "forEach" => {
                let (_, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 0,
                        optional: false,
                    }],
                )?;
                let callback = required_callback(&callbacks, 0, name, span)?;
                let mut index = 0;
                loop {
                    let entry = map.borrow().get(index).cloned();
                    let Some((key, value)) = entry else {
                        break;
                    };
                    self.state.tick(span)?;
                    self.invoke_callable(
                        &callback,
                        vec![value, key.clone(), MacroValue::Map(map.clone())],
                        span,
                    )?;
                    let still_at_index = map
                        .borrow()
                        .get(index)
                        .is_some_and(|(candidate, _)| same_value_zero(candidate, &key));
                    if still_at_index {
                        index += 1;
                    }
                }
                Ok(MacroValue::Undefined)
            }
            "keys" | "values" | "entries" | "iterator" => {
                let mode = match name {
                    "keys" => MapIterMode::Keys,
                    "values" => MapIterMode::Values,
                    _ => MapIterMode::Entries,
                };
                Ok(MacroValue::Iterator(new_iterator(MacroIteratorKind::Map {
                    map,
                    index: 0,
                    mode,
                })))
            }
            "clone" => Ok(MacroValue::Map(Rc::new(RefCell::new(map.borrow().clone())))),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown Map method `{name}`"),
            )),
        }
    }

    fn call_collection_set_method(
        &mut self,
        span: Span,
        set: Rc<RefCell<Vec<MacroValue>>>,
        name: &str,
        arguments: &CollectionArgs<'_>,
    ) -> MacroResult<MacroValue> {
        match name {
            "size" => Ok(MacroValue::Int(set.borrow().len() as i64)),
            "add" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let value = args.first().cloned().unwrap_or(MacroValue::Undefined);
                let mut members = set.borrow_mut();
                if !members.iter().any(|member| same_value_zero(member, &value)) {
                    members.push(value);
                }
                drop(members);
                Ok(MacroValue::Set(set))
            }
            "has" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let value = args.first().cloned().unwrap_or(MacroValue::Undefined);
                Ok(MacroValue::Boolean(
                    set.borrow()
                        .iter()
                        .any(|member| same_value_zero(member, &value)),
                ))
            }
            "delete" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let value = args.first().cloned().unwrap_or(MacroValue::Undefined);
                let mut members = set.borrow_mut();
                let found = members
                    .iter()
                    .position(|member| same_value_zero(member, &value));
                if let Some(position) = found {
                    members.remove(position);
                    Ok(MacroValue::Boolean(true))
                } else {
                    Ok(MacroValue::Boolean(false))
                }
            }
            "clear" => {
                set.borrow_mut().clear();
                Ok(MacroValue::Undefined)
            }
            "union"
            | "intersection"
            | "difference"
            | "symmetricDifference"
            | "isSubsetOf"
            | "isSupersetOf"
            | "isDisjointFrom" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let other = args.first().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-execution",
                        format!("Set.{name} requires a set-like argument"),
                    )
                })?;
                let other_members = set_like_members(other, span)?;
                let members = set.borrow().clone();
                let contains = |list: &[MacroValue], value: &MacroValue| {
                    list.iter()
                        .any(|candidate| same_value_zero(candidate, value))
                };
                let result = match name {
                    "union" => {
                        let mut result = members.clone();
                        for value in other_members {
                            if !contains(&result, &value) {
                                result.push(value);
                            }
                        }
                        result
                    }
                    "intersection" => {
                        if members.len() <= other_members.len() {
                            members
                                .into_iter()
                                .filter(|value| contains(&other_members, value))
                                .collect()
                        } else {
                            other_members
                                .into_iter()
                                .filter(|value| contains(&members, value))
                                .collect()
                        }
                    }
                    "difference" => members
                        .into_iter()
                        .filter(|value| !contains(&other_members, value))
                        .collect(),
                    "symmetricDifference" => {
                        let mut result: Vec<MacroValue> = members
                            .iter()
                            .filter(|value| !contains(&other_members, value))
                            .cloned()
                            .collect();
                        for value in other_members {
                            if !contains(&members, &value) && !contains(&result, &value) {
                                result.push(value);
                            }
                        }
                        result
                    }
                    "isSubsetOf" => {
                        return Ok(MacroValue::Boolean(
                            members.len() <= other_members.len()
                                && members.iter().all(|value| contains(&other_members, value)),
                        ));
                    }
                    "isSupersetOf" => {
                        return Ok(MacroValue::Boolean(
                            other_members.iter().all(|value| contains(&members, value)),
                        ));
                    }
                    "isDisjointFrom" => {
                        let disjoint = if members.len() <= other_members.len() {
                            members.iter().all(|value| !contains(&other_members, value))
                        } else {
                            other_members.iter().all(|value| !contains(&members, value))
                        };
                        return Ok(MacroValue::Boolean(disjoint));
                    }
                    _ => unreachable!(),
                };
                Ok(MacroValue::Set(Rc::new(RefCell::new(result))))
            }
            "forEach" => {
                let (_, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 0,
                        optional: false,
                    }],
                )?;
                let callback = required_callback(&callbacks, 0, name, span)?;
                let mut index = 0;
                loop {
                    let value = set.borrow().get(index).cloned();
                    let Some(value) = value else {
                        break;
                    };
                    self.state.tick(span)?;
                    self.invoke_callable(
                        &callback,
                        vec![value.clone(), value.clone(), MacroValue::Set(set.clone())],
                        span,
                    )?;
                    let still_at_index = set
                        .borrow()
                        .get(index)
                        .is_some_and(|candidate| same_value_zero(candidate, &value));
                    if still_at_index {
                        index += 1;
                    }
                }
                Ok(MacroValue::Undefined)
            }
            "keys" | "values" | "entries" | "iterator" => {
                let mode = if name == "entries" {
                    SetIterMode::Entries
                } else {
                    SetIterMode::Values
                };
                Ok(MacroValue::Iterator(new_iterator(MacroIteratorKind::Set {
                    set,
                    index: 0,
                    mode,
                })))
            }
            "clone" => Ok(MacroValue::Set(Rc::new(RefCell::new(set.borrow().clone())))),
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown Set method `{name}`"),
            )),
        }
    }

    fn call_collection_iterator_method(
        &mut self,
        span: Span,
        iterator: Rc<RefCell<MacroIterator>>,
        name: &str,
        arguments: &CollectionArgs<'_>,
    ) -> MacroResult<MacroValue> {
        match name {
            "next" => Ok(iterator_result(self.iterator_next(&iterator, span)?)),
            "dispose" => {
                self.dispose_iterator(&iterator);
                Ok(MacroValue::Undefined)
            }
            "iterator" => Ok(MacroValue::Iterator(iterator)),
            "map" | "filter" | "flatMap" => {
                let (_, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 0,
                        optional: false,
                    }],
                )?;
                let callback = required_callback(&callbacks, 0, name, span)?;
                let kind = match name {
                    "map" => MacroIteratorKind::MapLazy {
                        inner: iterator,
                        mapper: callback,
                        index: 0,
                    },
                    "filter" => MacroIteratorKind::FilterLazy {
                        inner: iterator,
                        predicate: callback,
                        index: 0,
                    },
                    _ => MacroIteratorKind::FlatMapLazy {
                        inner: iterator,
                        mapper: callback,
                        index: 0,
                        current: None,
                    },
                };
                Ok(MacroValue::Iterator(new_iterator(kind)))
            }
            "take" | "drop" => {
                let (args, _) = self.prepare_collection_arguments(span, arguments, &[])?;
                let limit = args.first().ok_or_else(|| {
                    MacroError::new(
                        span,
                        "macro-argument-type",
                        format!("Iterator.{name} requires a limit"),
                    )
                })?;
                let limit = integer_argument(limit, span, &format!("Iterator.{name}"))?;
                if limit < 0 {
                    return Err(MacroError::new(
                        span,
                        "macro-execution",
                        format!("Iterator.{name} limit must be non-negative"),
                    ));
                }
                let limit = usize::try_from(limit).unwrap_or(usize::MAX);
                let kind = if name == "take" {
                    MacroIteratorKind::TakeLazy {
                        inner: iterator,
                        remaining: limit,
                    }
                } else {
                    MacroIteratorKind::DropLazy {
                        inner: iterator,
                        remaining: limit,
                    }
                };
                Ok(MacroValue::Iterator(new_iterator(kind)))
            }
            "forEach" => {
                let (_, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 0,
                        optional: false,
                    }],
                )?;
                let callback = required_callback(&callbacks, 0, name, span)?;
                let mut index = 0i64;
                while let Some(value) = self.iterator_next(&iterator, span)? {
                    self.state.tick(span)?;
                    self.invoke_callable(&callback, vec![value, MacroValue::Int(index)], span)?;
                    index += 1;
                }
                Ok(MacroValue::Undefined)
            }
            "reduce" => {
                let (args, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 0,
                        optional: false,
                    }],
                )?;
                let callback = required_callback(&callbacks, 0, name, span)?;
                let has_initial = args.len() > 1;
                let mut index = 0i64;
                let mut accumulator = if has_initial {
                    args[1].clone()
                } else {
                    let Some(first) = self.iterator_next(&iterator, span)? else {
                        return Err(MacroError::new(
                            span,
                            "macro-execution",
                            "Iterator.reduce of an empty iterator requires an initial value",
                        ));
                    };
                    index = 1;
                    first
                };
                while let Some(value) = self.iterator_next(&iterator, span)? {
                    self.state.tick(span)?;
                    accumulator = self.invoke_callable(
                        &callback,
                        vec![accumulator, value, MacroValue::Int(index)],
                        span,
                    )?;
                    index += 1;
                }
                Ok(accumulator)
            }
            "toArray" => {
                let mut values = Vec::new();
                while let Some(value) = self.iterator_next(&iterator, span)? {
                    values.push(value);
                }
                Ok(MacroValue::Array(values.into()))
            }
            "every" | "some" | "find" => {
                let (_, callbacks) = self.prepare_collection_arguments(
                    span,
                    arguments,
                    &[CallbackSpec {
                        position: 0,
                        optional: false,
                    }],
                )?;
                let callback = required_callback(&callbacks, 0, name, span)?;
                let mut index = 0i64;
                while let Some(value) = self.iterator_next(&iterator, span)? {
                    self.state.tick(span)?;
                    let matched = truthy(&self.invoke_callable(
                        &callback,
                        vec![value.clone(), MacroValue::Int(index)],
                        span,
                    )?);
                    match name {
                        "every" if !matched => {
                            self.dispose_iterator(&iterator);
                            return Ok(MacroValue::Boolean(false));
                        }
                        "some" if matched => {
                            self.dispose_iterator(&iterator);
                            return Ok(MacroValue::Boolean(true));
                        }
                        "find" if matched => {
                            self.dispose_iterator(&iterator);
                            return Ok(value);
                        }
                        _ => {}
                    }
                    index += 1;
                }
                Ok(match name {
                    "every" => MacroValue::Boolean(true),
                    "some" => MacroValue::Boolean(false),
                    _ => MacroValue::Undefined,
                })
            }
            _ => Err(MacroError::new(
                span,
                "macro-execution",
                format!("unknown Iterator method `{name}`"),
            )),
        }
    }

    pub(in crate::macros) fn iterator_next(
        &mut self,
        iterator: &Rc<RefCell<MacroIterator>>,
        span: Span,
    ) -> MacroResult<Option<MacroValue>> {
        loop {
            let kind = {
                let state = iterator.borrow();
                if state.done {
                    return Ok(None);
                }
                state.kind.clone()
            };
            match kind {
                MacroIteratorKind::Values { values, index } => {
                    let Some(value) = values.get(index).cloned() else {
                        finish_iterator(iterator);
                        return Ok(None);
                    };
                    let mut state = iterator.borrow_mut();
                    if state.done {
                        return Ok(None);
                    }
                    state.kind = MacroIteratorKind::Values {
                        values,
                        index: index + 1,
                    };
                    return Ok(Some(value));
                }
                MacroIteratorKind::Array { array, index, mode } => {
                    let snapshot = array.snapshot();
                    let Some(value) = snapshot.get(index).cloned() else {
                        finish_iterator(iterator);
                        return Ok(None);
                    };
                    let yielded = match mode {
                        ArrayIterMode::Values => value,
                        ArrayIterMode::Keys => MacroValue::Int(index as i64),
                        ArrayIterMode::Entries => {
                            MacroValue::Array(vec![MacroValue::Int(index as i64), value].into())
                        }
                    };
                    let mut state = iterator.borrow_mut();
                    if state.done {
                        return Ok(None);
                    }
                    state.kind = MacroIteratorKind::Array {
                        array,
                        index: index + 1,
                        mode,
                    };
                    return Ok(Some(yielded));
                }
                MacroIteratorKind::Map { map, index, mode } => {
                    let entry = map.borrow().get(index).cloned();
                    let Some((key, value)) = entry else {
                        finish_iterator(iterator);
                        return Ok(None);
                    };
                    let yielded = match mode {
                        MapIterMode::Entries => MacroValue::Array(vec![key, value].into()),
                        MapIterMode::Keys => key,
                        MapIterMode::Values => value,
                    };
                    let mut state = iterator.borrow_mut();
                    if state.done {
                        return Ok(None);
                    }
                    state.kind = MacroIteratorKind::Map {
                        map,
                        index: index + 1,
                        mode,
                    };
                    return Ok(Some(yielded));
                }
                MacroIteratorKind::Set { set, index, mode } => {
                    let value = set.borrow().get(index).cloned();
                    let Some(value) = value else {
                        finish_iterator(iterator);
                        return Ok(None);
                    };
                    let yielded = match mode {
                        SetIterMode::Values => value,
                        SetIterMode::Entries => {
                            MacroValue::Array(vec![value.clone(), value].into())
                        }
                    };
                    let mut state = iterator.borrow_mut();
                    if state.done {
                        return Ok(None);
                    }
                    state.kind = MacroIteratorKind::Set {
                        set,
                        index: index + 1,
                        mode,
                    };
                    return Ok(Some(yielded));
                }
                MacroIteratorKind::Concat {
                    sources,
                    mut index,
                    current,
                } => {
                    if let Some(inner) = current.clone() {
                        if let Some(value) = self.iterator_next(&inner, span)? {
                            return Ok(Some(value));
                        }
                        index += 1;
                        let mut state = iterator.borrow_mut();
                        if state.done {
                            return Ok(None);
                        }
                        state.kind = MacroIteratorKind::Concat {
                            sources: sources.clone(),
                            index,
                            current: None,
                        };
                    }
                    let Some(source) = sources.get(index).cloned() else {
                        finish_iterator(iterator);
                        return Ok(None);
                    };
                    let opened = self.make_iterator(&source, span)?;
                    let mut state = iterator.borrow_mut();
                    if state.done {
                        return Ok(None);
                    }
                    state.kind = MacroIteratorKind::Concat {
                        sources,
                        index,
                        current: Some(opened),
                    };
                }
                MacroIteratorKind::MapLazy {
                    inner,
                    mapper,
                    index,
                } => {
                    let Some(value) = self.iterator_next(&inner, span)? else {
                        finish_iterator(iterator);
                        return Ok(None);
                    };
                    let mapped =
                        self.invoke_callable(&mapper, vec![value, MacroValue::Int(index)], span)?;
                    let mut state = iterator.borrow_mut();
                    if state.done {
                        return Ok(None);
                    }
                    state.kind = MacroIteratorKind::MapLazy {
                        inner,
                        mapper,
                        index: index + 1,
                    };
                    return Ok(Some(mapped));
                }
                MacroIteratorKind::FilterLazy {
                    inner,
                    predicate,
                    index,
                } => {
                    let Some(value) = self.iterator_next(&inner, span)? else {
                        finish_iterator(iterator);
                        return Ok(None);
                    };
                    let accepted = truthy(&self.invoke_callable(
                        &predicate,
                        vec![value.clone(), MacroValue::Int(index)],
                        span,
                    )?);
                    let mut state = iterator.borrow_mut();
                    if state.done {
                        return Ok(None);
                    }
                    state.kind = MacroIteratorKind::FilterLazy {
                        inner,
                        predicate,
                        index: index + 1,
                    };
                    drop(state);
                    if accepted {
                        return Ok(Some(value));
                    }
                }
                MacroIteratorKind::FlatMapLazy {
                    inner,
                    mapper,
                    index,
                    current,
                } => {
                    if let Some(inner_iterator) = current.clone() {
                        if let Some(value) = self.iterator_next(&inner_iterator, span)? {
                            return Ok(Some(value));
                        }
                    }
                    let Some(value) = self.iterator_next(&inner, span)? else {
                        finish_iterator(iterator);
                        return Ok(None);
                    };
                    let mapped =
                        self.invoke_callable(&mapper, vec![value, MacroValue::Int(index)], span)?;
                    let opened = self.make_iterator(&mapped, span)?;
                    let mut state = iterator.borrow_mut();
                    if state.done {
                        return Ok(None);
                    }
                    state.kind = MacroIteratorKind::FlatMapLazy {
                        inner,
                        mapper,
                        index: index + 1,
                        current: Some(opened),
                    };
                }
                MacroIteratorKind::TakeLazy { inner, remaining } => {
                    if remaining == 0 {
                        self.dispose_iterator(&inner);
                        finish_iterator(iterator);
                        return Ok(None);
                    }
                    let Some(value) = self.iterator_next(&inner, span)? else {
                        finish_iterator(iterator);
                        return Ok(None);
                    };
                    let mut state = iterator.borrow_mut();
                    if state.done {
                        return Ok(None);
                    }
                    state.kind = MacroIteratorKind::TakeLazy {
                        inner,
                        remaining: remaining - 1,
                    };
                    return Ok(Some(value));
                }
                MacroIteratorKind::DropLazy { inner, remaining } => {
                    for _ in 0..remaining {
                        if self.iterator_next(&inner, span)?.is_none() {
                            finish_iterator(iterator);
                            return Ok(None);
                        }
                    }
                    let Some(value) = self.iterator_next(&inner, span)? else {
                        finish_iterator(iterator);
                        return Ok(None);
                    };
                    let mut state = iterator.borrow_mut();
                    if state.done {
                        return Ok(None);
                    }
                    state.kind = MacroIteratorKind::DropLazy {
                        inner,
                        remaining: 0,
                    };
                    return Ok(Some(value));
                }
                MacroIteratorKind::Empty => {
                    finish_iterator(iterator);
                    return Ok(None);
                }
            }
        }
    }

    pub(in crate::macros) fn dispose_iterator(&mut self, iterator: &Rc<RefCell<MacroIterator>>) {
        let kind = {
            let mut state = iterator.borrow_mut();
            if state.done {
                return;
            }
            state.done = true;
            std::mem::replace(&mut state.kind, MacroIteratorKind::Empty)
        };
        match kind {
            MacroIteratorKind::Concat {
                current: Some(current),
                ..
            } => self.dispose_iterator(&current),
            MacroIteratorKind::Concat { current: None, .. } => {}
            MacroIteratorKind::MapLazy { inner, .. }
            | MacroIteratorKind::FilterLazy { inner, .. }
            | MacroIteratorKind::TakeLazy { inner, .. }
            | MacroIteratorKind::DropLazy { inner, .. } => self.dispose_iterator(&inner),
            MacroIteratorKind::FlatMapLazy { inner, current, .. } => {
                if let Some(current) = current {
                    self.dispose_iterator(&current);
                }
                self.dispose_iterator(&inner);
            }
            _ => {}
        }
    }
}

fn new_iterator(kind: MacroIteratorKind) -> Rc<RefCell<MacroIterator>> {
    Rc::new(RefCell::new(MacroIterator { kind, done: false }))
}

fn finish_iterator(iterator: &Rc<RefCell<MacroIterator>>) {
    let mut state = iterator.borrow_mut();
    state.done = true;
    state.kind = MacroIteratorKind::Empty;
}

fn iterator_result(value: Option<MacroValue>) -> MacroValue {
    let (member, value) = match value {
        Some(value) => ("Yield", value),
        None => ("Done", MacroValue::Undefined),
    };
    MacroValue::EnumValue(Rc::new(MacroEnumValue {
        enum_name: "IteratorResult".to_owned(),
        member: member.to_owned(),
        fields: vec![("value".to_owned(), value)],
    }))
}

fn map_get(
    map: &Rc<RefCell<Vec<(MacroValue, MacroValue)>>>,
    key: &MacroValue,
) -> Option<MacroValue> {
    map.borrow()
        .iter()
        .find(|(candidate, _)| same_value_zero(candidate, key))
        .map(|(_, value)| value.clone())
}

fn map_has(map: &Rc<RefCell<Vec<(MacroValue, MacroValue)>>>, key: &MacroValue) -> bool {
    map.borrow()
        .iter()
        .any(|(candidate, _)| same_value_zero(candidate, key))
}

fn map_insert(
    map: &Rc<RefCell<Vec<(MacroValue, MacroValue)>>>,
    key: MacroValue,
    value: MacroValue,
) {
    let mut entries = map.borrow_mut();
    if let Some((_, existing)) = entries
        .iter_mut()
        .find(|(candidate, _)| same_value_zero(candidate, &key))
    {
        *existing = value;
    } else {
        entries.push((key, value));
    }
}

fn set_like_members(value: &MacroValue, span: Span) -> MacroResult<Vec<MacroValue>> {
    match value {
        MacroValue::Set(set) => Ok(set.borrow().clone()),
        MacroValue::Map(map) => Ok(map.borrow().iter().map(|(key, _)| key.clone()).collect()),
        other => Err(MacroError::new(
            span,
            "macro-execution",
            format!(
                "Set operation requires a set-like value, got {}",
                other.type_description()
            ),
        )),
    }
}

fn required_callback(
    callbacks: &[Option<MacroCallable>],
    index: usize,
    name: &str,
    span: Span,
) -> MacroResult<MacroCallable> {
    callbacks.get(index).and_then(Clone::clone).ok_or_else(|| {
        MacroError::new(
            span,
            "macro-argument-type",
            format!("{name} requires a callback argument"),
        )
    })
}

fn empty_reduce_error(span: Span, name: &str) -> MacroError {
    MacroError::new(
        span,
        "macro-execution",
        format!("Array.{name} of an empty array requires an initial value"),
    )
}

fn same_value_zero(left: &MacroValue, right: &MacroValue) -> bool {
    match (left, right) {
        (MacroValue::Float(left), MacroValue::Float(right)) if left.is_nan() && right.is_nan() => {
            true
        }
        _ => macro_values_equal(left, right),
    }
}

fn integer_argument(value: &MacroValue, span: Span, context: &str) -> MacroResult<i64> {
    match value {
        MacroValue::Int(value) => Ok(*value),
        MacroValue::UInt(value) => Ok(i64::try_from(*value).unwrap_or(i64::MAX)),
        MacroValue::Float(value) => {
            if value.is_nan() {
                Ok(0)
            } else if *value >= i64::MAX as f64 {
                Ok(i64::MAX)
            } else if *value <= i64::MIN as f64 {
                Ok(i64::MIN)
            } else {
                Ok(value.trunc() as i64)
            }
        }
        MacroValue::Undefined => Ok(0),
        other => Err(MacroError::new(
            span,
            "macro-argument-type",
            format!(
                "{context} expects an Int argument, got {}",
                other.type_description()
            ),
        )),
    }
}

fn normalize_index(
    value: Option<&MacroValue>,
    length: i64,
    default: i64,
    span: Span,
    context: &str,
) -> MacroResult<i64> {
    let raw = match value {
        None | Some(MacroValue::Undefined) => default,
        Some(value) => integer_argument(value, span, context)?,
    };
    let index = if raw < 0 { length + raw } else { raw };
    Ok(index.clamp(0, length))
}

fn flatten_array(values: &EvalArray<MacroValue>, depth: usize, result: &mut Vec<MacroValue>) {
    for value in values.snapshot().iter() {
        match value {
            MacroValue::Array(inner) if depth > 0 => {
                let next_depth = if depth == usize::MAX {
                    usize::MAX
                } else {
                    depth - 1
                };
                flatten_array(inner, next_depth, result);
            }
            other => result.push(other.clone()),
        }
    }
}

fn natural_compare(left: &MacroValue, right: &MacroValue, span: Span) -> MacroResult<Ordering> {
    let numeric = |value: &MacroValue| -> Option<f64> {
        match value {
            MacroValue::Int(value) => Some(*value as f64),
            MacroValue::UInt(value) => Some(*value as f64),
            MacroValue::Float(value) => Some(*value),
            _ => None,
        }
    };
    match (left, right) {
        (MacroValue::Int(left), MacroValue::Int(right)) => Ok(left.cmp(right)),
        (MacroValue::UInt(left), MacroValue::UInt(right)) => Ok(left.cmp(right)),
        (MacroValue::Int(left), MacroValue::UInt(right)) => {
            Ok(i128::from(*left).cmp(&i128::from(*right)))
        }
        (MacroValue::UInt(left), MacroValue::Int(right)) => {
            Ok(i128::from(*left).cmp(&i128::from(*right)))
        }
        (
            MacroValue::String(_) | MacroValue::UnpairedString(_),
            MacroValue::String(_) | MacroValue::UnpairedString(_),
        ) => {
            let left = left.string_units().map(|units| units.collect::<Vec<_>>());
            let right = right.string_units().map(|units| units.collect::<Vec<_>>());
            Ok(left.cmp(&right))
        }
        (MacroValue::Boolean(left), MacroValue::Boolean(right)) => Ok(left.cmp(right)),
        _ => {
            if let (Some(left), Some(right)) = (numeric(left), numeric(right)) {
                return Ok(if left.is_nan() && right.is_nan() {
                    Ordering::Equal
                } else if left.is_nan() {
                    Ordering::Greater
                } else if right.is_nan() {
                    Ordering::Less
                } else {
                    left.partial_cmp(&right).unwrap_or(Ordering::Equal)
                });
            }
            Err(MacroError::new(
                span,
                "macro-execution",
                format!(
                    "Array.sort cannot compare {} and {} without a comparator",
                    left.type_description(),
                    right.type_description()
                ),
            ))
        }
    }
}

fn ordering_from_value(value: &MacroValue, span: Span) -> MacroResult<Ordering> {
    let number = match value {
        MacroValue::Int(value) => Some(*value),
        MacroValue::UInt(value) => i64::try_from(*value).ok(),
        MacroValue::Float(value) if value.is_finite() && value.fract() == 0.0 => {
            Some(*value as i64)
        }
        MacroValue::Opaque(text) => match text.rsplit('.').next().unwrap_or(text) {
            "Less" => Some(0),
            "Equal" => Some(1),
            "Greater" => Some(2),
            "Unordered" => Some(3),
            _ => None,
        },
        _ => None,
    };
    match number {
        Some(0) => Ok(Ordering::Less),
        Some(1) => Ok(Ordering::Equal),
        Some(2) => Ok(Ordering::Greater),
        Some(3) => Err(MacroError::new(
            span,
            "macro-execution",
            "Array.sort comparator returned Ordering.Unordered",
        )),
        _ => Err(MacroError::new(
            span,
            "macro-execution",
            "Array.sort comparator must return an Ordering value",
        )),
    }
}

fn stable_sort<F>(values: Vec<MacroValue>, compare: &mut F) -> MacroResult<Vec<MacroValue>>
where
    F: FnMut(&MacroValue, &MacroValue) -> MacroResult<Ordering>,
{
    if values.len() <= 1 {
        return Ok(values);
    }
    let middle = values.len() / 2;
    let left = stable_sort(values[..middle].to_vec(), compare)?;
    let right = stable_sort(values[middle..].to_vec(), compare)?;
    let mut result = Vec::with_capacity(values.len());
    let mut left_index = 0;
    let mut right_index = 0;
    while left_index < left.len() && right_index < right.len() {
        if compare(&left[left_index], &right[right_index])? == Ordering::Greater {
            result.push(right[right_index].clone());
            right_index += 1;
        } else {
            result.push(left[left_index].clone());
            left_index += 1;
        }
    }
    result.extend(left[left_index..].iter().cloned());
    result.extend(right[right_index..].iter().cloned());
    Ok(result)
}

trait IntoArray {
    fn into_array(self) -> Option<EvalArray<MacroValue>>;
}

impl IntoArray for MacroValue {
    fn into_array(self) -> Option<EvalArray<MacroValue>> {
        match self {
            MacroValue::Array(array) => Some(array),
            _ => None,
        }
    }
}
