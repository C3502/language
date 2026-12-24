//! Resolver types: type nodes.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn static_type_for_annotation(
        &mut self,
        type_node: &TypeNode,
    ) -> Option<usize> {
        self.static_type_for_annotation_inner(type_node, &HashMap::new(), &mut HashSet::new())
    }

    pub(in crate::resolve) fn static_type_for_annotation_inner(
        &mut self,
        type_node: &TypeNode,
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        if let TypeNodeKind::TypeQuery(query) = &type_node.kind {
            let type_id = self.static_type_for_type_query(query)?;
            if !matches!(&query.operand, TypeQueryOperand::Import(_)) {
                return Some(type_id);
            }
            return Some(type_id);
        }
        if let TypeNodeKind::Qualified { name, arguments } = &type_node.kind {
            if let Some((enum_name, member)) = self.enum_member_type_for_entity_name(name) {
                if arguments.is_empty() {
                    return Some(self.intern_type(StaticType::EnumMember { enum_name, member }));
                }
            }
        }
        if let TypeNodeKind::Named { name, arguments } = &type_node.kind {
            if let Some(type_id) = substitutions.get(&name.name) {
                return Some(*type_id);
            }
            if name.name == "this" {
                return self.lexical_receiver();
            }
            if arguments.is_empty() {
                if let Some(type_id) = self.lookup_runtime_type_parameter(&name.name) {
                    return Some(type_id);
                }
            }
            if let Some(type_alias) = self.lookup_type_alias(&name.name) {
                return self.static_type_for_alias_annotation(
                    &type_alias,
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            let binding = self.lookup_type_binding(&name.name);
            let canonical = binding
                .as_ref()
                .and_then(|binding| binding.canonical.clone());
            if binding
                .as_ref()
                .and_then(|binding| binding.canonical.as_deref())
                .and_then(std_export_name)
                == Some("Generator")
            {
                return self.generator_type_from_annotation(
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            if let Some(utility) = binding
                .as_ref()
                .filter(|binding| {
                    binding
                        .canonical
                        .as_deref()
                        .is_some_and(|canonical| self.standard_type_identities.contains(canonical))
                })
                .and_then(|binding| binding.canonical.as_deref())
                .and_then(standard_type_utility_name)
            {
                return self.compute_standard_type_utility_type(
                    utility,
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            if let Some(type_alias) = canonical
                .as_deref()
                .and_then(|canonical| self.lookup_type_alias(canonical))
            {
                return self.static_type_for_alias_annotation(
                    &type_alias,
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            if canonical.as_deref() == Some("Intersection")
                || canonical
                    .as_deref()
                    .and_then(internal_std_type_name)
                    .is_some_and(|name| name == "Intersection")
            {
                let mut members = Vec::new();
                for argument in arguments.iter().take(2) {
                    members.push(self.static_type_for_annotation_inner(
                        argument,
                        substitutions,
                        expanding_aliases,
                    )?);
                }
                while members.len() < 2 {
                    members.push(self.intern_type(StaticType::Unknown));
                }
                let type_id = self.intern_intersection(members);
                self.report_intersection_member_conflicts(type_id, type_node.span);
                return Some(type_id);
            }
        }
        if let TypeNodeKind::Qualified { name, arguments } = &type_node.kind {
            if self.canonical_std_type_name(name) == Some("Generator") {
                return self.generator_type_from_annotation(
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            if let Some(utility) = self
                .canonical_std_type_name(name)
                .and_then(standard_type_utility_name)
            {
                return self.compute_standard_type_utility_type(
                    utility,
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            if let Some((first, rest)) = name.segments.split_first() {
                if let Some(source) = self.import_type_query_source(&first.name) {
                    let module = self.linked_module_for_specifier(&source)?;
                    let path = rest
                        .iter()
                        .map(|segment| segment.name.clone())
                        .collect::<Vec<_>>();
                    return self.module_type_path_static_type(&module, &path);
                }
            }
            if let Some(enum_name) = self.enum_key_for_entity_name(name) {
                return self.enum_annotation_type(
                    &enum_name,
                    arguments,
                    substitutions,
                    expanding_aliases,
                );
            }
            let qualified = self.qualified_type_path(name).ok().flatten();
            if let Some((qualified, binding)) = qualified.as_ref().and_then(|path| {
                self.qualified_types
                    .get(path)
                    .cloned()
                    .map(|binding| (path, binding))
            }) {
                if binding.kind != TypeBindingKind::Namespace {
                    let canonical = binding.canonical.unwrap_or(qualified.clone());
                    let named = TypeNode {
                        span: type_node.span,
                        kind: TypeNodeKind::Named {
                            name: Identifier::new(name.span, canonical),
                            arguments: arguments.clone(),
                        },
                    };
                    return self.static_type_for_annotation_inner(
                        &named,
                        substitutions,
                        expanding_aliases,
                    );
                }
            }
        }

        let static_type = match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                let canonical = self
                    .lookup_type_binding(&name.name)
                    .and_then(|binding| binding.canonical);
                let canonical = canonical.as_deref().unwrap_or(&name.name);
                if let Some(primitive) = std_prelude_instance_type(canonical) {
                    return Some(self.intern_type(primitive));
                }
                let type_name =
                    internal_std_type_name(canonical).unwrap_or_else(|| {
                        match canonical.split_once("::") {
                            Some((CORE_STD_DECLARATION_PATH, name))
                                if matches!(
                                    name,
                                    "Optional" | "Nullable" | "Nullish" | "Union"
                                ) =>
                            {
                                name
                            }
                            _ => canonical,
                        }
                    });
                match type_name {
                    "unknown" => StaticType::Unknown,
                    "never" => StaticType::Never,
                    "void" => StaticType::Void,
                    "null" => StaticType::Null,
                    "undefined" => StaticType::Undefined,
                    "Array" => {
                        let element = arguments
                            .first()
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                        StaticType::Array(element)
                    }
                    "ReadonlyArray" => {
                        let element = arguments
                            .first()
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                        StaticType::ReadonlyArray(element)
                    }
                    "Promise" => {
                        let value = arguments
                            .first()
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                        let error = arguments
                            .get(1)
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Never));
                        StaticType::Promise { value, error }
                    }
                    "Optional" | "Nullable" | "Nullish" => {
                        let inner = arguments
                            .first()
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                        let null = self.intern_type(StaticType::Null);
                        let undefined = self.intern_type(StaticType::Undefined);
                        return Some(match type_name {
                            "Nullable" => self.intern_union([inner, null]),
                            "Nullish" => self.intern_union([inner, null, undefined]),
                            _ => self.intern_union([inner, undefined]),
                        });
                    }
                    "Union" if arguments.len() == 2 => {
                        let left = self.static_type_for_annotation_inner(
                            &arguments[0],
                            substitutions,
                            expanding_aliases,
                        )?;
                        let right = self.static_type_for_annotation_inner(
                            &arguments[1],
                            substitutions,
                            expanding_aliases,
                        )?;
                        return Some(self.intern_union([left, right]));
                    }
                    "Awaitable" => {
                        let value = arguments
                            .first()
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                        let error = arguments
                            .get(1)
                            .and_then(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .unwrap_or_else(|| self.intern_type(StaticType::Never));
                        let promise = self.intern_type(StaticType::Promise { value, error });
                        return Some(self.intern_union([value, promise]));
                    }
                    name if self.enums.contains_key(name) => {
                        let enum_name = self
                            .canonical_enum_type_name(name)
                            .unwrap_or_else(|| name.to_owned());
                        return self.enum_annotation_type(
                            &enum_name,
                            arguments,
                            substitutions,
                            expanding_aliases,
                        );
                    }
                    name if std_operator_protocol(name).is_some() => {
                        let arguments = arguments
                            .iter()
                            .map(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .collect::<Option<Vec<_>>>()?;
                        if arguments.is_empty() {
                            StaticType::Interface(name.to_owned())
                        } else {
                            StaticType::GenericInterface {
                                name: name.to_owned(),
                                arguments,
                            }
                        }
                    }
                    name if self.interfaces.contains_key(name) => {
                        if name == "Intersection" {
                            return None;
                        }
                        let parameters = self
                            .interfaces
                            .get(name)
                            .map(|info| info.type_parameters.clone())
                            .unwrap_or_default();
                        if parameters.is_empty() {
                            StaticType::Interface(name.to_owned())
                        } else {
                            let mut resolved = Vec::new();
                            let mut complete = true;
                            let mut defaults = HashMap::new();
                            for (index, parameter) in parameters.iter().enumerate() {
                                let explicit = arguments.get(index);
                                let argument = explicit.or(parameter.default.as_ref());
                                let Some(argument) = argument else {
                                    complete = false;
                                    break;
                                };
                                let Some(type_id) = self.static_type_for_annotation_inner(
                                    argument,
                                    if explicit.is_some() {
                                        substitutions
                                    } else {
                                        &defaults
                                    },
                                    expanding_aliases,
                                ) else {
                                    complete = false;
                                    break;
                                };
                                defaults.insert(parameter.name.name.clone(), type_id);
                                resolved.push(type_id);
                            }
                            if complete {
                                StaticType::GenericInterface {
                                    name: name.to_owned(),
                                    arguments: resolved,
                                }
                            } else {
                                StaticType::Interface(name.to_owned())
                            }
                        }
                    }
                    name if self.classes.contains_key(name) => {
                        let parameters = self
                            .classes
                            .get(name)
                            .map(|info| info.type_parameters.clone())
                            .unwrap_or_default();
                        if parameters.is_empty() {
                            StaticType::Class(name.to_owned())
                        } else {
                            let mut resolved = Vec::new();
                            let mut complete = true;
                            for (index, parameter) in parameters.iter().enumerate() {
                                let argument = arguments.get(index).or(parameter.default.as_ref());
                                let Some(argument) = argument else {
                                    complete = false;
                                    break;
                                };
                                let Some(type_id) = self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                ) else {
                                    complete = false;
                                    break;
                                };
                                resolved.push(type_id);
                            }
                            if complete {
                                StaticType::GenericClass {
                                    name: name.to_owned(),
                                    arguments: resolved,
                                }
                            } else {
                                StaticType::Class(name.to_owned())
                            }
                        }
                    }
                    "Generator" => {
                        return self.generator_type_from_annotation(
                            arguments,
                            substitutions,
                            expanding_aliases,
                        );
                    }
                    name if standard_type_utility_name(name).is_some() => {
                        let utility = standard_type_utility_name(name)
                            .expect("standard type utility was checked by the match guard");
                        return self.compute_standard_type_utility_type(
                            utility,
                            arguments,
                            substitutions,
                            expanding_aliases,
                        );
                    }
                    name if stdlib::export_by_name(name)
                        .is_some_and(|export| export.enum_members.is_some()) =>
                    {
                        let export = stdlib::export_by_name(name)
                            .expect("standard enum export was checked by the match guard");
                        let members = export
                            .enum_members
                            .expect("standard enum export carries its members");
                        self.enums.entry(name.to_owned()).or_insert_with(|| {
                            EnumInfo::from_std(export.name, members, export.type_parameter_names)
                        });
                        return self.enum_annotation_type(
                            name,
                            arguments,
                            substitutions,
                            expanding_aliases,
                        );
                    }
                    name if stdlib::export_by_name(name)
                        .is_some_and(|export| export.has_type()) =>
                    {
                        let export = stdlib::export_by_name(name)
                            .expect("standard export was checked by the match guard");
                        let resolved = arguments
                            .iter()
                            .map(|argument| {
                                self.static_type_for_annotation_inner(
                                    argument,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .collect::<Option<Vec<_>>>();
                        match (resolved, export.constructible) {
                            (Some(arguments), true) if !arguments.is_empty() => {
                                StaticType::GenericClass {
                                    name: name.to_owned(),
                                    arguments,
                                }
                            }
                            (Some(arguments), false) if !arguments.is_empty() => {
                                StaticType::GenericInterface {
                                    name: name.to_owned(),
                                    arguments,
                                }
                            }
                            (_, true) => StaticType::Class(name.to_owned()),
                            (_, false) => StaticType::Interface(name.to_owned()),
                        }
                    }
                    _ => return None,
                }
            }
            TypeNodeKind::Parenthesized(inner) => {
                return self.static_type_for_annotation_inner(
                    inner,
                    substitutions,
                    expanding_aliases,
                );
            }
            TypeNodeKind::Readonly(inner) => {
                return match &inner.kind {
                    TypeNodeKind::Array(element) => self
                        .static_type_for_annotation_inner(element, substitutions, expanding_aliases)
                        .map(|element| self.intern_type(StaticType::ReadonlyArray(element))),
                    TypeNodeKind::Tuple(elements) if tuple_has_static_length(elements) => {
                        let element_types = elements
                            .iter()
                            .map(|element| {
                                self.static_type_for_annotation_inner(
                                    element,
                                    substitutions,
                                    expanding_aliases,
                                )
                            })
                            .collect::<Option<Vec<_>>>()?;
                        Some(self.intern_type(StaticType::ReadonlyTuple(element_types)))
                    }
                    _ => self.static_type_for_annotation_inner(
                        inner,
                        substitutions,
                        expanding_aliases,
                    ),
                };
            }
            TypeNodeKind::Literal(literal) => {
                return static_literal_from_type_literal(literal)
                    .map(|literal| self.intern_type(literal));
            }
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                return self.evaluate_indexed_access_type(
                    object_type,
                    index_type,
                    substitutions,
                    expanding_aliases,
                );
            }
            TypeNodeKind::Tuple(elements) if tuple_has_static_length(elements) => {
                let element_types = elements
                    .iter()
                    .map(|element| {
                        self.static_type_for_annotation_inner(
                            element,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .collect::<Option<Vec<_>>>()?;
                StaticType::Tuple(element_types)
            }
            TypeNodeKind::Union(members) => {
                let member_types = members
                    .iter()
                    .map(|member| {
                        self.static_type_for_annotation_inner(
                            member,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .collect::<Option<Vec<_>>>()?;
                return Some(self.intern_union(member_types));
            }
            TypeNodeKind::Intersection(members) => {
                let member_types = members
                    .iter()
                    .map(|member| {
                        self.static_type_for_annotation_inner(
                            member,
                            substitutions,
                            expanding_aliases,
                        )
                    })
                    .collect::<Option<Vec<_>>>()?;
                let type_id = self.intern_intersection(member_types);
                self.report_intersection_member_conflicts(type_id, type_node.span);
                return Some(type_id);
            }
            TypeNodeKind::Array(inner) => {
                let element =
                    self.static_type_for_annotation_inner(inner, substitutions, expanding_aliases)?;
                StaticType::Array(element)
            }
            TypeNodeKind::Function(function) => {
                let mut function_substitutions = substitutions.clone();
                let mut parameter_type_ids = Vec::with_capacity(function.type_parameters.len());
                for parameter in &function.type_parameters {
                    let type_id = self.fresh_type_parameter(&parameter.name.name);
                    function_substitutions.insert(parameter.name.name.clone(), type_id);
                    parameter_type_ids.push(type_id);
                }
                let parameters = function
                    .parameters
                    .iter()
                    .map(|parameter| {
                        self.static_type_for_annotation_inner(
                            &parameter.type_node,
                            &function_substitutions,
                            expanding_aliases,
                        )
                        .map(|type_id| StaticFunctionParameter {
                            type_id,
                            optional: parameter.optional,
                            is_rest: parameter.is_rest,
                        })
                        .unwrap_or_else(|| StaticFunctionParameter {
                            type_id: self.intern_type(StaticType::Unknown),
                            optional: parameter.optional,
                            is_rest: parameter.is_rest,
                        })
                    })
                    .collect();
                let return_type = self
                    .static_type_for_annotation_inner(
                        &function.type_node,
                        &function_substitutions,
                        expanding_aliases,
                    )
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
                StaticType::Function {
                    signatures: vec![StaticFunctionSignature {
                        type_parameters: function
                            .type_parameters
                            .iter()
                            .zip(parameter_type_ids)
                            .map(|(parameter, type_id)| StaticTypeParameter {
                                type_id,
                                constraint: parameter.constraint.as_ref().and_then(|constraint| {
                                    self.static_type_for_annotation_inner(
                                        constraint,
                                        &function_substitutions,
                                        expanding_aliases,
                                    )
                                }),
                                default: parameter.default.as_ref().and_then(|default| {
                                    self.static_type_for_annotation_inner(
                                        default,
                                        &function_substitutions,
                                        expanding_aliases,
                                    )
                                }),
                            })
                            .collect(),
                        parameters,
                        return_type,
                        is_construct: function.is_construct,
                        constructor_owner: None,
                    }],
                }
            }
            TypeNodeKind::Object(object) => {
                return self.static_type_for_type_object(object, substitutions, expanding_aliases);
            }
            TypeNodeKind::Mapped(mapped) => {
                return self.evaluate_mapped_type(mapped, substitutions, expanding_aliases);
            }
            _ => return None,
        };
        let id = self.intern_type(static_type);
        if let Some(instances) = &mut self.heritage_instances {
            if matches!(&self.types[id], StaticType::GenericInterface { name, .. }
                if self.interfaces.get(name).is_some_and(|contract| !contract.base_types.is_empty()))
            {
                instances.push(id);
            }
        }
        Some(id)
    }

    pub(in crate::resolve) fn static_type_for_alias_annotation(
        &mut self,
        type_alias: &TypeAliasDeclaration,
        arguments: &[TypeNode],
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        if let Some(block) = type_alias.computation() {
            // Explicit arguments are written at the use site, so they must be
            // resolved in the caller's scope before switching into the alias's
            // namespace block. Otherwise enclosing type parameters (for
            // example a class type parameter) would be hidden.
            let explicit = arguments
                .iter()
                .map(|argument| {
                    self.static_type_for_annotation_inner(
                        argument,
                        substitutions,
                        expanding_aliases,
                    )
                })
                .collect::<Option<Vec<_>>>()?;
            let namespace_block = self
                .namespace_type_alias_blocks
                .get(&type_alias.name.name)
                .cloned();
            return match namespace_block {
                Some(namespace_block) => self.with_namespace_block(&namespace_block, |resolver| {
                    resolver.static_type_for_type_computation_alias(
                        type_alias,
                        block,
                        &explicit,
                        substitutions,
                        expanding_aliases,
                    )
                }),
                None => self.static_type_for_type_computation_alias(
                    type_alias,
                    block,
                    &explicit,
                    substitutions,
                    expanding_aliases,
                ),
            };
        }
        let name = &type_alias.name.name;
        let local = self
            .local_type_aliases
            .iter()
            .rev()
            .find_map(|scope| scope.get(name))
            .filter(|alias| alias.declaration.span == type_alias.span)
            .cloned();
        // Explicit arguments belong to the use site, including nested applications of this alias.
        let explicit = arguments
            .iter()
            .map(|argument| {
                self.static_type_for_annotation_inner(argument, substitutions, expanding_aliases)
            })
            .collect::<Option<Vec<_>>>()?;
        let key = format!("alias:{name}:{}", type_alias.span.start);
        if !expanding_aliases.insert(key.clone()) {
            return None;
        }
        let scopes = local
            .as_ref()
            .map(|alias| alias.scopes.clone())
            .unwrap_or_default();
        let caller_scopes = std::mem::replace(&mut self.local_type_aliases, scopes);
        let block = self
            .namespace_type_alias_blocks
            .get(name)
            .filter(|_| local.is_none())
            .cloned();
        let mut bindings = local
            .map(|alias| alias.substitutions.clone())
            .unwrap_or_default();
        let mut evaluate = |resolver: &mut Self| {
            for (index, parameter) in type_alias.type_parameters.iter().enumerate() {
                let argument = match explicit.get(index) {
                    Some(argument) => *argument,
                    None => resolver.static_type_for_annotation_inner(
                        parameter.default.as_ref()?,
                        &bindings,
                        expanding_aliases,
                    )?,
                };
                bindings.insert(parameter.name.name.clone(), argument);
            }
            let alias_type = type_alias.alias_type()?;
            resolver.static_type_for_annotation_inner(alias_type, &bindings, expanding_aliases)
        };
        let result = match &block {
            Some(block) => self.with_namespace_block(block, evaluate),
            None => evaluate(self),
        };
        self.local_type_aliases = caller_scopes;
        expanding_aliases.remove(&key);
        result
    }

    pub(in crate::resolve) fn static_type_for_type_object(
        &mut self,
        object: &TypeObject,
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        let mut structural = StaticObjectType::default();
        for member in &object.members {
            match &member.kind {
                TypeMemberKind::Property(property) => {
                    let type_id = self.static_type_for_annotation_inner(
                        &property.type_node,
                        substitutions,
                        expanding_aliases,
                    )?;
                    let name = type_member_name_key(&property.name);
                    structural
                        .properties
                        .retain(|(existing, _)| existing != &name);
                    structural.properties.push((
                        name,
                        StructuralProperty {
                            type_id,
                            readonly: property.readonly,
                            optional: property.optional,
                        },
                    ));
                }
                TypeMemberKind::IndexSignature(signature) => {
                    let parameter_type = self.static_type_for_annotation_inner(
                        &signature.parameter_type,
                        substitutions,
                        expanding_aliases,
                    )?;
                    let value_type = self.static_type_for_annotation_inner(
                        &signature.type_node,
                        substitutions,
                        expanding_aliases,
                    )?;
                    structural.index_signatures.push(StructuralIndexSignature {
                        parameter_type,
                        value_type,
                        readonly: signature.readonly,
                    });
                }
                TypeMemberKind::Method(_)
                | TypeMemberKind::Getter(_)
                | TypeMemberKind::Setter(_)
                | TypeMemberKind::CallSignature(_)
                | TypeMemberKind::ConstructSignature(_) => return None,
            }
        }
        Some(self.intern_structural_object(structural))
    }
}
