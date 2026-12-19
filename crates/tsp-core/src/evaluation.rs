//! Shared compile-time value semantics.
use crate::ast::{SourceFile, Statement, TypeLiteral, TypeNode, TypeNodeKind, TypeParameter};
use crate::macros::{MacroTypeBinding, MacroTypeBindings};
use std::borrow::Cow;
use std::collections::HashMap;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, RwLock};

#[derive(Clone)]
pub(crate) struct EvalArray<T>(Arc<RwLock<ArrayStorage<T>>>);

impl<T> std::fmt::Debug for EvalArray<T> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_tuple("EvalArray")
            .field(&self.id())
            .finish()
    }
}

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
    pub(crate) fn id(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }

    pub(crate) fn snapshot(&self) -> Arc<[T]> {
        self.0.read().unwrap().elements.clone()
    }

    pub(crate) fn identical(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn len(&self) -> usize {
        self.0.read().unwrap().elements.len()
    }

    fn mutable_elements(
        &self,
    ) -> Result<std::sync::RwLockWriteGuard<'_, ArrayStorage<T>>, &'static str> {
        let storage = self.0.write().unwrap();
        if storage.frozen {
            return Err("cannot mutate an external compile-time constant");
        }
        Ok(storage)
    }
}

impl<T: Clone> EvalArray<T> {
    fn set(&self, index: usize, value: T) -> Result<(), &'static str> {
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

    pub(crate) fn push(&self, value: T) -> Result<(), &'static str> {
        let mut storage = self.mutable_elements()?;
        let mut elements = storage.elements.to_vec();
        elements.push(value);
        storage.elements = elements.into();
        Ok(())
    }

    pub(crate) fn pop(&self) -> Result<Option<T>, &'static str> {
        let mut storage = self.mutable_elements()?;
        let mut elements = storage.elements.to_vec();
        let value = elements.pop();
        storage.elements = elements.into();
        Ok(value)
    }

    pub(crate) fn shift(&self) -> Result<Option<T>, &'static str> {
        let mut storage = self.mutable_elements()?;
        let mut elements = storage.elements.to_vec();
        if elements.is_empty() {
            return Ok(None);
        }
        let value = elements.remove(0);
        storage.elements = elements.into();
        Ok(Some(value))
    }

    pub(crate) fn unshift(&self, values: Vec<T>) -> Result<usize, &'static str> {
        let mut storage = self.mutable_elements()?;
        let mut elements = values;
        elements.extend(storage.elements.iter().cloned());
        let len = elements.len();
        storage.elements = elements.into();
        Ok(len)
    }

    pub(crate) fn replace_elements(&self, values: Vec<T>) -> Result<(), &'static str> {
        let mut storage = self.mutable_elements()?;
        storage.elements = values.into();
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

#[derive(Debug)]
pub(crate) struct ArrayWrites<T: Clone> {
    cycle_nodes: HashMap<usize, EvalArray<T>>,
    as_array: fn(&T) -> Option<&EvalArray<T>>,
    undefined: fn() -> T,
}

impl<T: Clone> ArrayWrites<T> {
    pub(crate) fn new(as_array: fn(&T) -> Option<&EvalArray<T>>, undefined: fn() -> T) -> Self {
        Self {
            cycle_nodes: HashMap::new(),
            as_array,
            undefined,
        }
    }

    pub(crate) fn set(
        &mut self,
        target: &EvalArray<T>,
        index: usize,
        value: T,
    ) -> Result<(), &'static str> {
        let child = (self.as_array)(&value).cloned();
        target.set(index, value)?;
        if let Some(child) = child {
            let mut reachable = HashMap::new();
            let mut pending = vec![child];
            while let Some(node) = pending.pop() {
                if let std::collections::hash_map::Entry::Vacant(entry) = reachable.entry(node.id())
                {
                    if !node.identical(target) {
                        pending.extend(node.snapshot().iter().filter_map(self.as_array).cloned());
                    }
                    entry.insert(node);
                }
            }
            if reachable.contains_key(&target.id()) {
                self.cycle_nodes.extend(reachable);
            }
        }
        Ok(())
    }
    pub(crate) fn release_cycles(&mut self) {
        let roots = std::mem::take(&mut self.cycle_nodes).into_values();
        walk_array_edges(roots, self.as_array, |source, index| {
            let mut storage = source.0.write().unwrap();
            Arc::make_mut(&mut storage.elements)[index] = (self.undefined)();
            true
        });
    }
}

