//! Resolver types: queries.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn static_type_contains_any_type_parameter(
        &self,
        type_id: usize,
        parameters: &HashSet<usize>,
        visited: &mut HashSet<usize>,
    ) -> bool {
        if !visited.insert(type_id) {
            return false;
        }
        match self.types.get(type_id) {
            Some(StaticType::TypeParameter { id, .. }) => parameters.contains(id),
            Some(StaticType::This(bound)) => bound.is_some_and(|bound| {
                self.static_type_contains_any_type_parameter(bound, parameters, visited)
            }),
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                self.static_type_contains_any_type_parameter(*element, parameters, visited)
            }
            Some(StaticType::Promise { value, error }) => {
                self.static_type_contains_any_type_parameter(*value, parameters, visited)
                    || self.static_type_contains_any_type_parameter(*error, parameters, visited)
            }
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                elements.iter().any(|element| {
                    self.static_type_contains_any_type_parameter(*element, parameters, visited)
                })
            }
            Some(
                StaticType::GenericClass { arguments, .. }
                | StaticType::GenericInterface { arguments, .. }
                | StaticType::GenericEnum { arguments, .. },
            ) => arguments.iter().any(|argument| {
                self.static_type_contains_any_type_parameter(*argument, parameters, visited)
            }),
            Some(StaticType::Intersection(members) | StaticType::Union(members)) => {
                members.iter().any(|member| {
                    self.static_type_contains_any_type_parameter(*member, parameters, visited)
                })
            }
            Some(StaticType::Function { signatures }) => signatures.iter().any(|signature| {
                signature.parameters.iter().any(|parameter| {
                    self.static_type_contains_any_type_parameter(
                        parameter.type_id,
                        parameters,
                        visited,
                    )
                }) || self.static_type_contains_any_type_parameter(
                    signature.return_type,
                    parameters,
                    visited,
                )
            }),
            Some(StaticType::Structural(_)) => false,
            Some(_) | None => false,
        }
    }
}
