//! Resolver compatibility: parameter renaming compatibility.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn static_type_contains_parameter(
        &self,
        type_id: usize,
        visited: &mut HashSet<usize>,
    ) -> bool {
        if !visited.insert(type_id) {
            return false;
        }
        let result = match self.types.get(type_id) {
            Some(StaticType::TypeParameter { .. }) => true,
            Some(StaticType::Function { signatures }) => signatures.iter().any(|signature| {
                signature.parameters.iter().any(|parameter| {
                    self.static_type_contains_parameter(parameter.type_id, visited)
                }) || self.static_type_contains_parameter(signature.return_type, visited)
            }),
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => elements
                .iter()
                .any(|element| self.static_type_contains_parameter(*element, visited)),
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                self.static_type_contains_parameter(*element, visited)
            }
            Some(StaticType::Promise { value, error }) => {
                self.static_type_contains_parameter(*value, visited)
                    || self.static_type_contains_parameter(*error, visited)
            }
            Some(
                StaticType::GenericClass { arguments, .. }
                | StaticType::GenericInterface { arguments, .. }
                | StaticType::GenericEnum { arguments, .. },
            ) => arguments
                .iter()
                .any(|argument| self.static_type_contains_parameter(*argument, visited)),
            Some(StaticType::Intersection(members) | StaticType::Union(members)) => members
                .iter()
                .any(|member| self.static_type_contains_parameter(*member, visited)),
            _ => false,
        };
        visited.remove(&type_id);
        result
    }

    pub(in crate::resolve) fn static_types_with_parameter_renaming_compatible(
        &self,
        expected_id: usize,
        actual_id: usize,
        actual_to_expected: &HashMap<usize, usize>,
        visited: &mut HashSet<(usize, usize)>,
    ) -> bool {
        let expected_has_parameter =
            self.static_type_contains_parameter(expected_id, &mut HashSet::new());
        let actual_has_parameter =
            self.static_type_contains_parameter(actual_id, &mut HashSet::new());
        if !expected_has_parameter && !actual_has_parameter {
            return self.static_types_compatible(expected_id, actual_id);
        }
        if !visited.insert((expected_id, actual_id)) {
            return true;
        }
        let expected = self.types.get(expected_id).cloned();
        let actual = self.types.get(actual_id).cloned();
        let result = match (expected, actual) {
            (Some(StaticType::TypeParameter { .. }), Some(StaticType::TypeParameter { .. })) => {
                actual_to_expected
                    .get(&actual_id)
                    .copied()
                    .unwrap_or(actual_id)
                    == expected_id
            }
            (Some(StaticType::TypeParameter { .. }), _)
            | (_, Some(StaticType::TypeParameter { .. })) => false,
            (
                Some(StaticType::Union(expected_members)),
                Some(StaticType::Union(actual_members)),
            ) => actual_members.iter().all(|actual| {
                expected_members.iter().any(|expected| {
                    self.static_types_with_parameter_renaming_compatible(
                        *expected,
                        *actual,
                        actual_to_expected,
                        visited,
                    )
                })
            }),
            (Some(StaticType::Union(expected_members)), _) => {
                expected_members.iter().any(|expected| {
                    self.static_types_with_parameter_renaming_compatible(
                        *expected,
                        actual_id,
                        actual_to_expected,
                        visited,
                    )
                })
            }
            (_, Some(StaticType::Union(actual_members))) => actual_members.iter().all(|actual| {
                self.static_types_with_parameter_renaming_compatible(
                    expected_id,
                    *actual,
                    actual_to_expected,
                    visited,
                )
            }),
            (Some(StaticType::Intersection(expected_members)), _) => {
                expected_members.iter().all(|expected| {
                    self.static_types_with_parameter_renaming_compatible(
                        *expected,
                        actual_id,
                        actual_to_expected,
                        visited,
                    )
                })
            }
            (_, Some(StaticType::Intersection(actual_members))) => {
                actual_members.iter().any(|actual| {
                    self.static_types_with_parameter_renaming_compatible(
                        expected_id,
                        *actual,
                        actual_to_expected,
                        visited,
                    )
                })
            }
            (
                Some(StaticType::GenericInterface {
                    name: expected_name,
                    arguments: expected_arguments,
                }),
                Some(StaticType::GenericInterface {
                    name: actual_name,
                    arguments: actual_arguments,
                }),
            ) if expected_name == actual_name => self
                .static_generic_arguments_with_parameter_renaming_compatible(
                    &expected_name,
                    &expected_arguments,
                    &actual_arguments,
                    actual_to_expected,
                    visited,
                ),
            (
                Some(StaticType::GenericClass {
                    name: expected_name,
                    arguments: expected_arguments,
                }),
                Some(StaticType::GenericClass {
                    name: actual_name,
                    arguments: actual_arguments,
                }),
            ) if expected_name == actual_name => self
                .static_generic_arguments_with_parameter_renaming_compatible(
                    &expected_name,
                    &expected_arguments,
                    &actual_arguments,
                    actual_to_expected,
                    visited,
                ),
            (
                Some(StaticType::GenericEnum {
                    name: expected_name,
                    arguments: expected_arguments,
                }),
                Some(StaticType::GenericEnum {
                    name: actual_name,
                    arguments: actual_arguments,
                }),
            ) if expected_name == actual_name => expected_arguments
                .iter()
                .zip(actual_arguments)
                .all(|(expected, actual)| {
                    self.static_types_with_parameter_renaming_compatible(
                        *expected,
                        actual,
                        actual_to_expected,
                        visited,
                    ) && self.static_types_with_parameter_renaming_compatible(
                        actual,
                        *expected,
                        &HashMap::new(),
                        visited,
                    )
                }),
            (Some(StaticType::Tuple(expected)), Some(StaticType::Tuple(actual)))
            | (
                Some(StaticType::ReadonlyTuple(expected)),
                Some(StaticType::ReadonlyTuple(actual)),
            ) => {
                expected.len() == actual.len()
                    && expected.iter().zip(actual).all(|(expected, actual)| {
                        self.static_types_with_parameter_renaming_compatible(
                            *expected,
                            actual,
                            actual_to_expected,
                            visited,
                        )
                    })
            }
            (Some(StaticType::Array(expected)), Some(StaticType::Array(actual)))
            | (
                Some(StaticType::ReadonlyArray(expected)),
                Some(StaticType::ReadonlyArray(actual)),
            )
            | (Some(StaticType::ReadonlyArray(expected)), Some(StaticType::Array(actual))) => self
                .static_types_with_parameter_renaming_compatible(
                    expected,
                    actual,
                    actual_to_expected,
                    visited,
                ),
            (
                Some(StaticType::Promise {
                    value: expected_value,
                    error: expected_error,
                }),
                Some(StaticType::Promise {
                    value: actual_value,
                    error: actual_error,
                }),
            ) => {
                self.static_types_with_parameter_renaming_compatible(
                    expected_value,
                    actual_value,
                    actual_to_expected,
                    visited,
                ) && self.static_types_with_parameter_renaming_compatible(
                    expected_error,
                    actual_error,
                    actual_to_expected,
                    visited,
                )
            }
            (Some(expected), Some(actual)) => {
                self.static_types_compatible(expected_id, actual_id)
                    && !matches!(
                        (expected, actual),
                        (StaticType::Unknown, _) | (_, StaticType::Unknown)
                    )
            }
            _ => false,
        };
        visited.remove(&(expected_id, actual_id));
        result
    }

    pub(in crate::resolve) fn static_generic_arguments_with_parameter_renaming_compatible(
        &self,
        name: &str,
        expected_arguments: &[usize],
        actual_arguments: &[usize],
        actual_to_expected: &HashMap<usize, usize>,
        visited: &mut HashSet<(usize, usize)>,
    ) -> bool {
        if expected_arguments.len() != actual_arguments.len() {
            return false;
        }
        let parameters = self
            .interfaces
            .get(name)
            .map(|contract| {
                contract
                    .type_parameters
                    .iter()
                    .map(|parameter| parameter.name.name.as_str())
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let expected_to_actual = actual_to_expected
            .iter()
            .map(|(actual, expected)| (*expected, *actual))
            .collect::<HashMap<_, _>>();
        expected_arguments
            .iter()
            .zip(actual_arguments)
            .enumerate()
            .all(|(index, (expected, actual))| {
                let variance = parameters
                    .get(index)
                    .map_or(TypeParameterVariance::Invariant, |parameter| {
                        self.interface_parameter_variance(name, parameter)
                    });
                let covariant = self.static_types_with_parameter_renaming_compatible(
                    *expected,
                    *actual,
                    actual_to_expected,
                    visited,
                );
                let contravariant = self.static_types_with_parameter_renaming_compatible(
                    *actual,
                    *expected,
                    &expected_to_actual,
                    visited,
                );
                match variance {
                    TypeParameterVariance::Covariant => covariant,
                    TypeParameterVariance::Contravariant => contravariant,
                    TypeParameterVariance::Invariant | TypeParameterVariance::Absent => {
                        covariant && contravariant
                    }
                }
            })
    }
}