impl<T: Clone> Drop for ArrayWrites<T> {
    fn drop(&mut self) {
        self.release_cycles();
    }
}

pub(crate) fn array_is_finite<T: Clone>(
    root: &EvalArray<T>,
    array: fn(&T) -> Option<&EvalArray<T>>,
) -> bool {
    walk_array_edges(std::iter::once(root.clone()), array, |_, _| false)
}

#[cfg(test)]
mod array_cycle_tests {
    use super::*;
    use crate::macros::MacroValue;

    #[test]
    fn abandoned_cycles_release_every_node_at_scope_exit() {
        for unlink in [true, false, false] {
            let mut witnesses = Vec::new();
            {
                let mut writes = ArrayWrites::new(MacroValue::as_array, || MacroValue::Undefined);
                let first: EvalArray<_> = vec![MacroValue::Undefined].into();
                let mut last = first.clone();
                for _ in 0..8192 {
                    witnesses.push(Arc::downgrade(&last.0));
                    last = vec![MacroValue::Array(last)].into();
                }
                witnesses.push(Arc::downgrade(&last.0));
                writes.set(&first, 0, MacroValue::Array(last)).unwrap();
                assert!(!array_is_finite(&first, MacroValue::as_array));
                if unlink {
                    writes.set(&first, 0, MacroValue::Undefined).unwrap();
                    assert!(array_is_finite(&first, MacroValue::as_array));
                }
            }
            assert!(witnesses.iter().all(|node| node.upgrade().is_none()));
        }
    }
}

fn walk_array_edges<T: Clone>(
    roots: impl Iterator<Item = EvalArray<T>>,
    array: fn(&T) -> Option<&EvalArray<T>>,
    mut on_cycle: impl FnMut(&EvalArray<T>, usize) -> bool,
) -> bool {
    let mut visited = HashSet::new();
    let mut active = HashSet::new();
    let mut finished = Vec::new();
    for root in roots {
        if !visited.insert(root.id()) {
            continue;
        }
        active.insert(root.id());
        let mut stack = vec![(root, 0)];
        while let Some((source, next)) = stack.last_mut() {
            let index = *next;
            let elements = source.snapshot();
            let Some(value) = elements.get(index) else {
                active.remove(&source.id());
                finished.push(stack.pop().unwrap().0);
                continue;
            };
            *next += 1;
            if let Some(child) = array(value) {
                if active.contains(&child.id()) {
                    drop(elements);
                    if !on_cycle(source, index) {
                        return false;
                    }
                } else if visited.insert(child.id()) {
                    active.insert(child.id());
                    stack.push((child.clone(), 0));
                }
            }
        }
    }
    while finished.pop().is_some() {}
    true
}

impl<T: CastValue + Clone + PartialEq> PartialEq for EvalArray<T> {
    fn eq(&self, other: &Self) -> bool {
        let mut pending = vec![(self.clone(), other.clone())];
        let mut visited = HashSet::new();
        while let Some((left, right)) = pending.pop() {
            if !visited.insert((left.id(), right.id())) {
                continue;
            }
            let left = left.snapshot();
            let right = right.snapshot();
            if left.len() != right.len() {
                return false;
            }
            for (left, right) in left.iter().zip(right.iter()) {
                match (left.array(), right.array()) {
                    (Some(left), Some(right)) => pending.push((left.clone(), right.clone())),
                    (None, None) if left == right => {}
                    _ => return false,
                }
            }
        }
        true
    }
}

impl<T: Clone> IntoIterator for EvalArray<T> {
    type Item = T;
    type IntoIter = std::vec::IntoIter<T>;

    fn into_iter(self) -> Self::IntoIter {
        self.snapshot().to_vec().into_iter()
    }
}

pub(crate) const INVALID_ARRAY_INDEX: &str = "array index must be a non-negative Int";

pub(crate) fn array_index(index: i64) -> Result<usize, &'static str> {
    if index < 0 {
        return Err(INVALID_ARRAY_INDEX);
    }
    usize::try_from(index).map_err(|_| "array index is out of bounds")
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

pub(crate) trait CastValue: Sized {
    fn category(&self) -> &'static str;
    fn matches_literal(&self, literal: &TypeLiteral) -> bool;
    fn matches_named(&self, name: &str) -> Option<bool>;
    fn array(&self) -> Option<&EvalArray<Self>>;
}

