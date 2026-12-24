//! Resolver types: assignability.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn static_type_assignable_to_type_node(
        &self,
        actual_id: usize,
        expected: &TypeNode,
        substitutions: &HashMap<String, TypeNode>,
    ) -> bool {
        let expected = substitute_type_node(expected, substitutions);
        let expected = self
            .expand_std_union_type_node(&expected)
            .unwrap_or(expected);
        if self.type_node_shape_key(&expected, &HashMap::new())
            == self.static_type_shape_key(actual_id)
        {
            return true;
        }
        let Some(actual) = self.types.get(actual_id) else {
            return true;
        };
        if matches!(actual, StaticType::Unknown | StaticType::Never) {
            return true;
        }
        if let StaticType::Union(members) = actual {
            return members.iter().all(|member| {
                self.static_type_assignable_to_type_node(*member, &expected, &HashMap::new())
            });
        }
        if let StaticType::Intersection(members) = actual {
            return members.iter().any(|member| {
                self.static_type_assignable_to_type_node(*member, &expected, &HashMap::new())
            });
        }
        match &expected.kind {
            TypeNodeKind::Parenthesized(inner) => {
                return self.static_type_assignable_to_type_node(actual_id, inner, &HashMap::new());
            }
            TypeNodeKind::Union(members) => {
                return members.iter().any(|member| {
                    self.static_type_assignable_to_type_node(actual_id, member, &HashMap::new())
                });
            }
            TypeNodeKind::Intersection(members) => {
                return members.iter().all(|member| {
                    self.static_type_assignable_to_type_node(actual_id, member, &HashMap::new())
                });
            }
            TypeNodeKind::Tuple(expected_elements) => {
                return match actual {
                    StaticType::Tuple(actual_elements) => {
                        actual_elements.len() == expected_elements.len()
                            && actual_elements.iter().zip(expected_elements).all(
                                |(actual_element, expected_element)| {
                                    self.static_type_assignable_to_type_node(
                                        *actual_element,
                                        expected_element,
                                        &HashMap::new(),
                                    ) && self.type_node_accepts_static_type(
                                        expected_element,
                                        *actual_element,
                                        &HashMap::new(),
                                    )
                                },
                            )
                    }
                    _ => false,
                };
            }
            TypeNodeKind::Readonly(inner) => match &inner.kind {
                TypeNodeKind::Tuple(expected_elements) => {
                    return match actual {
                        StaticType::Tuple(actual_elements)
                        | StaticType::ReadonlyTuple(actual_elements) => {
                            actual_elements.len() == expected_elements.len()
                                && actual_elements.iter().zip(expected_elements).all(
                                    |(actual_element, expected_element)| {
                                        self.static_type_assignable_to_type_node(
                                            *actual_element,
                                            expected_element,
                                            &HashMap::new(),
                                        )
                                    },
                                )
                        }
                        _ => false,
                    };
                }
                TypeNodeKind::Array(expected_element) => {
                    return match actual {
                        StaticType::Array(actual_element)
                        | StaticType::ReadonlyArray(actual_element) => self
                            .static_type_assignable_to_type_node(
                                *actual_element,
                                expected_element,
                                &HashMap::new(),
                            ),
                        _ => false,
                    };
                }
                _ => {}
            },
            _ => {}
        }
        let Some(expected_name) = self.canonical_type_node_name(&expected) else {
            return false;
        };
        if let StaticType::GenericInterface {
            name: actual_name,
            arguments: actual_arguments,
        } = actual
        {
            if actual_name == &expected_name {
                let expected_arguments = type_node_arguments(&expected);
                if !expected_arguments.is_empty() || !actual_arguments.is_empty() {
                    return self.generic_type_node_arguments_compatible(
                        &expected_name,
                        expected_arguments,
                        actual_arguments,
                        &HashMap::new(),
                        true,
                    );
                }
            }
        }
        if let Some(primitive) = std_prelude_instance_type(&expected_name) {
            return match actual {
                StaticType::Literal(literal) => {
                    std::mem::discriminant(&primitive)
                        == std::mem::discriminant(&literal.primitive())
                }
                _ if matches!(primitive, StaticType::Object) => is_reference_type(actual),
                _ => std::mem::discriminant(&primitive) == std::mem::discriminant(actual),
            };
        }
        match expected_name.as_str() {
            "unknown" => true,
            "never" => matches!(actual, StaticType::Never),
            "null" => matches!(actual, StaticType::Null),
            "undefined" | "void" => matches!(actual, StaticType::Undefined | StaticType::Void),
            _ => match actual {
                StaticType::Class(name) => {
                    let Some(expected_id) = self.static_type_id_for_type_node(&expected) else {
                        return self.classes.contains_key(&expected_name)
                            && self.class_derives_from(name, &expected_name);
                    };
                    self.named_type_satisfies_static_type(
                        name,
                        &[],
                        expected_id,
                        &mut HashSet::new(),
                    )
                }
                StaticType::GenericClass { name, arguments } => {
                    let Some(argument_nodes) = arguments
                        .iter()
                        .map(|argument| self.type_node_for_static_type_argument(*argument))
                        .collect::<Option<Vec<_>>>()
                    else {
                        return false;
                    };
                    let Some(expected_id) = self.static_type_id_for_type_node(&expected) else {
                        return false;
                    };
                    self.named_type_satisfies_static_type(
                        name,
                        &argument_nodes,
                        expected_id,
                        &mut HashSet::new(),
                    )
                }
                StaticType::Interface(name) => {
                    let Some(expected_id) = self.static_type_id_for_type_node(&expected) else {
                        return name == &expected_name
                            || self.interface_derives_from(name, &expected_name);
                    };
                    self.named_type_satisfies_static_type(
                        name,
                        &[],
                        expected_id,
                        &mut HashSet::new(),
                    )
                }
                StaticType::GenericInterface { name, arguments } => {
                    let Some(argument_nodes) = arguments
                        .iter()
                        .map(|argument| self.type_node_for_static_type_argument(*argument))
                        .collect::<Option<Vec<_>>>()
                    else {
                        return false;
                    };
                    let Some(expected_id) = self.static_type_id_for_type_node(&expected) else {
                        let actual_node = TypeNode {
                            span: expected.span,
                            kind: TypeNodeKind::Named {
                                name: Identifier::new(expected.span, name),
                                arguments: argument_nodes,
                            },
                        };
                        return self.type_node_satisfies_type_node(
                            &actual_node,
                            &expected,
                            &mut HashSet::new(),
                        );
                    };
                    self.named_type_satisfies_static_type(
                        name,
                        &argument_nodes,
                        expected_id,
                        &mut HashSet::new(),
                    )
                }
                StaticType::Enum(name) | StaticType::GenericEnum { name, .. } => {
                    name == &expected_name
                }
                StaticType::Promise { value, error } => {
                    if expected_name != "Promise" {
                        return false;
                    }
                    let expected_arguments = type_node_arguments(&expected);
                    let Some(expected_value) = expected_arguments.first() else {
                        return false;
                    };
                    if !self.static_type_assignable_to_type_node(
                        *value,
                        expected_value,
                        &HashMap::new(),
                    ) {
                        return false;
                    }
                    match expected_arguments.get(1) {
                        Some(expected_error) => self.static_type_assignable_to_type_node(
                            *error,
                            expected_error,
                            &HashMap::new(),
                        ),
                        None => matches!(self.types.get(*error), Some(StaticType::Never)),
                    }
                }
                StaticType::Array(element) | StaticType::ReadonlyArray(element) => {
                    let readonly = matches!(actual, StaticType::ReadonlyArray(_));
                    let Some(argument_node) = self.type_node_for_static_type_argument(*element)
                    else {
                        return false;
                    };
                    let name = if readonly { "ReadonlyArray" } else { "Array" };
                    let Some(expected_id) = self.static_type_id_for_type_node(&expected) else {
                        let actual_node = TypeNode {
                            span: expected.span,
                            kind: TypeNodeKind::Named {
                                name: Identifier::new(expected.span, name),
                                arguments: vec![argument_node],
                            },
                        };
                        return self.type_node_satisfies_type_node(
                            &actual_node,
                            &expected,
                            &mut HashSet::new(),
                        );
                    };
                    self.named_type_satisfies_static_type(
                        name,
                        &[argument_node],
                        expected_id,
                        &mut HashSet::new(),
                    )
                }
                StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                    let readonly = matches!(actual, StaticType::ReadonlyTuple(_));
                    let Some(argument_nodes) = elements
                        .iter()
                        .map(|element| self.type_node_for_static_type_argument(*element))
                        .collect::<Option<Vec<_>>>()
                    else {
                        return false;
                    };
                    let inner = TypeNode {
                        span: expected.span,
                        kind: TypeNodeKind::Tuple(argument_nodes),
                    };
                    let actual_node = if readonly {
                        TypeNode {
                            span: expected.span,
                            kind: TypeNodeKind::Readonly(Box::new(inner)),
                        }
                    } else {
                        inner
                    };
                    let Some(expected_id) = self.static_type_id_for_type_node(&expected) else {
                        return self.type_node_satisfies_type_node(
                            &actual_node,
                            &expected,
                            &mut HashSet::new(),
                        );
                    };
                    self.type_node_satisfies_static_type(
                        &actual_node,
                        &HashMap::new(),
                        expected_id,
                        &mut HashSet::new(),
                    )
                }
                _ => false,
            },
        }
    }

    pub(in crate::resolve) fn type_node_accepts_static_type(
        &self,
        expected: &TypeNode,
        actual_id: usize,
        substitutions: &HashMap<String, TypeNode>,
    ) -> bool {
        let expected = substitute_type_node(expected, substitutions);
        if self.type_node_shape_key(&expected, &HashMap::new())
            == self.static_type_shape_key(actual_id)
        {
            return true;
        }
        let Some(actual) = self.types.get(actual_id) else {
            return true;
        };
        if matches!(actual, StaticType::Unknown) {
            return true;
        }
        if matches!(actual, StaticType::Never) {
            return false;
        }
        if let StaticType::Union(members) = actual {
            return members.iter().any(|member| {
                self.type_node_accepts_static_type(&expected, *member, &HashMap::new())
            });
        }
        if let StaticType::Intersection(members) = actual {
            return members.iter().all(|member| {
                self.type_node_accepts_static_type(&expected, *member, &HashMap::new())
            });
        }
        match &expected.kind {
            TypeNodeKind::Parenthesized(inner) => {
                return self.type_node_accepts_static_type(inner, actual_id, &HashMap::new());
            }
            TypeNodeKind::Union(members) => {
                return members.iter().all(|member| {
                    self.type_node_accepts_static_type(member, actual_id, &HashMap::new())
                });
            }
            TypeNodeKind::Intersection(members) => {
                return members.iter().any(|member| {
                    self.type_node_accepts_static_type(member, actual_id, &HashMap::new())
                });
            }
            TypeNodeKind::Tuple(expected_elements) => {
                return match actual {
                    StaticType::Tuple(actual_elements) => {
                        actual_elements.len() == expected_elements.len()
                            && actual_elements.iter().zip(expected_elements).all(
                                |(actual_element, expected_element)| {
                                    self.type_node_accepts_static_type(
                                        expected_element,
                                        *actual_element,
                                        &HashMap::new(),
                                    ) && self.static_type_assignable_to_type_node(
                                        *actual_element,
                                        expected_element,
                                        &HashMap::new(),
                                    )
                                },
                            )
                    }
                    _ => false,
                };
            }
            TypeNodeKind::Readonly(inner) => match &inner.kind {
                TypeNodeKind::Tuple(expected_elements) => {
                    return match actual {
                        StaticType::Tuple(actual_elements)
                        | StaticType::ReadonlyTuple(actual_elements) => {
                            actual_elements.len() == expected_elements.len()
                                && actual_elements.iter().zip(expected_elements).all(
                                    |(actual_element, expected_element)| {
                                        self.type_node_accepts_static_type(
                                            expected_element,
                                            *actual_element,
                                            &HashMap::new(),
                                        )
                                    },
                                )
                        }
                        _ => false,
                    };
                }
                TypeNodeKind::Array(expected_element) => {
                    return match actual {
                        StaticType::Array(actual_element)
                        | StaticType::ReadonlyArray(actual_element) => self
                            .type_node_accepts_static_type(
                                expected_element,
                                *actual_element,
                                &HashMap::new(),
                            ),
                        _ => false,
                    };
                }
                _ => {}
            },
            _ => {}
        }
        let Some(expected_name) = self.canonical_type_node_name(&expected) else {
            return false;
        };
        if expected_name == "never" {
            return true;
        }
        if expected_name == "unknown" {
            return false;
        }
        if let StaticType::GenericInterface {
            name: actual_name,
            arguments: actual_arguments,
        } = actual
        {
            if actual_name == &expected_name {
                let expected_arguments = type_node_arguments(&expected);
                if !expected_arguments.is_empty() || !actual_arguments.is_empty() {
                    return self.generic_type_node_arguments_compatible(
                        &expected_name,
                        expected_arguments,
                        actual_arguments,
                        &HashMap::new(),
                        false,
                    );
                }
            }
        }
        let prelude = std_prelude_class_name(&expected_name);
        match actual {
            StaticType::Object => true,
            StaticType::Int | StaticType::Literal(StaticLiteral::Int(_)) => {
                matches!(prelude, Some("Int" | "Float"))
                    || matches!(&expected.kind, TypeNodeKind::Literal(TypeLiteral::Int(_)))
            }
            StaticType::String | StaticType::Literal(StaticLiteral::String(_)) => {
                prelude == Some("String")
                    || matches!(
                        &expected.kind,
                        TypeNodeKind::Literal(TypeLiteral::String(_))
                    )
            }
            StaticType::Boolean | StaticType::Literal(StaticLiteral::Boolean(_)) => {
                prelude == Some("Boolean")
                    || matches!(
                        &expected.kind,
                        TypeNodeKind::Literal(TypeLiteral::Boolean(_))
                    )
            }
            StaticType::Float | StaticType::Literal(StaticLiteral::Float(_)) => {
                prelude == Some("Float")
                    || matches!(&expected.kind, TypeNodeKind::Literal(TypeLiteral::Float(_)))
            }
            StaticType::Symbol => prelude == Some("Symbol"),
            StaticType::Null => expected_name == "null",
            StaticType::Undefined => matches!(expected_name.as_str(), "undefined" | "void"),
            StaticType::Void => expected_name == "void",
            StaticType::Class(actual_name)
            | StaticType::GenericClass {
                name: actual_name, ..
            } => {
                self.class_derives_from(&expected_name, actual_name)
                    || self.class_implements(&expected_name, actual_name)
            }
            StaticType::Interface(actual_name)
            | StaticType::GenericInterface {
                name: actual_name, ..
            } => {
                expected_name == *actual_name
                    || self.interface_derives_from(&expected_name, actual_name)
            }
            StaticType::Enum(actual_name)
            | StaticType::GenericEnum {
                name: actual_name, ..
            } => expected_name == *actual_name,
            StaticType::Promise { value, error } => {
                if expected_name != "Promise" {
                    return false;
                }
                let expected_arguments = type_node_arguments(&expected);
                let Some(expected_value) = expected_arguments.first() else {
                    return false;
                };
                if !self.type_node_accepts_static_type(expected_value, *value, &HashMap::new()) {
                    return false;
                }
                match expected_arguments.get(1) {
                    Some(expected_error) => {
                        self.type_node_accepts_static_type(expected_error, *error, &HashMap::new())
                    }
                    None => matches!(self.types.get(*error), Some(StaticType::Never)),
                }
            }
            _ => false,
        }
    }

    pub(in crate::resolve) fn generic_type_node_arguments_compatible(
        &self,
        name: &str,
        expected_arguments: &[TypeNode],
        actual_arguments: &[usize],
        substitutions: &HashMap<String, TypeNode>,
        actual_is_subtype: bool,
    ) -> bool {
        if expected_arguments.is_empty() != actual_arguments.is_empty() {
            return false;
        }
        // Interface defaults may be elided on either side, so only the
        // explicitly supplied prefix is compared; trailing arguments are
        // implied by the interface's default definitions.
        let compared = expected_arguments.len().min(actual_arguments.len());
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
        expected_arguments
            .iter()
            .zip(actual_arguments)
            .take(compared)
            .enumerate()
            .all(|(index, (expected_argument, actual_argument))| {
                let variance = parameters
                    .get(index)
                    .map_or(TypeParameterVariance::Invariant, |parameter| {
                        self.interface_parameter_variance(name, parameter)
                    });
                let actual_below_expected = self.static_type_assignable_to_type_node(
                    *actual_argument,
                    expected_argument,
                    substitutions,
                );
                let expected_below_actual = self.type_node_accepts_static_type(
                    expected_argument,
                    *actual_argument,
                    substitutions,
                );
                match (actual_is_subtype, variance) {
                    (true, TypeParameterVariance::Covariant)
                    | (false, TypeParameterVariance::Contravariant) => actual_below_expected,
                    (true, TypeParameterVariance::Contravariant)
                    | (false, TypeParameterVariance::Covariant) => expected_below_actual,
                    (
                        true | false,
                        TypeParameterVariance::Invariant | TypeParameterVariance::Absent,
                    ) => actual_below_expected && expected_below_actual,
                }
            })
    }

    pub(in crate::resolve) fn static_type_is_nullish(&self, type_id: usize) -> bool {
        matches!(
            self.types.get(type_id),
            Some(StaticType::Null | StaticType::Undefined)
        )
    }

    pub(in crate::resolve) fn static_type_may_be_nullish(&self, type_id: usize) -> bool {
        match self.types.get(type_id) {
            Some(StaticType::Union(members)) => members
                .iter()
                .any(|member| self.static_type_is_nullish(*member)),
            _ => self.static_type_is_nullish(type_id),
        }
    }

    pub(in crate::resolve) fn non_nullish_type(&mut self, type_id: usize) -> Option<usize> {
        match self.types.get(type_id)? {
            StaticType::Null | StaticType::Undefined => Some(self.intern_type(StaticType::Never)),
            StaticType::Union(members) => {
                let remaining = members
                    .iter()
                    .copied()
                    .filter(|member| !self.static_type_is_nullish(*member))
                    .collect::<Vec<_>>();
                if remaining.len() == members.len() {
                    Some(type_id)
                } else {
                    Some(self.intern_union(remaining))
                }
            }
            _ => Some(type_id),
        }
    }

    pub(in crate::resolve) fn normalize_static_type(&self, static_type: StaticType) -> StaticType {
        let StaticType::Union(members) = static_type else {
            return static_type;
        };
        let mut flattened = Vec::<usize>::new();
        let mut seen = HashSet::new();
        for member in members {
            match self.types.get(member) {
                Some(StaticType::Unknown) => return StaticType::Unknown,
                Some(StaticType::Never) => {}
                Some(StaticType::Union(nested)) => {
                    for nested_member in nested {
                        if let Some(nested_type) = self.types.get(*nested_member) {
                            let key = self.static_type_key(nested_type);
                            if seen.insert(key) {
                                flattened.push(*nested_member);
                            }
                        }
                    }
                }
                Some(static_type) => {
                    let key = self.static_type_key(static_type);
                    if seen.insert(key) {
                        flattened.push(member);
                    }
                }
                None => {}
            }
        }
        match flattened.as_slice() {
            [] => StaticType::Never,
            [only] => self.types.get(*only).cloned().unwrap_or(StaticType::Never),
            _ => {
                flattened.sort_by_key(|member| {
                    self.types
                        .get(*member)
                        .map_or_else(String::new, |member| self.static_type_key(member))
                });
                StaticType::Union(flattened)
            }
        }
    }

    pub(in crate::resolve) fn static_type_key(&self, static_type: &StaticType) -> String {
        match static_type {
            StaticType::This(bound) => format!("this:{bound:?}"),
            StaticType::Unknown => "unknown".to_owned(),
            StaticType::TypeParameter { id, name } => {
                format!("type-parameter:{id}:{name}")
            }
            StaticType::Never => "never".to_owned(),
            StaticType::Void => "void".to_owned(),
            StaticType::Object => "object".to_owned(),
            StaticType::Namespace(path) => format!("namespace:{path}"),
            StaticType::Function { signatures } => {
                let mut signatures = signatures
                    .iter()
                    .map(|signature| self.static_function_signature_key(signature))
                    .collect::<Vec<_>>();
                signatures.sort();
                format!("function:{{{}}}", signatures.join("|"))
            }
            StaticType::Tuple(elements) => format!(
                "tuple:[{}]",
                elements
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|element| self.static_type_key(element))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::ReadonlyTuple(elements) => format!(
                "readonly-tuple:[{}]",
                elements
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|element| self.static_type_key(element))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Array(element) => format!(
                "array:{}",
                self.types
                    .get(*element)
                    .map_or_else(|| "?".to_owned(), |element| self.static_type_key(element))
            ),
            StaticType::ReadonlyArray(element) => format!(
                "readonly-array:{}",
                self.types
                    .get(*element)
                    .map_or_else(|| "?".to_owned(), |element| self.static_type_key(element))
            ),
            StaticType::Promise { value, error } => format!(
                "promise:<{},{}>",
                self.types
                    .get(*value)
                    .map_or_else(|| "?".to_owned(), |value| self.static_type_key(value)),
                self.types
                    .get(*error)
                    .map_or_else(|| "?".to_owned(), |error| self.static_type_key(error))
            ),
            StaticType::Class(name) => format!("class:{name}"),
            StaticType::GenericClass { name, arguments } => format!(
                "generic-class:{name}<{}>",
                arguments
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|argument| self.static_type_key(argument))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Interface(name) => format!("interface:{name}"),
            StaticType::GenericInterface { name, arguments } => format!(
                "generic-interface:{name}<{}>",
                arguments
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|argument| self.static_type_key(argument))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Intersection(members) => format!(
                "intersection:({})",
                members
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|member| self.static_type_key(member))
                    .collect::<Vec<_>>()
                    .join("&")
            ),
            StaticType::Union(members) => format!(
                "union:({})",
                members
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|member| self.static_type_key(member))
                    .collect::<Vec<_>>()
                    .join("|")
            ),
            StaticType::Boolean => "boolean".to_owned(),
            StaticType::Int => "Int".to_owned(),
            StaticType::String => "string".to_owned(),
            StaticType::Float => "Float".to_owned(),
            StaticType::Symbol => "symbol".to_owned(),
            StaticType::Null => "null".to_owned(),
            StaticType::Undefined => "undefined".to_owned(),
            StaticType::Literal(literal) => literal.key(),
            StaticType::Enum(name) => format!("enum:{name}"),
            StaticType::EnumMember { enum_name, member } => {
                format!("enum-member:{enum_name}.{member}")
            }
            StaticType::GenericEnum { name, arguments } => format!(
                "generic-enum:{name}<{}>",
                arguments
                    .iter()
                    .filter_map(|index| self.types.get(*index))
                    .map(|argument| self.static_type_key(argument))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Structural(object_index) => format!(
                "structural:{}",
                self.object_types.get(*object_index).map_or_else(
                    || "?".to_owned(),
                    |object| self.structural_object_key(object)
                )
            ),
        }
    }

    pub(in crate::resolve) fn static_function_signature_key(
        &self,
        signature: &StaticFunctionSignature,
    ) -> String {
        format!(
            "{}{}{}({})->{}",
            if signature.is_construct {
                "new"
            } else {
                "call"
            },
            signature.constructor_owner.as_deref().unwrap_or(""),
            if signature.type_parameters.is_empty() {
                String::new()
            } else {
                format!(
                    "<{}>",
                    signature
                        .type_parameters
                        .iter()
                        .map(|parameter| format!(
                            "{}:{}:{}",
                            self.static_type_key_for_id(parameter.type_id),
                            parameter.constraint.map_or_else(
                                || "?".to_owned(),
                                |constraint| { self.static_type_key_for_id(constraint) }
                            ),
                            parameter.default.map_or_else(
                                || "?".to_owned(),
                                |default| { self.static_type_key_for_id(default) }
                            )
                        ))
                        .collect::<Vec<_>>()
                        .join(",")
                )
            },
            signature
                .parameters
                .iter()
                .map(|parameter| format!(
                    "{}{}:{}",
                    if parameter.is_rest { "..." } else { "" },
                    if parameter.optional { "?" } else { "" },
                    self.static_type_key_for_id(parameter.type_id)
                ))
                .collect::<Vec<_>>()
                .join(","),
            self.static_type_key_for_id(signature.return_type)
        )
    }
}
