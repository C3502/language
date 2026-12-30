//! Hash-indexed ordered collections backing evaluator `Map` and `Set` values.
//!
//! Entries keep insertion order in a slot vector while hash buckets index the
//! live slots. Deletions leave tombstones so existing bucket indices remain
//! valid, which keeps lookup, insertion, and deletion O(1) on average.

use std::collections::hash_map::DefaultHasher;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

use super::value::RuntimeValue;

type Pair = (RuntimeValue, RuntimeValue);

/// Ordered map state with SameValueZero key semantics.
#[derive(Clone, Debug, Default)]
pub struct MapState {
    slots: Vec<Option<Pair>>,
    buckets: HashMap<u64, Vec<usize>>,
    len: usize,
}

/// Ordered set state with SameValueZero membership semantics.
#[derive(Clone, Debug, Default)]
pub struct SetState {
    slots: Vec<Option<RuntimeValue>>,
    buckets: HashMap<u64, Vec<usize>>,
    len: usize,
}

impl MapState {
    /// Creates an empty map.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of live entries.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Returns whether the map has no live entries.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Inserts or replaces `key`, returning `true` when the key was new.
    pub fn insert(&mut self, key: RuntimeValue, value: RuntimeValue) -> bool {
        let hash = hash_key(&key);
        if let Some(index) = self.find_in_bucket(hash, &key) {
            if let Some(Some((_, stored))) = self.slots.get_mut(index) {
                *stored = value;
            }
            return false;
        }
        let index = self.slots.len();
        self.slots.push(Some((key, value)));
        self.buckets.entry(hash).or_default().push(index);
        self.len += 1;
        true
    }

    /// Looks up the value stored for `key`.
    pub fn get(&self, key: &RuntimeValue) -> Option<RuntimeValue> {
        let index = self.find_in_bucket(hash_key(key), key)?;
        self.slots
            .get(index)
            .and_then(Option::as_ref)
            .map(|(_, value)| value.clone())
    }

    /// Reports whether `key` is present.
    pub fn contains_key(&self, key: &RuntimeValue) -> bool {
        self.find_in_bucket(hash_key(key), key).is_some()
    }

    /// Removes `key` and returns whether it was present.
    pub fn remove(&mut self, key: &RuntimeValue) -> bool {
        let hash = hash_key(key);
        let Some(index) = self.find_in_bucket(hash, key) else {
            return false;
        };
        if let Some(bucket) = self.buckets.get_mut(&hash) {
            if let Some(position) = bucket.iter().position(|candidate| *candidate == index) {
                bucket.swap_remove(position);
            }
            if bucket.is_empty() {
                self.buckets.remove(&hash);
            }
        }
        if let Some(slot) = self.slots.get_mut(index) {
            slot.take();
        }
        self.len -= 1;
        true
    }

    /// Removes every entry.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.buckets.clear();
        self.len = 0;
    }

    /// Iterates live entries in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = (RuntimeValue, RuntimeValue)> + '_ {
        self.slots.iter().filter_map(|slot| slot.as_ref().cloned())
    }

    fn find_in_bucket(&self, hash: u64, key: &RuntimeValue) -> Option<usize> {
        let bucket = self.buckets.get(&hash)?;
        bucket.iter().copied().find(|index| {
            self.slots
                .get(*index)
                .and_then(Option::as_ref)
                .is_some_and(|(stored, _)| key_equals(stored, key))
        })
    }
}

impl SetState {
    /// Creates an empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the number of live values.
    pub fn len(&self) -> usize {
        self.len
    }

    /// Returns whether the set has no live values.
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Adds `value`, returning `true` when it was not already present.
    pub fn insert(&mut self, value: RuntimeValue) -> bool {
        let hash = hash_key(&value);
        if let Some(index) = self.find_in_bucket(hash, &value) {
            let _ = index;
            return false;
        }
        let index = self.slots.len();
        self.slots.push(Some(value));
        self.buckets.entry(hash).or_default().push(index);
        self.len += 1;
        true
    }

    /// Reports whether `value` is present.
    pub fn contains(&self, value: &RuntimeValue) -> bool {
        self.find_in_bucket(hash_key(value), value).is_some()
    }