#[derive(Debug, Clone)]
pub(crate) struct CastBindings {
    module: usize,
    modules: Rc<Vec<MacroTypeBindings>>,
}

impl Default for CastBindings {
    fn default() -> Self {
        Self::from_statements(&[])
    }
}

impl std::ops::Deref for CastBindings {
    type Target = MacroTypeBindings;
    fn deref(&self) -> &Self::Target {
        &self.modules[self.module]
    }
}

impl CastBindings {
    pub(crate) fn from_statements(statements: &[Statement]) -> Self {
        Self {
            module: 0,
            modules: Rc::new(vec![MacroTypeBindings::from_statements(statements)]),
        }
    }

    pub(crate) fn for_modules(
        graph: &[(&Path, &SourceFile, &HashMap<String, usize>)],
    ) -> Vec<Self> {
        let exports: Vec<_> = if graph.iter().any(|(_, _, imports)| !imports.is_empty()) {
            crate::project::evaluator_type_exports(graph)
                .into_iter()
                .map(Rc::new)
                .collect()
        } else {
            Vec::new()
        };
        let modules = Rc::new(
            graph
                .iter()
                .map(|(_, file, imports)| {
                    let reexports = imports
                        .iter()
                        .filter_map(|(source, i)| Some((source.clone(), exports.get(*i)?.clone())))
                        .collect();
                    MacroTypeBindings::for_imports(&file.statements, reexports)
                })
                .collect::<Vec<_>>(),
        );
        (0..modules.len())
            .map(|module| Self {
                module,
                modules: modules.clone(),
            })
            .collect()
    }
}

// Build the entire descriptor before examining the value. An empty array or a matching
// first union arm cannot make an unresolvable type parameter checkable.
#[derive(Debug)]
enum CastDescriptor {
    Any,
    Named(&'static str),
    Literal(TypeLiteral),
    Array(Rc<Self>),
    Tuple(Vec<(Rc<Self>, bool)>, Option<Rc<Self>>),
    Union(Vec<Rc<Self>>),
    Intersection(Vec<Rc<Self>>),
}

type TypeArguments = HashMap<String, Rc<CastDescriptor>>;

struct DescriptorBuilder<'a, N, F> {
    bindings: &'a CastBindings,
    known_name: N,
    shadowed: F,
    steps: usize,
}

