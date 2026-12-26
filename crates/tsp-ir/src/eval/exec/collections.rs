//! Evaluator `Map` and `Set` construction, lookup, mutation, and iteration.
//!
//! Lookups use the hash-indexed ordered states from `eval::collection`, so
//! `get`, `has`, `set`, `add`, and `delete` stay O(1) on average while
//! iteration preserves insertion order.

use super::primitives::iterator_object;
use super::*;

impl Evaluator<'_> {
    pub(super) fn collection_from_args(
        &mut self,
        _module: &str,
        name: &str,
        args: Vec<RuntimeValue>,
    ) -> EvalResult<RuntimeValue> {
        let items = collection_source_items(name, args)?;
        if name == "Map" {
            let mut map = MapState::new();
            for item in items {
                let (key, value) = entry_pair(&item).ok_or_else(|| {
                    Signal::Error(EvalError::Trap(
                        "Map entry must be a two-element key-value pair".to_string(),
                    ))
                })?;
                map.insert(key, value);
            }
            Ok(RuntimeValue::with_internal(None, InternalState::Map(map)))
        } else {
            let mut set = SetState::new();
            for item in items {
                set.insert(item);
            }
            Ok(RuntimeValue::with_internal(None, InternalState::Set(set)))
        }
    }

    pub(super) fn collection_size(&self, receiver: &Rc<RefCell<RuntimeObject>>) -> i64 {
        match &receiver.borrow().internal {
            InternalState::Map(map) => map.len() as i64,
            InternalState::Set(set) => set.len() as i64,
            _ => 0,
        }
    }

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
                with_map_mut(receiver, |map| {
                    map.insert(key, value);
                })?;
                Ok(RuntimeValue::Object(Rc::clone(receiver)))
            }
            "get" => Ok(with_map(receiver, |map| map.get(&key))
                .ok()
                .flatten()
                .unwrap_or(RuntimeValue::Undefined)),
            "has" => Ok(RuntimeValue::Bool(
                with_map(receiver, |map| map.contains_key(&key)).unwrap_or(false),
            )),
            "delete" => {
                self.require_mutation()?;
                let removed = with_map_mut(receiver, |map| map.remove(&key))?;
                Ok(RuntimeValue::Bool(removed))
            }
            "clear" => {
                self.require_mutation()?;
                with_map_mut(receiver, MapState::clear)?;
                Ok(RuntimeValue::Undefined)
            }
            "getOrInsert" => {
                if let Ok(Some(value)) = with_map(receiver, |map| map.get(&key)) {
                    return Ok(value);
                }
                self.require_mutation()?;
                let value = args.get(1).cloned().unwrap_or(RuntimeValue::Undefined);
                with_map_mut(receiver, |map| {
                    map.insert(key, value.clone());
                })?;
                Ok(value)
            }
            "getOrInsertComputed" => {
                if let Ok(Some(value)) = with_map(receiver, |map| map.get(&key)) {
                    return Ok(value);
                }
                let callback = args.get(1).cloned().unwrap_or(RuntimeValue::Undefined);
                let computed = self.invoke_callback(callback, vec![key.clone()])?;
                self.require_mutation()?;
                with_map_mut(receiver, |map| {
                    map.insert(key, computed.clone());
                })?;
                Ok(computed)
            }
            "keys" | "values" | "entries" | "iterator" => {
                let items: Vec<RuntimeValue> = with_map(receiver, |map| {
                    map.iter()
                        .map(|(stored_key, stored_value)| match method {
                            "keys" => stored_key,
                            "values" => stored_value,
                            _ => RuntimeValue::tuple(vec![stored_key, stored_value]),
                        })
                        .collect()
                })
                .unwrap_or_default();
                Ok(iterator_object(RuntimeValue::array(items)))
            }
            "forEach" => {
                let callback = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                let entries: Vec<(RuntimeValue, RuntimeValue)> =
                    with_map(receiver, |map| map.iter().collect()).unwrap_or_default();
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
                let mut clone = MapState::new();
                with_map(receiver, |map| {
                    for (key, value) in map.iter() {
                        clone.insert(key, value);
                    }
                })?;
                Ok(RuntimeValue::with_internal(None, InternalState::Map(clone)))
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
                with_set_mut(receiver, |set| {
                    set.insert(value);
                })?;
                Ok(RuntimeValue::Object(Rc::clone(receiver)))
            }
            "has" => Ok(RuntimeValue::Bool(
                with_set(receiver, |set| set.contains(&value)).unwrap_or(false),
            )),
            "delete" => {
                self.require_mutation()?;
                let removed = with_set_mut(receiver, |set| set.remove(&value))?;
                Ok(RuntimeValue::Bool(removed))
            }
            "clear" => {
                self.require_mutation()?;
                with_set_mut(receiver, SetState::clear)?;
                Ok(RuntimeValue::Undefined)
            }
            "values" | "keys" | "iterator" | "entries" => {
                let values: Vec<RuntimeValue> =
                    with_set(receiver, |set| set.iter().collect()).unwrap_or_default();
                let items = if method == "entries" {
                    values
                        .into_iter()
                        .map(|item| RuntimeValue::tuple(vec![item.clone(), item]))
                        .collect()
                } else {
                    values
                };
                Ok(iterator_object(RuntimeValue::array(items)))
            }
            "forEach" => {
                let callback = args.first().cloned().unwrap_or(RuntimeValue::Undefined);
                let values: Vec<RuntimeValue> =
                    with_set(receiver, |set| set.iter().collect()).unwrap_or_default();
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
                let mut clone = SetState::new();
                with_set(receiver, |set| {
                    for item in set.iter() {
                        clone.insert(item);
                    }
                })?;
                Ok(RuntimeValue::with_internal(None, InternalState::Set(clone)))
            }
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "unknown Set method `{method}`"
            )))),
        }
    }

    fn require_mutation(&self) -> EvalResult<()> {
        if self.capabilities.allow_mutation {
            Ok(())
        } else {
            Err(Signal::Error(EvalError::CapabilityDenied("mutation")))
        }
    }
}