    /// Removes `value` and returns whether it was present.
    pub fn remove(&mut self, value: &RuntimeValue) -> bool {
        let hash = hash_key(value);
        let Some(index) = self.find_in_bucket(hash, value) else {
            return false;
        };
        if let Some(bucket) = self.buckets.get_mut(&hash) {
            if let Some(position) = bucket.iter().position(|candidate| *candidate == index) {
                bucket.swap_remove(position);
            }
            if bucket.is_empty() {
                self.buckets.remove(&hash);
            }
        }
        if let Some(slot) = self.slots.get_mut(index) {
            slot.take();
        }
        self.len -= 1;
        true
    }

    /// Removes every value.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.buckets.clear();
        self.len = 0;
    }

    /// Iterates live values in insertion order.
    pub fn iter(&self) -> impl Iterator<Item = RuntimeValue> + '_ {
        self.slots.iter().filter_map(|slot| slot.clone())
    }

    fn find_in_bucket(&self, hash: u64, value: &RuntimeValue) -> Option<usize> {
        let bucket = self.buckets.get(&hash)?;
        bucket.iter().copied().find(|index| {
            self.slots
                .get(*index)
                .and_then(Option::as_ref)
                .is_some_and(|stored| key_equals(stored, value))
        })
    }
}

/// SameValueZero equality used by both `Map` keys and `Set` members.
pub fn key_equals(left: &RuntimeValue, right: &RuntimeValue) -> bool {
    match (left, right) {
        (RuntimeValue::Float(a), RuntimeValue::Float(b)) if a.is_nan() && b.is_nan() => true,
        _ => left.equals(right),
    }
}

fn hash_key(value: &RuntimeValue) -> u64 {
    let mut hasher = DefaultHasher::new();
    hash_value(value, &mut hasher);
    hasher.finish()
}

fn hash_value(value: &RuntimeValue, hasher: &mut DefaultHasher) {
    match value {
        RuntimeValue::Int(value) => {
            0u8.hash(hasher);
            value.hash(hasher);
        }
        RuntimeValue::Float(value) => {
            1u8.hash(hasher);
            let bits = if value.is_nan() {
                f64::NAN.to_bits()
            } else if *value == 0.0 {
                0
            } else {
                value.to_bits()
            };
            bits.hash(hasher);
        }
        RuntimeValue::String(value) => {
            2u8.hash(hasher);
            value.hash(hasher);
        }
        RuntimeValue::Bool(value) => {
            3u8.hash(hasher);
            value.hash(hasher);
        }
        RuntimeValue::Null => 4u8.hash(hasher),
        RuntimeValue::Undefined => 5u8.hash(hasher),
        RuntimeValue::Uninitialized => 13u8.hash(hasher),
        RuntimeValue::Cell(cell) => {
            14u8.hash(hasher);
            (Rc::as_ptr(cell) as usize).hash(hasher);
        }
        RuntimeValue::Array(items) => {
            6u8.hash(hasher);
            (Rc::as_ptr(items) as usize).hash(hasher);
        }
        RuntimeValue::Tuple(items) => {
            7u8.hash(hasher);
            (Rc::as_ptr(items) as usize).hash(hasher);
        }
        RuntimeValue::Enum {
            enum_id,
            variant,
            payload,
        } => {
            8u8.hash(hasher);
            enum_id.0.hash(hasher);
            variant.hash(hasher);
            hash_slice(payload, hasher);
        }
        RuntimeValue::Object(object) => {
            9u8.hash(hasher);
            (Rc::as_ptr(object) as usize).hash(hasher);
        }
        RuntimeValue::Closure { func, captures } => {
            10u8.hash(hasher);
            func.0.hash(hasher);
            hash_slice(captures, hasher);
        }
        RuntimeValue::BoundMethod { receiver, slots } => {
            13u8.hash(hasher);
            slots.hash(hasher);
            hash_value(receiver, hasher);
        }
        RuntimeValue::PromiseResolved(value) => {
            11u8.hash(hasher);
            hash_value(value, hasher);
        }
        RuntimeValue::PromiseRejected(value) => {
            12u8.hash(hasher);
            hash_value(value, hasher);
        }
    }
}

fn hash_slice(values: &[RuntimeValue], hasher: &mut DefaultHasher) {
    values.len().hash(hasher);
    for value in values {
        hash_value(value, hasher);
    }
}