impl<N: Fn(&str) -> bool, F: Fn(&str) -> bool> DescriptorBuilder<'_, N, F> {
    fn descriptor(
        &mut self,
        ty: &TypeNode,
        module: usize,
        namespace: &str,
        parameters: &TypeArguments,
        at_use: bool,
        depth: usize,
    ) -> Option<Rc<CastDescriptor>> {
        if depth >= 64 || self.steps >= 10_000 {
            return None;
        }
        self.steps += 1;
        let depth = depth + 1;
        let mut child =
            |ty: &TypeNode| self.descriptor(ty, module, namespace, parameters, at_use, depth);
        let (name, arguments) = match &ty.kind {
            TypeNodeKind::Readonly(inner) | TypeNodeKind::Parenthesized(inner) => {
                return child(inner)
            }
            TypeNodeKind::Array(element) => {
                return Some(Rc::new(CastDescriptor::Array(child(element)?)))
            }
            TypeNodeKind::Literal(literal) => {
                return Some(Rc::new(CastDescriptor::Literal(literal.clone())))
            }
            TypeNodeKind::Tuple(items) => {
                let mut elements = Vec::new();
                let mut rest = None;
                for (i, item) in items.iter().enumerate() {
                    let (item, is_rest) = match &item.kind {
                        TypeNodeKind::Rest(inner) if i + 1 == items.len() => (inner.as_ref(), true),
                        _ => (item, false),
                    };
                    let (element, optional) = match &item.kind {
                        TypeNodeKind::NamedTupleElement {
                            type_node,
                            optional,
                            ..
                        } => (type_node.as_ref(), *optional),
                        TypeNodeKind::Optional(inner) => (inner.as_ref(), true),
                        _ => (item, false),
                    };
                    let descriptor = child(element)?;
                    if is_rest {
                        let CastDescriptor::Array(element) = descriptor.as_ref() else {
                            return None;
                        };
                        rest = Some(element.clone());
                    } else {
                        elements.push((descriptor, optional));
                    }
                }
                return Some(Rc::new(CastDescriptor::Tuple(elements, rest)));
            }
            TypeNodeKind::Union(members) => {
                let members = members.iter().map(child).collect::<Option<Vec<_>>>()?;
                return Some(Rc::new(CastDescriptor::Union(members)));
            }
            TypeNodeKind::Intersection(members) => {
                let members = members.iter().map(child).collect::<Option<Vec<_>>>()?;
                return Some(Rc::new(CastDescriptor::Intersection(members)));
            }
            TypeNodeKind::Named { name, arguments } => {
                if let Some(bound) = parameters.get(&name.name) {
                    return arguments.is_empty().then(|| bound.clone());
                }
                if at_use && (self.shadowed)(&name.name) {
                    return None;
                }
                if arguments.is_empty() {
                    match name.name.as_str() {
                        "unknown" => return Some(Rc::new(CastDescriptor::Any)),
                        "undefined" | "null" | "never" | "void" => {
                            let builtin = match name.name.as_str() {
                                "undefined" => "undefined",
                                "null" => "null",
                                "never" => "never",
                                _ => "void",
                            };
                            return Some(Rc::new(CastDescriptor::Named(builtin)));
                        }
                        _ => {}
                    }
                }
                (Cow::Borrowed(name.name.as_str()), arguments)
            }
            TypeNodeKind::Qualified { name, arguments } => {
                if at_use && (self.shadowed)(&name.segments.first()?.name) {
                    return None;
                }
                (Cow::Owned(crate::resolve::entity_name_key(name)), arguments)
            }
            _ => return None,
        };
        let mut actuals = Vec::new();
        for arg in arguments {
            actuals.push(self.descriptor(arg, module, namespace, parameters, at_use, depth)?);
        }
        let modules = &self.bindings.modules;
        let mut owner = module;
        let mut binding = modules[owner].lookup(&name, namespace)?;
        if let MacroTypeBinding::External(module, span) = binding {
            owner = module;
            let name = modules[owner].declared_name(span)?;
            binding = modules[owner].lookup(name, "")?;
        }
        match binding {
            MacroTypeBinding::Alias(name, alias) => {
                let type_node = alias.alias_type()?;
                let scope = name.rsplit_once('.').map_or("", |(ns, _)| ns);
                let args = self.bind(&alias.type_parameters, actuals, owner, scope, depth)?;
                self.descriptor(type_node, owner, scope, &args, false, depth)
            }
            MacroTypeBinding::Standard("Array" | "ReadonlyArray") => match actuals.as_slice() {
                [element] => Some(Rc::new(CastDescriptor::Array(element.clone()))),
                _ => None,
            },
            MacroTypeBinding::Standard("Optional") => match actuals.as_slice() {
                [inner] => Some(Rc::new(CastDescriptor::Union(vec![
                    inner.clone(),
                    Rc::new(CastDescriptor::Named("undefined")),
                ]))),
                _ => None,
            },
            MacroTypeBinding::Standard("Nullable") => match actuals.as_slice() {
                [inner] => Some(Rc::new(CastDescriptor::Union(vec![
                    inner.clone(),
                    Rc::new(CastDescriptor::Named("null")),
                ]))),
                _ => None,
            },
            MacroTypeBinding::Standard("Nullish") => match actuals.as_slice() {
                [inner] => Some(Rc::new(CastDescriptor::Union(vec![
                    inner.clone(),
                    Rc::new(CastDescriptor::Named("null")),
                    Rc::new(CastDescriptor::Named("undefined")),
                ]))),
                _ => None,
            },
            MacroTypeBinding::Standard(name) => (actuals.is_empty() && (self.known_name)(name))
                .then(|| Rc::new(CastDescriptor::Named(name))),
            MacroTypeBinding::External(..) => None,
        }
    }

    fn bind(
        &mut self,
        formals: &[TypeParameter],
        actuals: Vec<Rc<CastDescriptor>>,
        owner: usize,
        scope: &str,
        depth: usize,
    ) -> Option<TypeArguments> {
        if actuals.len() > formals.len() {
            return None;
        }
        let mut result = HashMap::new();
        let mut actuals = actuals.into_iter();
        for formal in formals {
            let argument = match actuals.next() {
                Some(arg) => arg,
                None => self.descriptor(
                    formal.default.as_ref()?,
                    owner,
                    scope,
                    &result,
                    false,
                    depth,
                )?,
            };
            result.insert(formal.name.name.clone(), argument);
        }
        Some(result)
    }
}

