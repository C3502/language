//! Resolver compatibility: static type compatibility.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn static_types_compatible(
        &self,
        expected_id: usize,
        actual_id: usize,
    ) -> bool {
        if expected_id == actual_id {
            return true;
        }
        if self.runtime_type_parameters.contains_key(&actual_id) {
            return !matches!(self.types.get(expected_id), Some(StaticType::This(_)))
                || self.type_parameter_constraints.get(&actual_id) == Some(&expected_id);
        }
        let (Some(expected), Some(actual)) =
            (self.types.get(expected_id), self.types.get(actual_id))
        else {
            return true;
        };
        if !matches!(expected, StaticType::Literal(_)) {
            if let (Some(expected_kind), Some(actual_kind)) =
                (self.numeric_kind(expected_id), self.numeric_kind(actual_id))
            {
                let actual_literal = matches!(actual, StaticType::Literal(_));
                return match expected_kind {
                    NumericKind::Int => {
                        actual_kind == NumericKind::Int
                            && (actual_literal || matches!(actual, StaticType::Int))
                    }
                    NumericKind::Float => {
                        actual_kind == NumericKind::Float
                            || (actual_kind == NumericKind::Int && actual_literal)
                    }
                    NumericKind::FixedInt => actual_kind == NumericKind::Int && actual_literal,
                    NumericKind::FixedFloat => {
                        actual_literal
                            && matches!(actual_kind, NumericKind::Int | NumericKind::Float)
                    }
                };
            }
        }
        if let (
            StaticType::GenericClass {
                name: expected_name,
                arguments: expected_arguments,
            },
            StaticType::GenericClass {
                name: actual_name,
                arguments: actual_arguments,
            },
        ) = (expected, actual)
        {
            if expected_name == actual_name
                && expected_arguments.len() == actual_arguments.len()
                && expected_arguments
                    .iter()
                    .any(|argument| matches!(self.types.get(*argument), Some(StaticType::Unknown)))
            {
                return expected_arguments.iter().zip(actual_arguments).all(
                    |(expected, actual)| {
                        matches!(self.types.get(*expected), Some(StaticType::Unknown))
                            || (self.static_types_compatible(*expected, *actual)
                                && self.static_types_compatible(*actual, *expected))
                    },
                );
            }
        }
        match (expected, actual) {
            (StaticType::Union(expected_members), StaticType::Union(actual_members)) => {
                actual_members.iter().all(|actual| {
                    expected_members
                        .iter()
                        .any(|expected| self.static_types_compatible(*expected, *actual))
                })
            }
            (StaticType::Union(expected_members), _) => expected_members
                .iter()
                .any(|expected| self.static_types_compatible(*expected, actual_id)),
            (_, StaticType::Union(actual_members)) => actual_members
                .iter()
                .all(|actual| self.static_types_compatible(expected_id, *actual)),
            (StaticType::Intersection(expected_members), _) => expected_members
                .iter()
                .all(|expected| self.static_types_compatible(*expected, actual_id)),
            (_, StaticType::Intersection(actual_members)) => actual_members
                .iter()
                .any(|actual| self.static_types_compatible(expected_id, *actual)),
            (_, StaticType::This(Some(bound))) => self.static_types_compatible(expected_id, *bound),
            (StaticType::Unknown, _) => true,
            (_, StaticType::Unknown) => false,
            (StaticType::TypeParameter { .. }, _) => true,
            (_, StaticType::TypeParameter { .. }) => false,
            (_, StaticType::Never) => true,
            (StaticType::Never, _) => false,
            (StaticType::Void, StaticType::Void | StaticType::Undefined) => true,
            (StaticType::Null, StaticType::Null)
            | (StaticType::Undefined, StaticType::Undefined)
            | (StaticType::Int, StaticType::Int)
            | (StaticType::String, StaticType::String)
            | (StaticType::Boolean, StaticType::Boolean)
            | (StaticType::Float, StaticType::Float)
            | (StaticType::Symbol, StaticType::Symbol)
            | (StaticType::Object, StaticType::Object) => true,
            (StaticType::Namespace(expected), StaticType::Namespace(actual)) => expected == actual,
            (StaticType::Literal(expected), StaticType::Literal(actual)) => expected == actual,
            (StaticType::Int, StaticType::Literal(StaticLiteral::Int(_)))
            | (StaticType::String, StaticType::Literal(StaticLiteral::String(_)))
            | (StaticType::Boolean, StaticType::Literal(StaticLiteral::Boolean(_)))
            | (StaticType::Float, StaticType::Literal(StaticLiteral::Float(_))) => true,
            (StaticType::Object, _) if is_reference_type(actual) => true,
            (StaticType::Structural(_), StaticType::Structural(_)) => {
                self.structural_types_compatible(expected_id, actual_id)
            }
            (
                StaticType::Structural(_),
                StaticType::Class(actual) | StaticType::Interface(actual),
            ) => self.named_type_satisfies_structural(actual, &[], expected_id),
            (
                StaticType::Structural(_),
                StaticType::GenericClass {
                    name: actual,
                    arguments,
                }
                | StaticType::GenericInterface {
                    name: actual,
                    arguments,
                },
            ) => self.named_type_satisfies_structural(actual, arguments, expected_id),
            (
                StaticType::Class(expected) | StaticType::Interface(expected),
                StaticType::Structural(_),
            ) => self.structural_satisfies_named(expected, &[], actual_id),
            (
                StaticType::GenericClass {
                    name: expected,
                    arguments,
                }
                | StaticType::GenericInterface {
                    name: expected,
                    arguments,
                },
                StaticType::Structural(_),
            ) => self.structural_satisfies_named(expected, arguments, actual_id),
            (
                StaticType::Function {
                    signatures: expected_signatures,
                },
                StaticType::Function {
                    signatures: actual_signatures,
                },
            ) => expected_signatures.iter().all(|expected| {
                actual_signatures
                    .iter()
                    .any(|actual| self.static_function_signature_assignable(expected, actual))
            }),
            (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::Function { signatures },
            ) => self.interface_accepts_function_signatures(expected_id, signatures),
            (StaticType::Tuple(expected), StaticType::Tuple(actual)) => {
                expected.len() == actual.len()
                    && expected.iter().zip(actual).all(|(expected, actual)| {
                        self.static_types_compatible(*expected, *actual)
                            && self.static_types_compatible(*actual, *expected)
                    })
            }
            (
                StaticType::ReadonlyTuple(expected),
                StaticType::Tuple(actual) | StaticType::ReadonlyTuple(actual),
            ) => {
                expected.len() == actual.len()
                    && expected
                        .iter()
                        .zip(actual)
                        .all(|(expected, actual)| self.static_types_compatible(*expected, *actual))
            }
            (StaticType::Array(expected), StaticType::Array(actual)) => {
                matches!(self.types.get(*actual), Some(StaticType::Never))
                    || (self.static_types_compatible(*expected, *actual)
                        && self.static_types_compatible(*actual, *expected))
            }
            (StaticType::ReadonlyArray(expected), StaticType::ReadonlyArray(actual))
            | (StaticType::ReadonlyArray(expected), StaticType::Array(actual)) => {
                self.static_types_compatible(*expected, *actual)
            }
            (
                StaticType::Promise {
                    value: expected_value,
                    error: expected_error,
                },
                StaticType::Promise {
                    value: actual_value,
                    error: actual_error,
                },
            ) => {
                self.static_types_compatible(*expected_value, *actual_value)
                    && self.static_types_compatible(*expected_error, *actual_error)
            }
            (StaticType::Enum(expected), StaticType::Enum(actual)) => {
                expected == actual || self.same_std_nominal_identity(expected, actual)
            }
            (
                StaticType::GenericEnum {
                    name: expected,
                    arguments: expected_arguments,
                },
                StaticType::GenericEnum {
                    name: actual,
                    arguments: actual_arguments,
                },
            ) => {
                (expected == actual || self.same_std_nominal_identity(expected, actual))
                    && expected_arguments.len() == actual_arguments.len()
                    && expected_arguments
                        .iter()
                        .zip(actual_arguments)
                        .all(|(expected, actual)| {
                            self.static_types_compatible(*expected, *actual)
                                && self.static_types_compatible(*actual, *expected)
                        })
            }
            (StaticType::Enum(expected), StaticType::GenericEnum { name: actual, .. }) => {
                expected == actual || self.same_std_nominal_identity(expected, actual)
            }
            (StaticType::GenericEnum { name: expected, .. }, StaticType::Enum(actual)) => {
                expected == actual || self.same_std_nominal_identity(expected, actual)
            }
            (
                StaticType::EnumMember {
                    enum_name: expected_enum,
                    member: expected_member,
                },
                StaticType::EnumMember {
                    enum_name: actual_enum,
                    member: actual_member,
                },
            ) => {
                (expected_enum == actual_enum
                    || self.same_std_nominal_identity(expected_enum, actual_enum))
                    && expected_member == actual_member
            }
            (
                StaticType::Enum(expected) | StaticType::GenericEnum { name: expected, .. },
                StaticType::EnumMember {
                    enum_name: actual, ..
                },
            ) => expected == actual || self.same_std_nominal_identity(expected, actual),
            (
                StaticType::GenericClass {
                    name: expected_name,
                    arguments: expected_arguments,
                },
                StaticType::GenericClass {
                    name: actual_name,
                    arguments: actual_arguments,
                },
            ) if expected_name == actual_name => {
                expected_arguments.len() == actual_arguments.len()
                    && expected_arguments
                        .iter()
                        .zip(actual_arguments)
                        .all(|(expected, actual)| {
                            self.static_types_compatible(*expected, *actual)
                                && self.static_types_compatible(*actual, *expected)
                        })
            }
            (
                StaticType::Class(expected) | StaticType::Interface(expected),
                StaticType::Class(actual)
                | StaticType::GenericClass { name: actual, .. }
                | StaticType::Interface(actual)
                | StaticType::GenericInterface { name: actual, .. },
            ) if self.class_derives_from(actual, expected)
                || self.interface_derives_from(actual, expected) =>
            {
                true
            }
            (StaticType::Class(_) | StaticType::GenericClass { .. }, StaticType::Class(actual))
            | (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::Class(actual),
            ) => {
                self.named_type_satisfies_static_type(actual, &[], expected_id, &mut HashSet::new())
            }
            (
                StaticType::Class(_) | StaticType::GenericClass { .. },
                StaticType::GenericClass {
                    name: actual,
                    arguments,
                },
            )
            | (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::GenericClass {
                    name: actual,
                    arguments,
                },
            ) => {
                let Some(argument_nodes) = arguments
                    .iter()
                    .map(|argument| self.type_node_for_static_type_argument(*argument))
                    .collect::<Option<Vec<_>>>()
                else {
                    return false;
                };
                self.named_type_satisfies_static_type(
                    actual,
                    &argument_nodes,
                    expected_id,
                    &mut HashSet::new(),
                )
            }
            (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::Interface(actual),
            ) => {
                if self.interface_contracts_structurally_compatible(expected_id, actual_id) {
                    return true;
                }
                self.named_type_satisfies_static_type(actual, &[], expected_id, &mut HashSet::new())
            }
            (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::Int
                | StaticType::String
                | StaticType::Boolean
                | StaticType::Float
                | StaticType::Object
                | StaticType::Literal(_),
            ) => {
                let primitive = match actual {
                    StaticType::Int | StaticType::Literal(StaticLiteral::Int(_)) => "Int",
                    StaticType::String | StaticType::Literal(StaticLiteral::String(_)) => "String",
                    StaticType::Boolean | StaticType::Literal(StaticLiteral::Boolean(_)) => {
                        "Boolean"
                    }
                    StaticType::Float | StaticType::Literal(StaticLiteral::Float(_)) => "Float",
                    StaticType::Object => "Object",
                    _ => return false,
                };
                self.named_type_satisfies_static_type(
                    &core_std_origin(primitive),
                    &[],
                    expected_id,
                    &mut HashSet::new(),
                )
            }
            (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::Array(element) | StaticType::ReadonlyArray(element),
            ) => {
                let collection = if matches!(actual, StaticType::Array(_)) {
                    "Array"
                } else {
                    "ReadonlyArray"
                };
                let Some(argument) = self.type_node_for_static_type_argument(*element) else {
                    return false;
                };
                let Some(name) = self.std_nominal_origin(collection) else {
                    return false;
                };
                self.named_type_satisfies_static_type(
                    &name,
                    &[argument],
                    expected_id,
                    &mut HashSet::new(),
                )
            }
            (
                StaticType::Interface(_) | StaticType::GenericInterface { .. },
                StaticType::GenericInterface {
                    name: actual,
                    arguments,
                },
            ) => {
                if let StaticType::GenericInterface {
                    name: expected,
                    arguments: expected_arguments,
                } = expected
                {
                    if expected == actual && expected_arguments.len() == arguments.len() {
                        return self.generic_arguments_compatible_by_variance(
                            actual,
                            expected_arguments,
                            arguments,
                        );
                    }
                }
                if self.interface_contracts_structurally_compatible(expected_id, actual_id) {
                    return true;
                }
                let Some(argument_nodes) = arguments
                    .iter()
                    .map(|argument| self.type_node_for_static_type_argument(*argument))
                    .collect::<Option<Vec<_>>>()
                else {
                    return false;
                };
                self.named_type_satisfies_static_type(
                    actual,
                    &argument_nodes,
                    expected_id,
                    &mut HashSet::new(),
                )
            }
            _ => false,
        }
    }
}
