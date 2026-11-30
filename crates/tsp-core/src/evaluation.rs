//! Shared compile-time value semantics.
use crate::ast::{TypeLiteral, TypeNode, TypeNodeKind};
use crate::macros::MacroTypeBindings;
use std::collections::HashSet;
use std::sync::{Arc, RwLock};

#[derive(Debug, Clone)]
pub(crate) struct EvalArray<T>(Arc<RwLock<ArrayStorage<T>>>);

#[derive(Debug)]
struct ArrayStorage<T> {
    elements: Arc<[T]>,
    frozen: bool,
}

impl<T> From<Vec<T>> for EvalArray<T> {
    fn from(values: Vec<T>) -> Self {
        Self(Arc::new(RwLock::new(ArrayStorage {
            elements: values.into(),
            frozen: false,
        })))
    }
}

impl<T> FromIterator<T> for EvalArray<T> {
    fn from_iter<I: IntoIterator<Item = T>>(values: I) -> Self {
        Vec::from_iter(values).into()
    }
}

impl<T> EvalArray<T> {
    pub(crate) fn snapshot(&self) -> Arc<[T]> {
        self.0.read().unwrap().elements.clone()
    }

    pub(crate) fn identical(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn len(&self) -> usize {
        self.0.read().unwrap().elements.len()
    }
}

impl<T: Clone> EvalArray<T> {
    pub(crate) fn set(
        &self,
        index: usize,
        value: T,
        array: fn(&T) -> Option<&Self>,
    ) -> Result<(), &'static str> {
        // Cyclic values cannot cross the boundary into constant annotation data.
        let mut pending: Vec<_> = array(&value).cloned().into_iter().collect();
        let mut visited = HashSet::new();
        while let Some(child) = pending.pop() {
            if self.identical(&child) {
                return Err("cyclic compile-time array values are unsupported");
            }
            if visited.insert(Arc::as_ptr(&child.0)) {
                pending.extend(child.snapshot().iter().filter_map(array).cloned());
            }
        }
        let mut storage = self.0.write().unwrap();
        if storage.frozen {
            return Err("cannot mutate an external compile-time constant");
        }
        if index >= storage.elements.len() {
            return Err("array index is out of bounds");
        }
        Arc::make_mut(&mut storage.elements)[index] = value;
        Ok(())
    }

    pub(crate) fn freeze(&self, array: fn(&T) -> Option<&Self>) {
        let mut pending = vec![self.clone()];
        while let Some(child) = pending.pop() {
            let mut storage = child.0.write().unwrap();
            if !storage.frozen {
                storage.frozen = true;
                pending.extend(storage.elements.iter().filter_map(array).cloned());
            }
        }
    }
}

impl<T: PartialEq> PartialEq for EvalArray<T> {
    fn eq(&self, other: &Self) -> bool {
        self.snapshot() == other.snapshot()
    }
}

impl<T: Clone> IntoIterator for EvalArray<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.snapshot().to_vec().into_iter()
    }
}

pub(crate) const INVALID_ARRAY_INDEX: &str =
    "array index must be a finite non-negative integer Number";

pub(crate) fn array_index(index: f64) -> Result<usize, &'static str> {
    if !index.is_finite() || index < 0.0 || index.fract() != 0.0 {
        return Err(INVALID_ARRAY_INDEX);
    }
    if index >= usize::MAX as f64 {
        return Err("array index is out of bounds");
    }
    Ok(index as usize)
}

pub(crate) fn iteration_values<'a, T: Clone + 'a>(
    array: Option<&'a EvalArray<T>>,
    units: Option<impl Iterator<Item = u16> + 'a>,
    from_string: fn(crate::annotations::Utf16String) -> T,
) -> Option<Box<dyn Iterator<Item = T> + 'a>> {
    if let Some(array) = array {
        // Fetch each element at its turn so writes through an alias are visible.
        return Some(Box::new(
            (0..array.len()).map(|i| array.snapshot()[i].clone()),
        ));
    }
    let points = char::decode_utf16(units?).map(move |point| {
        let mut buffer = [0; 2];
        let units = match point {
            Ok(ch) => ch.encode_utf16(&mut buffer),
            Err(error) => {
                buffer[0] = error.unpaired_surrogate();
                &mut buffer[..1]
            }
        };
        from_string(units.iter().copied().collect())
    });
    Some(Box::new(points))
}

pub(crate) trait CastValue {
    fn category(&self) -> &'static str;
    fn matches_literal(&self, literal: &TypeLiteral) -> bool;
    fn matches_named(&self, name: &str) -> Option<bool>;
}

pub(crate) fn checked_cast<V: CastValue>(
    value: V,
    target: &TypeNode,
    bindings: &MacroTypeBindings,
    shadowed: impl Fn(&str) -> bool,
) -> Result<V, String> {
    let mut target = target;
    while let TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) = &target.kind {
        target = inner;
    }
    let unsupported = || {
        format!("cannot verify compile-time cast from {} to a type without a supported runtime descriptor", value.category())
    };
    let (matches, name) = match &target.kind {
        TypeNodeKind::Literal(literal) => (value.matches_literal(literal), format!("{literal:?}")),
        TypeNodeKind::Named { name, .. } if shadowed(&name.name) => return Err(unsupported()),
        TypeNodeKind::Named { name, arguments }
            if arguments.is_empty() && name.name == "unknown" =>
        {
            return Ok(value)
        }
        TypeNodeKind::Named { name, arguments }
            if arguments.is_empty()
                && matches!(name.name.as_str(), "never" | "void" | "undefined" | "null") =>
        {
            (value.category() == name.name, name.name.clone())
        }
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. }
            if arguments.is_empty() =>
        {
            let name = bindings.resolve(target).ok_or_else(unsupported)?;
            (
                value.matches_named(name).ok_or_else(unsupported)?,
                name.to_owned(),
            )
        }
        _ => return Err(unsupported()),
    };
    if matches {
        Ok(value)
    } else {
        Err(format!(
            "compile-time cast from {} to {name} failed",
            value.category()
        ))
    }
}