impl CastDescriptor {
    fn accepts<V: CastValue>(&self, value: &V, remaining: &mut usize) -> Option<bool> {
        *remaining = remaining.checked_sub(1)?;
        match self {
            Self::Any => Some(true),
            Self::Named("null" | "undefined" | "void" | "never") => {
                let Self::Named(name) = self else {
                    unreachable!()
                };
                Some(value.category() == *name)
            }
            Self::Named(name) => value.matches_named(name),
            Self::Literal(literal) => Some(value.matches_literal(literal)),
            Self::Union(members) => {
                for member in members {
                    if member.accepts(value, remaining)? {
                        return Some(true);
                    }
                }
                Some(false)
            }
            Self::Intersection(members) => {
                for member in members {
                    if !member.accepts(value, remaining)? {
                        return Some(false);
                    }
                }
                Some(true)
            }
            Self::Tuple(..) | Self::Array(_) => {
                let Some(array) = value.array() else {
                    return Some(false);
                };
                let values = array.snapshot();
                match self {
                    Self::Array(element) => {
                        for value in values.iter() {
                            if !element.accepts(value, remaining)? {
                                return Some(false);
                            }
                        }
                    }
                    Self::Tuple(elements, rest) => {
                        if rest.is_none() && values.len() > elements.len() {
                            return Some(false);
                        }
                        for (index, (ty, optional)) in elements.iter().enumerate() {
                            match values.get(index) {
                                None if *optional => (),
                                Some(v) if *optional && v.category() == "undefined" => (),
                                Some(v) if ty.accepts(v, remaining)? => (),
                                _ => return Some(false),
                            }
                        }
                        if let Some(element) = rest {
                            for v in values.iter().skip(elements.len()) {
                                if !element.accepts(v, remaining)? {
                                    return Some(false);
                                }
                            }
                        }
                    }
                    _ => unreachable!(),
                }
                Some(true)
            }
        }
    }
}

pub(crate) fn matches_cast<V: CastValue>(
    value: &V,
    target: &TypeNode,
    bindings: &CastBindings,
    shadowed: impl Fn(&str) -> bool,
) -> Option<bool> {
    let mut builder = DescriptorBuilder {
        bindings,
        known_name: |name: &str| value.matches_named(name).is_some(),
        shadowed,
        steps: 0,
    };
    let descriptor = builder.descriptor(target, bindings.module, "", &HashMap::new(), true, 0)?;
    descriptor.accepts(value, &mut 100_000)
}

pub(crate) fn linked_macro_signature_type(
    bindings: &CastBindings,
    ty: &TypeNode,
    returns: bool,
    is_node: fn(&str) -> bool,
) -> Option<bool> {
    fn valid(ty: &CastDescriptor, returns: bool, is_node: fn(&str) -> bool) -> bool {
        match ty {
            CastDescriptor::Named(name) => is_node(name) || (returns && *name == "void"),
            CastDescriptor::Union(types) => types.iter().all(|ty| valid(ty, returns, is_node)),
            CastDescriptor::Array(element) => returns && valid(element, false, is_node),
            CastDescriptor::Tuple(elements, rest) => {
                returns
                    && elements.iter().all(|(ty, _)| valid(ty, false, is_node))
                    && rest.iter().all(|ty| valid(ty, false, is_node))
            }
            _ => false,
        }
    }
    let mut builder = DescriptorBuilder {
        bindings,
        known_name: |_: &str| true,
        shadowed: |_: &str| false,
        steps: 0,
    };
    let descriptor = builder.descriptor(ty, bindings.module, "", &HashMap::new(), true, 0)?;
    Some(valid(&descriptor, returns, is_node))
}

pub(crate) fn checked_cast<V: CastValue>(
    value: V,
    target: &TypeNode,
    bindings: &CastBindings,
    shadowed: impl Fn(&str) -> bool,
) -> Result<V, String> {
    let target_name = || {
        bindings
            .resolve(target)
            .map(str::to_owned)
            .unwrap_or_else(|| crate::resolve::type_key(target))
    };
    match matches_cast(&value, target, bindings, shadowed) {
        Some(true) => Ok(value),
        Some(false) => Err(format!(
            "compile-time cast from {} to {} failed",
            value.category(),
            target_name()
        )),
        None => Err(format!(
            "cannot verify compile-time cast from {} to {} without a supported runtime descriptor",
            value.category(),
            target_name()
        )),
    }
}