fn collection_source_items(name: &str, args: Vec<RuntimeValue>) -> EvalResult<Vec<RuntimeValue>> {
    let Some(source) = args.into_iter().next() else {
        return Ok(Vec::new());
    };
    match &source {
        RuntimeValue::Undefined => Ok(Vec::new()),
        RuntimeValue::Null => Err(Signal::Error(EvalError::Trap(format!(
            "{name} constructor does not accept null"
        )))),
        RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => Ok(items.borrow().clone()),
        RuntimeValue::Object(handle) => match &handle.borrow().internal {
            InternalState::Map(map) => Ok(map
                .iter()
                .map(|(key, value)| RuntimeValue::tuple(vec![key, value]))
                .collect()),
            InternalState::Set(set) => Ok(set.iter().collect()),
            InternalState::Iterator { source, index } => match source {
                RuntimeValue::Array(items) | RuntimeValue::Tuple(items) => {
                    Ok(items.borrow().iter().skip(*index).cloned().collect())
                }
                _ => Ok(Vec::new()),
            },
            _ => Err(Signal::Error(EvalError::Trap(format!(
                "{name} constructor expects an iterable"
            )))),
        },
        other => Err(Signal::Error(EvalError::Trap(format!(
            "{name} constructor expects an iterable, got {}",
            other.type_name()
        )))),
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

fn with_map<R>(
    receiver: &Rc<RefCell<RuntimeObject>>,
    action: impl FnOnce(&MapState) -> R,
) -> EvalResult<R> {
    let object = receiver.borrow();
    match &object.internal {
        InternalState::Map(map) => Ok(action(map)),
        _ => Err(Signal::Error(EvalError::Trap(
            "Map receiver has no map state".to_string(),
        ))),
    }
}

fn with_map_mut<R>(
    receiver: &Rc<RefCell<RuntimeObject>>,
    action: impl FnOnce(&mut MapState) -> R,
) -> EvalResult<R> {
    let mut object = receiver.borrow_mut();
    match &mut object.internal {
        InternalState::Map(map) => Ok(action(map)),
        _ => Err(Signal::Error(EvalError::Trap(
            "Map receiver has no map state".to_string(),
        ))),
    }
}

fn with_set<R>(
    receiver: &Rc<RefCell<RuntimeObject>>,
    action: impl FnOnce(&SetState) -> R,
) -> EvalResult<R> {
    let object = receiver.borrow();
    match &object.internal {
        InternalState::Set(set) => Ok(action(set)),
        _ => Err(Signal::Error(EvalError::Trap(
            "Set receiver has no set state".to_string(),
        ))),
    }
}

fn with_set_mut<R>(
    receiver: &Rc<RefCell<RuntimeObject>>,
    action: impl FnOnce(&mut SetState) -> R,
) -> EvalResult<R> {
    let mut object = receiver.borrow_mut();
    match &mut object.internal {
        InternalState::Set(set) => Ok(action(set)),
        _ => Err(Signal::Error(EvalError::Trap(
            "Set receiver has no set state".to_string(),
        ))),
    }
}
