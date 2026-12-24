//! Resolver types: intern.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn intern_type(&mut self, static_type: StaticType) -> usize {
        let static_type = self.normalize_static_type(static_type);
        let key = self.static_type_key(&static_type);
        if let Some(index) = self.type_ids_by_key.get(&key) {
            return *index;
        }
        let index = self.types.len();
        self.types.push(static_type);
        self.type_ids_by_key.insert(key, index);
        index
    }

    pub(in crate::resolve) fn fresh_type_parameter(&mut self, name: &str) -> usize {
        let id = self.next_type_parameter_id;
        self.next_type_parameter_id += 1;
        self.intern_type(StaticType::TypeParameter {
            id,
            name: name.to_owned(),
        })
    }

    pub(in crate::resolve) fn intern_union(
        &mut self,
        members: impl IntoIterator<Item = usize>,
    ) -> usize {
        let members = members.into_iter().collect::<Vec<_>>();
        self.intern_type(StaticType::Union(members))
    }

    pub(in crate::resolve) fn intern_intersection(
        &mut self,
        members: impl IntoIterator<Item = usize>,
    ) -> usize {
        let mut flattened = Vec::new();
        let mut pending = members.into_iter().collect::<Vec<_>>();
        let mut seen = HashSet::new();
        while let Some(member) = pending.pop() {
            match self.types.get(member).cloned() {
                Some(StaticType::Unknown) => {}
                Some(StaticType::Never) => {
                    return self.intern_type(StaticType::Never);
                }
                Some(StaticType::Intersection(nested)) => pending.extend(nested),
                Some(static_type) => {
                    let key = self.static_type_key(&static_type);
                    if seen.insert(key) {
                        flattened.push(member);
                    }
                }
                None => {}
            }
        }
        if flattened.iter().any(|left| {
            flattened
                .iter()
                .any(|right| left != right && self.intersection_conflicts(*left, *right))
        }) {
            return self.intern_type(StaticType::Never);
        }
        if flattened.len() > 1 {
            // Leave large products factored. Each expanded branch has one fewer union.
            let mut product = 1usize;
            let mut union = None;
            for (index, &member) in flattened.iter().enumerate() {
                if let StaticType::Union(choices) = &self.types[member] {
                    product = product.saturating_mul(choices.len());
                    union = Some(index);
                }
            }
            if let Some(index) = union.filter(|_| product <= 256) {
                let StaticType::Union(choices) = self.types[flattened[index]].clone() else {
                    unreachable!()
                };
                let mut results = Vec::new();
                for choice in choices {
                    flattened[index] = choice;
                    results.push(self.intern_intersection(flattened.iter().copied()));
                }
                return self.intern_union(results);
            }
        }
        let tuples: Vec<_> = flattened
            .iter()
            .copied()
            .filter(|&id| {
                matches!(
                    self.types[id],
                    StaticType::Tuple(_) | StaticType::ReadonlyTuple(_)
                )
            })
            .collect();
        if tuples.len() > 1 {
            if let Some(combined) = self.intersect_tuples(&tuples) {
                if matches!(self.types[combined], StaticType::Never) {
                    return combined;
                }
                flattened.retain(|id| !tuples.contains(id));
                flattened.push(combined);
            }
        }
        let mut redundant = vec![false; flattened.len()];
        for (index, member) in flattened.iter().copied().enumerate() {
            for (other_index, other) in flattened.iter().copied().enumerate() {
                if index == other_index {
                    continue;
                }
                if !self.static_type_contains_parameter(member, &mut HashSet::new())
                    && !self.static_type_contains_parameter(other, &mut HashSet::new())
                    && self.static_types_compatible(member, other)
                    && !self.static_types_compatible(other, member)
                {
                    redundant[index] = true;
                    break;
                }
            }
        }
        let mut flattened = flattened
            .into_iter()
            .enumerate()
            .filter_map(|(index, member)| (!redundant[index]).then_some(member))
            .collect::<Vec<_>>();
        match flattened.as_slice() {
            [] => self.intern_type(StaticType::Unknown),
            [only] => *only,
            _ => {
                flattened.sort_by_key(|member| {
                    self.types
                        .get(*member)
                        .map_or_else(String::new, |member| self.static_type_key(member))
                });
                self.intern_type(StaticType::Intersection(flattened))
            }
        }
    }

    pub(in crate::resolve) fn intersect_tuples(&mut self, ids: &[usize]) -> Option<usize> {
        let mut slots: Vec<Vec<usize>> = Vec::new();
        let mut writable = None;
        for (index, &id) in ids.iter().enumerate() {
            let elements = match &self.types[id] {
                StaticType::Tuple(elements) => {
                    writable = Some(id);
                    elements
                }
                StaticType::ReadonlyTuple(elements) => elements,
                _ => unreachable!(),
            };
            if index == 0 {
                slots.resize_with(elements.len(), Vec::new);
            } else if slots.len() != elements.len() {
                return Some(self.intern_type(StaticType::Never));
            }
            for (slot, element) in slots.iter_mut().zip(elements) {
                slot.push(*element);
            }
        }
        if let Some(writable) = writable {
            // Writes must satisfy the original mutable contract, even through another alias.
            if ids
                .iter()
                .any(|id| self.static_type_contains_parameter(*id, &mut HashSet::new()))
            {
                return None;
            }
            return Some(
                if ids
                    .iter()
                    .all(|id| self.static_types_compatible(*id, writable))
                {
                    writable
                } else {
                    self.intern_type(StaticType::Never)
                },
            );
        }
        let mut elements = Vec::new();
        for slot in slots {
            let element = self.intern_intersection(slot);
            if matches!(self.types[element], StaticType::Never) {
                return Some(element);
            }
            elements.push(element);
        }
        Some(self.intern_type(StaticType::ReadonlyTuple(elements)))
    }

    pub(in crate::resolve) fn intern_structural_object(
        &mut self,
        object: StaticObjectType,
    ) -> usize {
        let key = format!("structural:{}", self.structural_object_key(&object));
        if let Some(type_id) = self.type_ids_by_key.get(&key) {
            return *type_id;
        }
        let object_index = self.object_types.len();
        self.object_types.push(object);
        let type_id = self.types.len();
        self.types.push(StaticType::Structural(object_index));
        self.type_ids_by_key.insert(key, type_id);
        type_id
    }

    pub(in crate::resolve) fn structural_object_key(&self, object: &StaticObjectType) -> String {
        let mut properties = object
            .properties
            .iter()
            .map(|(name, property)| {
                format!(
                    "{name}:{}{}:{}",
                    if property.optional { "?" } else { "" },
                    if property.readonly {
                        "readonly"
                    } else {
                        "mutable"
                    },
                    self.static_type_key_for_id(property.type_id)
                )
            })
            .collect::<Vec<_>>();
        properties.sort();
        let mut signatures = object
            .index_signatures
            .iter()
            .map(|signature| {
                format!(
                    "[{}]:{}:{}",
                    self.static_type_key_for_id(signature.parameter_type),
                    if signature.readonly {
                        "readonly"
                    } else {
                        "mutable"
                    },
                    self.static_type_key_for_id(signature.value_type)
                )
            })
            .collect::<Vec<_>>();
        signatures.sort();
        format!("{{{}}}|{{{}}}", properties.join(","), signatures.join(","))
    }

    pub(in crate::resolve) fn structural_property(
        &self,
        object_index: usize,
        name: &str,
    ) -> Option<&StructuralProperty> {
        self.object_types
            .get(object_index)?
            .properties
            .iter()
            .find_map(|(property_name, property)| (property_name == name).then_some(property))
    }

    pub(in crate::resolve) fn structural_index_signature(
        &self,
        object_index: usize,
        key_type: usize,
    ) -> Option<&StructuralIndexSignature> {
        self.object_types
            .get(object_index)?
            .index_signatures
            .iter()
            .find(|signature| self.static_types_compatible(signature.parameter_type, key_type))
    }
}
