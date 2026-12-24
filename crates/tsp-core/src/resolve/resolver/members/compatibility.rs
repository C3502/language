//! Resolver members: compatibility.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_interface_property_contract(
        &mut self,
        class_name: &str,
        interface_name: &str,
        member_name: &str,
        interface_property: &PropertyContract,
        class_property: &PropertyContract,
        substitutions: &HashMap<String, usize>,
    ) {
        if !interface_property.readonly && class_property.readonly {
            self.diagnostics.push(Diagnostic::error_with_code(
                class_property.span,
                "implements-member-type",
                format!(
                    "class `{class_name}` member `{member_name}` must be mutable to satisfy mutable interface member `{interface_name}.{member_name}`"
                ),
            ));
            return;
        }

        let Some(interface_type) = interface_property.type_node.as_ref() else {
            return;
        };
        let Some(interface_type) = self.static_type_for_annotation_inner(
            interface_type,
            substitutions,
            &mut HashSet::new(),
        ) else {
            return;
        };
        let class_type = self.property_contract_static_type(class_property, &HashMap::new());
        let Some(class_type) = class_type else {
            return;
        };
        let compatible = if interface_property.readonly {
            self.static_types_compatible(interface_type, class_type)
        } else {
            self.static_types_compatible(interface_type, class_type)
                && self.static_types_compatible(class_type, interface_type)
        };
        if compatible {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            class_property.span,
            "implements-member-type",
            format!(
                "class `{class_name}` member `{member_name}` has type `{}`, which is not compatible with interface `{interface_name}.{member_name}` type `{}`",
                self.display_static_type(class_type),
                self.display_static_type(interface_type)
            ),
        ));
    }

    pub(in crate::resolve) fn interface_method_compatibility(
        &mut self,
        interface_method: &CallableContract,
        class_methods: &[CallableContract],
        substitutions: &HashMap<String, usize>,
    ) -> ContractCompatibility {
        let mut saw_unknown = false;
        for class_method in class_methods {
            match self.callable_contract_compatibility(
                interface_method,
                class_method,
                substitutions,
            ) {
                ContractCompatibility::Compatible => return ContractCompatibility::Compatible,
                ContractCompatibility::Unknown => saw_unknown = true,
                ContractCompatibility::Mismatch => {}
            }
        }
        if saw_unknown {
            ContractCompatibility::Unknown
        } else {
            ContractCompatibility::Mismatch
        }
    }

    pub(in crate::resolve) fn callable_contract_compatibility(
        &mut self,
        interface_method: &CallableContract,
        class_method: &CallableContract,
        substitutions: &HashMap<String, usize>,
    ) -> ContractCompatibility {
        let expected = self.static_function_signature_for_contract_with_substitutions(
            interface_method,
            substitutions,
        );
        let actual = self.static_function_signature_for_contract(class_method);
        if self.static_function_signature_assignable(&expected, &actual) {
            ContractCompatibility::Compatible
        } else {
            ContractCompatibility::Mismatch
        }
    }

    pub(in crate::resolve) fn find_member(
        &self,
        class_name: &str,
        member: &str,
        prefer_static: bool,
    ) -> Option<(String, bool, MemberAccess)> {
        self.find_member_with_position(class_name, member, prefer_static)
            .or_else(|| self.find_member_with_position(class_name, member, !prefer_static))
    }

    pub(in crate::resolve) fn find_member_with_position(
        &self,
        class_name: &str,
        member: &str,
        is_static: bool,
    ) -> Option<(String, bool, MemberAccess)> {
        let mut pending = vec![class_name.to_owned()];
        let mut visited = HashSet::new();
        while let Some(class_name) = pending.pop() {
            if !visited.insert(class_name.clone()) {
                continue;
            }
            let Some(info) = self.classes.get(&class_name) else {
                continue;
            };
            let access = if is_static {
                info.static_access.get(member)
            } else {
                info.instance_access.get(member)
            };
            if let Some(access) = access {
                return Some((class_name, is_static, *access));
            }
            pending.extend(info.bases.iter().cloned());
        }
        None
    }

    pub(in crate::resolve) fn class_derives_from(&self, class_name: &str, base: &str) -> bool {
        let class_name = self
            .std_nominal_origin(class_name)
            .unwrap_or_else(|| class_name.to_owned());
        let base = self
            .std_nominal_origin(base)
            .unwrap_or_else(|| base.to_owned());
        let mut pending = vec![class_name];
        let mut visited = HashSet::new();
        while let Some(class_name) = pending.pop() {
            if class_name == base {
                return true;
            }
            if !visited.insert(class_name.clone()) {
                continue;
            }
            let Some(info) = self.classes.get(&class_name) else {
                continue;
            };
            pending.extend(info.bases.iter().cloned());
        }
        false
    }

    pub(in crate::resolve) fn class_implements(
        &self,
        class_name: &str,
        interface_name: &str,
    ) -> bool {
        let mut pending = vec![class_name.to_owned()];
        let mut visited = HashSet::new();
        while let Some(class_name) = pending.pop() {
            if !visited.insert(class_name.clone()) {
                continue;
            }
            let Some(info) = self.classes.get(&class_name) else {
                continue;
            };
            if info.implemented_interfaces.iter().any(|implemented| {
                self.canonical_type_name(implemented).unwrap_or(implemented)
                    == self
                        .canonical_type_name(interface_name)
                        .unwrap_or(interface_name)
            }) {
                return true;
            }
            pending.extend(info.bases.iter().cloned());
        }
        false
    }

    pub(in crate::resolve) fn interface_derives_from(
        &self,
        interface_name: &str,
        base: &str,
    ) -> bool {
        let interface_name = self
            .std_nominal_origin(interface_name)
            .unwrap_or_else(|| interface_name.to_owned());
        let base = self
            .std_nominal_origin(base)
            .unwrap_or_else(|| base.to_owned());
        let mut pending = vec![interface_name];
        let mut visited = HashSet::new();
        while let Some(interface_name) = pending.pop() {
            if interface_name == base {
                return true;
            }
            if !visited.insert(interface_name.clone()) {
                continue;
            }
            let Some(contract) = self.interfaces.get(&interface_name) else {
                continue;
            };
            pending.extend(contract.bases.iter().cloned());
        }
        false
    }

    pub(in crate::resolve) fn named_type_satisfies_static_type(
        &self,
        name: &str,
        arguments: &[TypeNode],
        expected_id: usize,
        visited: &mut HashSet<String>,
    ) -> bool {
        let canonical = self.canonical_type_name(name).unwrap_or(name);
        let contract = self.interfaces.get(name).or_else(|| {
            (canonical != name)
                .then(|| self.interfaces.get(canonical))
                .flatten()
        });
        // An interface reference may omit trailing type parameters that have
        // defaults (for example `Iterable<T>` or `ReadonlyArray<T>`). Expand
        // those defaults before comparing shapes so a class that implements
        // the short form matches the fully instantiated interface type.
        let span = Span::empty(0);
        let this_node = TypeNode {
            span,
            kind: TypeNodeKind::Named {
                name: Identifier::new(span, name),
                arguments: arguments.to_vec(),
            },
        };
        let mut effective_arguments = arguments.to_vec();
        if let Some(contract) = contract {
            let mut defaults = HashMap::new();
            for (index, parameter) in contract.type_parameters.iter().enumerate() {
                let argument = arguments.get(index).cloned().or_else(|| {
                    parameter.default.as_ref().map(|default| {
                        let substituted = substitute_type_node(default, &defaults);
                        match &substituted.kind {
                            TypeNodeKind::Named { name, arguments }
                                if name.name == "this" && arguments.is_empty() =>
                            {
                                this_node.clone()
                            }
                            _ => substituted,
                        }
                    })
                });
                let Some(argument) = argument else {
                    break;
                };
                defaults.insert(parameter.name.name.clone(), argument.clone());
                if index < effective_arguments.len() {
                    effective_arguments[index] = argument;
                } else {
                    effective_arguments.push(argument);
                }
            }
        }
        let argument_shapes = effective_arguments
            .iter()
            .map(|argument| self.type_node_shape_key(argument, &HashMap::new()))
            .collect::<Vec<_>>();
        let current_shape = if argument_shapes.is_empty() {
            name.to_owned()
        } else {
            format!("{name}<{}>", argument_shapes.join(","))
        };
        if current_shape == self.static_type_shape_key(expected_id) {
            return true;
        }
        if !visited.insert(format!("{canonical}<{}>", argument_shapes.join(","))) {
            return false;
        }

        if stdlib::standard_type_bases(canonical).iter().any(|base| {
            std_type_node(base).is_some_and(|base| {
                self.type_node_satisfies_static_type(&base, &HashMap::new(), expected_id, visited)
            })
        }) {
            return true;
        }

        if let Some(contract) = self.interfaces.get(name).or_else(|| {
            (canonical != name)
                .then(|| self.interfaces.get(canonical))
                .flatten()
        }) {
            let mut substitutions = contract
                .type_parameters
                .iter()
                .enumerate()
                .filter_map(|(index, parameter)| {
                    effective_arguments
                        .get(index)
                        .cloned()
                        .map(|argument| (parameter.name.name.clone(), argument))
                })
                .collect::<HashMap<_, _>>();
            substitutions.insert("this".to_owned(), this_node.clone());
            if contract.base_types.iter().any(|base| {
                self.type_node_satisfies_static_type(base, &substitutions, expected_id, visited)
            }) {
                return true;
            }
        }

        let Some(info) = self.classes.get(name).or_else(|| {
            (canonical != name)
                .then(|| self.classes.get(canonical))
                .flatten()
        }) else {
            return false;
        };
        let mut substitutions = info
            .type_parameters
            .iter()
            .enumerate()
            .filter_map(|(index, parameter)| {
                arguments
                    .get(index)
                    .or(parameter.default.as_ref())
                    .cloned()
                    .map(|argument| (parameter.name.name.clone(), argument))
            })
            .collect::<HashMap<_, _>>();
        substitutions.insert("this".to_owned(), this_node.clone());
        info.base_types.iter().any(|base| {
            let base = self.expand_interface_defaults(base, &substitutions);
            self.type_node_satisfies_static_type(&base, &substitutions, expected_id, visited)
        }) || info.implemented_interface_types.iter().any(|implemented| {
            let implemented = self.expand_interface_defaults(implemented, &substitutions);
            self.type_node_satisfies_static_type(&implemented, &substitutions, expected_id, visited)
        })
    }

    pub(in crate::resolve) fn expand_interface_defaults(
        &self,
        type_node: &TypeNode,
        substitutions: &HashMap<String, TypeNode>,
    ) -> TypeNode {
        let Some(name) = self.canonical_type_node_name(type_node) else {
            return type_node.clone();
        };
        let Some(contract) = self.interfaces.get(&name) else {
            return type_node.clone();
        };
        let arguments = type_node_arguments(type_node);
        if arguments.len() >= contract.type_parameters.len() {
            return type_node.clone();
        }
        let mut expanded = arguments.to_vec();
        let mut local_substitutions = substitutions.clone();
        for (index, parameter) in contract.type_parameters.iter().enumerate() {
            let argument = if let Some(existing) = expanded.get(index) {
                existing.clone()
            } else if let Some(default) = &parameter.default {
                substitute_type_node(default, &local_substitutions)
            } else {
                break;
            };
            local_substitutions.insert(parameter.name.name.clone(), argument.clone());
            if index < expanded.len() {
                expanded[index] = argument;
            } else {
                expanded.push(argument);
            }
        }
        if expanded.len() == arguments.len() {
            return type_node.clone();
        }
        let mut node = type_node.clone();
        match &mut node.kind {
            TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
                *arguments = expanded;
            }
            _ => return type_node.clone(),
        }
        node
    }

    pub(in crate::resolve) fn type_node_for_static_type_argument(
        &self,
        type_id: usize,
    ) -> Option<TypeNode> {
        self.type_node_for_static_type_argument_inner(type_id, &mut HashSet::new())
    }

    pub(in crate::resolve) fn type_node_for_static_type_argument_inner(
        &self,
        type_id: usize,
        visiting: &mut HashSet<usize>,
    ) -> Option<TypeNode> {
        if !visiting.insert(type_id) {
            return None;
        }
        let span = Span::empty(0);
        let named = |name: &str, arguments: Vec<TypeNode>| TypeNode {
            span,
            kind: TypeNodeKind::Named {
                name: Identifier::new(span, name),
                arguments,
            },
        };
        let argument_nodes = |arguments: &[usize], visiting: &mut HashSet<usize>| {
            arguments
                .iter()
                .map(|argument| self.type_node_for_static_type_argument_inner(*argument, visiting))
                .collect::<Option<Vec<_>>>()
        };
        let result = match self.types.get(type_id)? {
            StaticType::This(_) => Some(named("this", Vec::new())),
            StaticType::Unknown => Some(named("unknown", Vec::new())),
            StaticType::TypeParameter { .. } => Some(named("unknown", Vec::new())),
            StaticType::Never => Some(named("never", Vec::new())),
            StaticType::Void => Some(named("void", Vec::new())),
            StaticType::Object => Some(named(&core_std_origin("Object"), Vec::new())),
            StaticType::Function { signatures }
                if signatures.len() == 1 && signatures[0].type_parameters.is_empty() =>
            {
                let signature = &signatures[0];
                let parameters = signature
                    .parameters
                    .iter()
                    .map(|p| {
                        Some(TypeFunctionParameter {
                            span,
                            name: None,
                            type_node: self
                                .type_node_for_static_type_argument_inner(p.type_id, visiting)?,
                            optional: p.optional,
                            is_rest: p.is_rest,
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(TypeNode {
                    span,
                    kind: TypeNodeKind::Function(TypeFunction {
                        type_parameters: vec![],
                        parameters,
                        is_construct: signature.is_construct,
                        type_node: Box::new(self.type_node_for_static_type_argument_inner(
                            signature.return_type,
                            visiting,
                        )?),
                    }),
                })
            }
            StaticType::Namespace(_) | StaticType::Function { .. } => None,
            StaticType::Tuple(elements) => {
                argument_nodes(elements, visiting).map(|elements| TypeNode {
                    span,
                    kind: TypeNodeKind::Tuple(elements),
                })
            }
            StaticType::ReadonlyTuple(elements) => {
                argument_nodes(elements, visiting).map(|elements| TypeNode {
                    span,
                    kind: TypeNodeKind::Readonly(Box::new(TypeNode {
                        span,
                        kind: TypeNodeKind::Tuple(elements),
                    })),
                })
            }
            StaticType::Array(element) => {
                argument_nodes(&[*element], visiting).map(|arguments| named("Array", arguments))
            }
            StaticType::ReadonlyArray(element) => argument_nodes(&[*element], visiting)
                .map(|arguments| named("ReadonlyArray", arguments)),
            StaticType::Promise { value, error } => argument_nodes(&[*value, *error], visiting)
                .map(|arguments| named("Promise", arguments)),
            StaticType::Class(name) | StaticType::Interface(name) | StaticType::Enum(name) => {
                Some(named(name, Vec::new()))
            }
            StaticType::EnumMember { enum_name, member } => Some(TypeNode {
                span,
                kind: TypeNodeKind::Qualified {
                    name: EntityName {
                        span,
                        segments: vec![
                            Identifier::new(span, enum_name),
                            Identifier::new(span, member),
                        ],
                    },
                    arguments: Vec::new(),
                },
            }),
            StaticType::GenericClass { name, arguments }
            | StaticType::GenericInterface { name, arguments }
            | StaticType::GenericEnum { name, arguments } => {
                argument_nodes(arguments, visiting).map(|arguments| named(name, arguments))
            }
            StaticType::Intersection(members) => {
                argument_nodes(members, visiting).and_then(|mut arguments| {
                    if arguments.is_empty() {
                        return None;
                    }
                    let first = arguments.remove(0);
                    Some(arguments.into_iter().fold(first, |left, right| {
                        named("Intersection", vec![left, right])
                    }))
                })
            }
            StaticType::Union(_) | StaticType::Structural(_) => None,
            StaticType::Boolean => Some(named(&core_std_origin("Boolean"), Vec::new())),
            StaticType::Int => Some(named(&core_std_origin("Int"), Vec::new())),
            StaticType::String => Some(named(&core_std_origin("String"), Vec::new())),
            StaticType::Float => Some(named(&core_std_origin("Float"), Vec::new())),
            StaticType::Symbol => Some(named(&core_std_origin("Symbol"), Vec::new())),
            StaticType::Null => Some(named("null", Vec::new())),
            StaticType::Undefined => Some(named("undefined", Vec::new())),
            StaticType::Literal(literal) => Some(TypeNode {
                span,
                kind: TypeNodeKind::Literal(match literal {
                    StaticLiteral::Int(value) => TypeLiteral::Int(value.clone()),
                    StaticLiteral::String(value) => TypeLiteral::String(StringLiteral {
                        span,
                        value: value.clone(),
                    }),
                    StaticLiteral::Boolean(value) => TypeLiteral::Boolean(*value),
                    StaticLiteral::Float(value) => TypeLiteral::Float(value.clone()),
                }),
            }),
        };
        visiting.remove(&type_id);
        result
    }

    /// Expands standard library union type aliases (`Optional`, `Nullable`,
    /// `Nullish`, `Union`) into their equivalent union type nodes so callable
    /// contract checks compare structural shapes instead of alias names.
    pub(in crate::resolve) fn expand_std_union_type_node(
        &self,
        type_node: &TypeNode,
    ) -> Option<TypeNode> {
        let TypeNodeKind::Named { name, arguments } = &type_node.kind else {
            return None;
        };
        let canonical = self.canonical_type_name(&name.name).unwrap_or(&name.name);
        let export = std_export_name(canonical)?;
        let span = type_node.span;
        let named = |name: &str| TypeNode {
            span,
            kind: TypeNodeKind::Named {
                name: Identifier::new(span, name),
                arguments: Vec::new(),
            },
        };
        match export {
            "Optional" | "Nullable" | "Nullish" => {
                let inner = arguments.first()?.clone();
                let mut members = vec![inner];
                if export != "Optional" {
                    members.push(named("null"));
                }
                if export != "Nullable" {
                    members.push(named("undefined"));
                }
                Some(TypeNode {
                    span,
                    kind: TypeNodeKind::Union(members),
                })
            }
            "Union" if arguments.len() == 2 => Some(TypeNode {
                span,
                kind: TypeNodeKind::Union(vec![arguments[0].clone(), arguments[1].clone()]),
            }),
            _ => None,
        }
    }

    pub(in crate::resolve) fn type_node_satisfies_static_type(
        &self,
        type_node: &TypeNode,
        substitutions: &HashMap<String, TypeNode>,
        expected_id: usize,
        visited: &mut HashSet<String>,
    ) -> bool {
        let type_node = substitute_type_node(type_node, substitutions);
        let type_node = self
            .expand_std_union_type_node(&type_node)
            .unwrap_or(type_node);
        if self.runtime_type_parameters.contains_key(&expected_id) {
            return true;
        }
        if matches!(self.types.get(expected_id), Some(StaticType::Unknown)) {
            return true;
        }
        if self.type_node_shape_key(&type_node, &HashMap::new())
            == self.static_type_shape_key(expected_id)
        {
            return true;
        }
        if let TypeNodeKind::Union(members) = &type_node.kind {
            return members.iter().all(|member| {
                let mut branch = visited.clone();
                self.type_node_satisfies_static_type(
                    member,
                    &HashMap::new(),
                    expected_id,
                    &mut branch,
                )
            });
        }
        if let Some(StaticType::Union(members)) = self.types.get(expected_id).cloned() {
            return members.iter().any(|member| {
                let mut branch = visited.clone();
                self.type_node_satisfies_static_type(
                    &type_node,
                    &HashMap::new(),
                    *member,
                    &mut branch,
                )
            });
        }
        if let Some(StaticType::ReadonlyTuple(expected_elements)) =
            self.types.get(expected_id).cloned()
        {
            let actual_elements = match &type_node.kind {
                TypeNodeKind::Tuple(elements) => Some(elements.as_slice()),
                TypeNodeKind::Readonly(inner) => match &inner.kind {
                    TypeNodeKind::Tuple(elements) => Some(elements.as_slice()),
                    _ => None,
                },
                _ => None,
            };
            if let Some(actual_elements) = actual_elements {
                return actual_elements.len() == expected_elements.len()
                    && actual_elements
                        .iter()
                        .zip(&expected_elements)
                        .all(|(actual, expected)| {
                            self.type_node_satisfies_static_type(
                                actual,
                                &HashMap::new(),
                                *expected,
                                visited,
                            )
                        });
            }
        }
        if let Some(StaticType::GenericEnum {
            name: expected_name,
            arguments: expected_arguments,
        }) = self.types.get(expected_id).cloned()
        {
            let actual_name = self.canonical_type_node_name(&type_node);
            let raw_name = match &type_node.kind {
                TypeNodeKind::Named { name, .. } => Some(name.name.clone()),
                _ => None,
            };
            let actual_arguments = type_node_arguments(&type_node);
            if (raw_name.as_deref() == Some(expected_name.as_str())
                || actual_name.as_deref() == Some(expected_name.as_str()))
                && actual_arguments.len() == expected_arguments.len()
            {
                return actual_arguments.iter().zip(&expected_arguments).all(
                    |(actual, expected)| {
                        self.type_node_satisfies_static_type(
                            actual,
                            &HashMap::new(),
                            *expected,
                            visited,
                        )
                    },
                );
            }
        }
        if let Some(StaticType::GenericInterface {
            name: expected_name,
            arguments: expected_arguments,
        }) = self.types.get(expected_id).cloned()
        {
            let actual_name = self.canonical_type_node_name(&type_node);
            let expanded_actual = self.expand_interface_defaults(&type_node, &HashMap::new());
            let actual_arguments = type_node_arguments(&expanded_actual);
            if actual_name.as_deref() == Some(expected_name.as_str())
                && actual_arguments.len() == expected_arguments.len()
            {
                let parameters = self
                    .interfaces
                    .get(&expected_name)
                    .map(|contract| {
                        contract
                            .type_parameters
                            .iter()
                            .map(|parameter| parameter.name.name.clone())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                let result = actual_arguments
                    .iter()
                    .zip(&expected_arguments)
                    .enumerate()
                    .all(|(index, (actual_argument, expected_argument))| {
                        let variance = parameters.get(index).map_or(
                            TypeParameterVariance::Invariant,
                            |parameter| {
                                self.interface_parameter_variance(&expected_name, parameter)
                            },
                        );
                        let covariant = self.type_node_satisfies_static_type(
                            actual_argument,
                            &HashMap::new(),
                            *expected_argument,
                            visited,
                        );
                        let contravariant = self.static_type_assignable_to_type_node(
                            *expected_argument,
                            actual_argument,
                            &HashMap::new(),
                        );
                        match variance {
                            TypeParameterVariance::Covariant => covariant,
                            TypeParameterVariance::Contravariant => contravariant,
                            TypeParameterVariance::Invariant | TypeParameterVariance::Absent => {
                                covariant && contravariant
                            }
                        }
                    });
                return result;
            }
        }
        if let Some(constraints) = self.expanded_intersection_constraints(&type_node) {
            return constraints.iter().any(|constraint| {
                self.type_node_satisfies_static_type(
                    constraint,
                    &HashMap::new(),
                    expected_id,
                    visited,
                )
            });
        }
        let Some(name) = self.canonical_type_node_name(&type_node) else {
            return false;
        };
        self.named_type_satisfies_static_type(
            &name,
            type_node_arguments(&type_node),
            expected_id,
            visited,
        )
    }

    pub(in crate::resolve) fn type_node_shape_key(
        &self,
        type_node: &TypeNode,
        substitutions: &HashMap<String, String>,
    ) -> String {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                if arguments.is_empty() {
                    if let Some(substituted) = substitutions.get(&name.name) {
                        return substituted.clone();
                    }
                }
                let name = self.canonical_type_name(&name.name).unwrap_or(&name.name);
                if arguments.is_empty() {
                    name.to_owned()
                } else {
                    format!(
                        "{name}<{}>",
                        arguments
                            .iter()
                            .map(|argument| self.type_node_shape_key(argument, substitutions))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let qualified = entity_name_key(name);
                let name = self
                    .canonical_type_name(&qualified)
                    .or_else(|| self.canonical_std_type_name(name))
                    .unwrap_or(&qualified);
                if arguments.is_empty() {
                    name.to_owned()
                } else {
                    format!(
                        "{name}<{}>",
                        arguments
                            .iter()
                            .map(|argument| self.type_node_shape_key(argument, substitutions))
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                }
            }
            TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Optional(inner) => {
                self.type_node_shape_key(inner, substitutions)
            }
            TypeNodeKind::Readonly(inner) => {
                format!(
                    "readonly {}",
                    self.type_node_shape_key(inner, substitutions)
                )
            }
            TypeNodeKind::Array(inner) => {
                format!("Array<{}>", self.type_node_shape_key(inner, substitutions))
            }
            TypeNodeKind::Tuple(elements) => format!(
                "[{}]",
                elements
                    .iter()
                    .map(|element| self.type_node_shape_key(element, substitutions))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            TypeNodeKind::Union(members) => members
                .iter()
                .map(|member| self.type_node_shape_key(member, substitutions))
                .collect::<Vec<_>>()
                .join("|"),
            TypeNodeKind::Intersection(members) => members
                .iter()
                .map(|member| self.type_node_shape_key(member, substitutions))
                .collect::<Vec<_>>()
                .join("&"),
            TypeNodeKind::Literal(literal) => static_literal_from_type_literal(literal)
                .map_or_else(
                    || type_key(type_node),
                    |literal| self.static_type_key(&literal),
                ),
            _ => type_key(type_node),
        }
    }

    pub(in crate::resolve) fn static_type_shape_key(&self, type_id: usize) -> String {
        let Some(static_type) = self.types.get(type_id) else {
            return "?".to_owned();
        };
        match static_type {
            StaticType::Unknown => "unknown".to_owned(),
            StaticType::This(bound) => format!("this:{bound:?}"),
            StaticType::TypeParameter { id, name } => format!("type-parameter:{id}:{name}"),
            StaticType::Never => "never".to_owned(),
            StaticType::Void => "void".to_owned(),
            StaticType::Object => core_std_origin("Object"),
            StaticType::Namespace(path) => format!("typeof {path}"),
            StaticType::Int => core_std_origin("Int"),
            StaticType::String => core_std_origin("String"),
            StaticType::Boolean => core_std_origin("Boolean"),
            StaticType::Float => core_std_origin("Float"),
            StaticType::Symbol => core_std_origin("Symbol"),
            StaticType::Null => "null".to_owned(),
            StaticType::Undefined => "undefined".to_owned(),
            StaticType::Literal(literal) => literal.key(),
            StaticType::Class(name) | StaticType::Interface(name) => name.clone(),
            StaticType::GenericClass { name, arguments }
            | StaticType::GenericInterface { name, arguments } => format!(
                "{name}<{}>",
                arguments
                    .iter()
                    .map(|argument| self.static_type_shape_key(*argument))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Array(element) => {
                format!("Array<{}>", self.static_type_shape_key(*element))
            }
            StaticType::ReadonlyArray(element) => {
                format!("ReadonlyArray<{}>", self.static_type_shape_key(*element))
            }
            StaticType::Tuple(elements) => format!(
                "[{}]",
                elements
                    .iter()
                    .map(|element| self.static_type_shape_key(*element))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::ReadonlyTuple(elements) => format!(
                "readonly [{}]",
                elements
                    .iter()
                    .map(|element| self.static_type_shape_key(*element))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Promise { value, error } => format!(
                "Promise<{},{}>",
                self.static_type_shape_key(*value),
                self.static_type_shape_key(*error)
            ),
            StaticType::Enum(name) => name.clone(),
            StaticType::EnumMember { enum_name, member } => {
                format!("{enum_name}.{member}")
            }
            StaticType::GenericEnum { name, arguments } => format!(
                "{name}<{}>",
                arguments
                    .iter()
                    .map(|argument| self.static_type_shape_key(*argument))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            StaticType::Structural(_) => self.static_type_key(static_type),
            StaticType::Function { .. } | StaticType::Intersection(_) | StaticType::Union(_) => {
                self.static_type_key(static_type)
            }
        }
    }

    pub(in crate::resolve) fn static_type_id_for_type_node(
        &self,
        type_node: &TypeNode,
    ) -> Option<usize> {
        let shapes = [
            self.type_node_shape_key(type_node, &HashMap::new()),
            self.type_node_shape_key(
                &self.expand_interface_defaults(type_node, &HashMap::new()),
                &HashMap::new(),
            ),
        ];
        let found = shapes.iter().find_map(|shape| {
            self.types
                .iter()
                .enumerate()
                .find(|(type_id, _)| self.static_type_shape_key(*type_id) == *shape)
                .map(|(type_id, _)| type_id)
        });
        found
    }

    /// Checks whether a concrete type node is assignable to another type node
    /// without requiring the expected instantiation to be interned as a
    /// static type. The interned form is preferred when available so variance
    /// and interface defaults keep their usual rules; otherwise this walks the
    /// actual type's base/implemented interfaces structurally.
    pub(in crate::resolve) fn type_node_satisfies_type_node(
        &self,
        actual: &TypeNode,
        expected: &TypeNode,
        visited: &mut HashSet<String>,
    ) -> bool {
        let actual = self.expand_interface_defaults(actual, &HashMap::new());
        let expected = self.expand_interface_defaults(expected, &HashMap::new());
        let actual_shape = self.type_node_shape_key(&actual, &HashMap::new());
        let expected_shape = self.type_node_shape_key(&expected, &HashMap::new());
        if actual_shape == expected_shape {
            return true;
        }
        if let Some(expected_id) = self.static_type_id_for_type_node(&expected) {
            return self.type_node_satisfies_static_type(
                &actual,
                &HashMap::new(),
                expected_id,
                visited,
            );
        }
        let Some(name) = self.canonical_type_node_name(&actual) else {
            return false;
        };
        if !visited.insert(format!("node:{actual_shape}")) {
            return false;
        }
        let arguments = type_node_arguments(&actual);
        let canonical = self.canonical_type_name(&name).unwrap_or(&name);
        if let Some(contract) = self.interfaces.get(&name).or_else(|| {
            (canonical != name)
                .then(|| self.interfaces.get(canonical))
                .flatten()
        }) {
            let mut substitutions = contract
                .type_parameters
                .iter()
                .enumerate()
                .filter_map(|(index, parameter)| {
                    arguments
                        .get(index)
                        .cloned()
                        .map(|argument| (parameter.name.name.clone(), argument))
                })
                .collect::<HashMap<_, _>>();
            substitutions.insert("this".to_owned(), actual.clone());
            if contract.base_types.iter().any(|base| {
                let base = substitute_type_node(base, &substitutions);
                self.type_node_satisfies_type_node(&base, &expected, visited)
            }) {
                return true;
            }
        }
        if let Some(info) = self.classes.get(&name).or_else(|| {
            (canonical != name)
                .then(|| self.classes.get(canonical))
                .flatten()
        }) {
            let mut substitutions = info
                .type_parameters
                .iter()
                .enumerate()
                .filter_map(|(index, parameter)| {
                    arguments
                        .get(index)
                        .or(parameter.default.as_ref())
                        .cloned()
                        .map(|argument| (parameter.name.name.clone(), argument))
                })
                .collect::<HashMap<_, _>>();
            substitutions.insert("this".to_owned(), actual.clone());
            if info
                .base_types
                .iter()
                .chain(&info.implemented_interface_types)
                .any(|base| {
                    let base = substitute_type_node(base, &substitutions);
                    self.type_node_satisfies_type_node(&base, &expected, visited)
                })
            {
                return true;
            }
        }
        false
    }
}
