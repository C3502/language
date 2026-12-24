//! Resolver types: indexed access.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn evaluate_mapped_type(
        &mut self,
        mapped: &TypeMapped,
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        let constraint = self.static_type_for_annotation_inner(
            &mapped.constraint,
            substitutions,
            expanding_aliases,
        )?;
        let keys = self.finite_mapped_keys(constraint)?;
        let mut structural = StaticObjectType::default();
        for (key_name, key_type) in keys {
            let mut key_substitutions = substitutions.clone();
            key_substitutions.insert(mapped.type_parameter.name.clone(), key_type);
            let name = match &mapped.name_type {
                Some(name_type) => {
                    let name_type = self.static_type_for_annotation_inner(
                        name_type,
                        &key_substitutions,
                        expanding_aliases,
                    )?;
                    match self.types.get(name_type) {
                        Some(StaticType::Literal(StaticLiteral::String(name))) => name.clone(),
                        _ => return None,
                    }
                }
                None => key_name,
            };
            let type_id = self.static_type_for_annotation_inner(
                &mapped.value_type,
                &key_substitutions,
                expanding_aliases,
            )?;
            structural
                .properties
                .retain(|(existing, _)| existing != &name);
            structural.properties.push((
                name,
                StructuralProperty {
                    type_id,
                    readonly: mapped.readonly == TypeMappedModifier::Add,
                    optional: mapped.optional == TypeMappedModifier::Add,
                },
            ));
        }
        Some(self.intern_structural_object(structural))
    }

    pub(in crate::resolve) fn finite_mapped_keys(
        &mut self,
        constraint: usize,
    ) -> Option<Vec<(String, usize)>> {
        let static_type = self.types.get(constraint).cloned()?;
        let mut keys = Vec::new();
        self.collect_finite_mapped_keys(&static_type, &mut keys)?;
        let mut seen = HashSet::new();
        keys.retain(|(name, _)| seen.insert(name.clone()));
        Some(keys)
    }

    pub(in crate::resolve) fn collect_finite_mapped_keys(
        &mut self,
        constraint: &StaticType,
        keys: &mut Vec<(String, usize)>,
    ) -> Option<()> {
        match constraint {
            StaticType::Never => {}
            StaticType::Literal(StaticLiteral::String(value)) => {
                let type_id =
                    self.intern_type(StaticType::Literal(StaticLiteral::String(value.clone())));
                keys.push((value.clone(), type_id));
            }
            StaticType::Literal(StaticLiteral::Int(value)) => {
                let type_id =
                    self.intern_type(StaticType::Literal(StaticLiteral::Int(value.clone())));
                keys.push((value.clone(), type_id));
            }
            StaticType::Enum(name) => {
                let name = self
                    .canonical_enum_type_name(name)
                    .unwrap_or_else(|| name.clone());
                let mut members = self
                    .enums
                    .get(&name)?
                    .members
                    .iter()
                    .cloned()
                    .collect::<Vec<_>>();
                members.sort();
                for member in members {
                    let type_id = self
                        .intern_type(StaticType::Literal(StaticLiteral::String(member.clone())));
                    keys.push((member, type_id));
                }
            }
            StaticType::Union(members) => {
                for member in members.clone() {
                    let member = self.types.get(member)?.clone();
                    self.collect_finite_mapped_keys(&member, keys)?;
                }
            }
            _ => return None,
        }
        Some(())
    }

    pub(in crate::resolve) fn evaluate_indexed_access_type(
        &mut self,
        object_type: &TypeNode,
        index_type: &TypeNode,
        substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        let span = index_type.span;
        let object_type =
            self.static_type_for_annotation_inner(object_type, substitutions, expanding_aliases)?;
        let index_type =
            self.static_type_for_annotation_inner(index_type, substitutions, expanding_aliases)?;
        self.evaluate_indexed_access_type_ids(object_type, index_type, span)
    }

    pub(in crate::resolve) fn evaluate_indexed_access_type_ids(
        &mut self,
        object_type: usize,
        index_type: usize,
        span: Span,
    ) -> Option<usize> {
        if let Some(StaticType::Union(indexes)) = self.types.get(index_type).cloned() {
            let mut results = Vec::new();
            for index in indexes {
                results.push(self.evaluate_indexed_access_type_ids(object_type, index, span)?);
            }
            return Some(self.intern_union(results));
        }
        if let Some(StaticType::Union(objects)) = self.types.get(object_type).cloned() {
            let mut results = Vec::new();
            for object in objects {
                results.push(self.evaluate_indexed_access_type_ids(object, index_type, span)?);
            }
            return Some(self.intern_union(results));
        }

        let object = self.types.get(object_type).cloned()?;
        let index = self.types.get(index_type).cloned()?;
        match object {
            StaticType::Tuple(elements) => {
                self.evaluate_tuple_indexed_access(&elements, &index, span)
            }
            StaticType::ReadonlyTuple(elements) => {
                self.evaluate_tuple_indexed_access(&elements, &index, span)
            }
            StaticType::Array(element) | StaticType::ReadonlyArray(element) => {
                self.evaluate_array_indexed_access(element, &index, span)
            }
            StaticType::Class(name) => {
                self.evaluate_named_indexed_access(&name, &[], &index, false, span)
            }
            StaticType::GenericClass { name, arguments } => {
                self.evaluate_named_indexed_access(&name, &arguments, &index, false, span)
            }
            StaticType::Interface(name) => {
                self.evaluate_named_indexed_access(&name, &[], &index, true, span)
            }
            StaticType::GenericInterface { name, arguments } => {
                self.evaluate_named_indexed_access(&name, &arguments, &index, true, span)
            }
            StaticType::String => self.evaluate_string_indexed_access(None, &index, span),
            StaticType::Literal(StaticLiteral::String(text)) => {
                let length = text.encode_utf16().count();
                self.evaluate_string_indexed_access(Some(length), &index, span)
            }
            StaticType::Structural(object_index) => {
                self.evaluate_structural_indexed_access(object_index, &index, span)
            }
            StaticType::Never => Some(self.intern_type(StaticType::Never)),
            _ => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-unsupported",
                    format!(
                        "type `{}` does not support indexed access",
                        self.display_static_type(object_type)
                    ),
                );
                None
            }
        }
    }

    pub(in crate::resolve) fn evaluate_structural_indexed_access(
        &mut self,
        object_index: usize,
        index: &StaticType,
        span: Span,
    ) -> Option<usize> {
        if let StaticType::Literal(StaticLiteral::String(name)) = index {
            if let Some(property) = self.structural_property(object_index, name) {
                let mut type_id = property.type_id;
                if property.optional {
                    let undefined = self.intern_type(StaticType::Undefined);
                    type_id = self.intern_union([type_id, undefined]);
                }
                return Some(type_id);
            }
        }
        let key_type = self.intern_type(index.clone());
        if let Some(signature) = self.structural_index_signature(object_index, key_type) {
            return Some(signature.value_type);
        }
        self.report_indexed_access_error(
            span,
            "indexed-access-member-missing",
            format!(
                "type has no member `{}` for indexed access",
                self.display_static_type(key_type)
            ),
        );
        None
    }

    pub(in crate::resolve) fn evaluate_tuple_indexed_access(
        &mut self,
        elements: &[usize],
        index: &StaticType,
        span: Span,
    ) -> Option<usize> {
        match index {
            StaticType::Int => Some(self.intern_union(elements.iter().copied())),
            StaticType::Literal(StaticLiteral::Int(value)) => {
                let Some(index) = literal_number_index(value) else {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-invalid-index",
                        "tuple indexed access requires a finite integer literal index",
                    );
                    return None;
                };
                if index < 0 || index as usize >= elements.len() {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-out-of-bounds",
                        format!(
                            "tuple index {index} is out of bounds; the tuple has {} element(s)",
                            elements.len()
                        ),
                    );
                    return None;
                }
                elements.get(index as usize).copied()
            }
            _ => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-invalid-index",
                    "tuple indexed access only supports an Int or integer literal index",
                );
                None
            }
        }
    }

    pub(in crate::resolve) fn evaluate_string_indexed_access(
        &mut self,
        length: Option<usize>,
        index: &StaticType,
        span: Span,
    ) -> Option<usize> {
        match index {
            StaticType::Int => Some(self.intern_type(StaticType::String)),
            StaticType::Literal(StaticLiteral::Int(value)) => {
                let Some(index) = literal_number_index(value) else {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-invalid-index",
                        "string indexed access requires a finite integer literal index",
                    );
                    return None;
                };
                if index < 0 {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-invalid-index",
                        format!(
                            "string indexed access requires a non-negative integer literal, but received `{index}`"
                        ),
                    );
                    return None;
                }
                if let Some(length) = length {
                    if index >= length as i128 {
                        self.report_indexed_access_error(
                            span,
                            "indexed-access-out-of-bounds",
                            format!(
                                "string index {index} is out of bounds; the string has {length} UTF-16 code unit(s)"
                            ),
                        );
                        return None;
                    }
                }
                Some(self.intern_type(StaticType::String))
            }
            _ => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-invalid-index",
                    "string indexed access only supports a Int index",
                );
                None
            }
        }
    }

    pub(in crate::resolve) fn evaluate_array_indexed_access(
        &mut self,
        element: usize,
        index: &StaticType,
        span: Span,
    ) -> Option<usize> {
        match index {
            StaticType::Int => Some(element),
            StaticType::Literal(StaticLiteral::Int(value)) => {
                let Some(index) = literal_number_index(value) else {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-invalid-index",
                        "array indexed access requires a finite integer literal index",
                    );
                    return None;
                };
                if index < 0 {
                    self.report_indexed_access_error(
                        span,
                        "indexed-access-invalid-index",
                        format!("array index {index} must be non-negative"),
                    );
                    return None;
                }
                Some(element)
            }
            _ => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-invalid-index",
                    "array indexed access only supports an Int or integer literal index",
                );
                None
            }
        }
    }

    pub(in crate::resolve) fn named_index_signature_type(
        &mut self,
        name: &str,
        arguments: &[usize],
        key_type: usize,
        is_interface: bool,
        visited: &mut HashSet<String>,
    ) -> Option<(usize, bool)> {
        let visit_key = format!("signature:{name}<{arguments:?}>");
        if !visited.insert(visit_key) {
            return None;
        }
        let substitutions = self.class_type_substitutions(name, arguments);
        let (signatures, base_types) = if is_interface {
            self.interfaces
                .get(name)
                .map(|contract| {
                    (
                        contract.index_signatures.clone(),
                        contract.base_types.clone(),
                    )
                })
                .unwrap_or_default()
        } else {
            self.classes
                .get(name)
                .map(|info| (info.index_signatures.clone(), info.base_types.clone()))
                .unwrap_or_default()
        };
        let mut fallback = None;
        for signature in signatures {
            let Some(parameter_type) = self.static_type_for_annotation_inner(
                &signature.parameter_type,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if !self.static_types_compatible(parameter_type, key_type) {
                continue;
            }
            let Some(value_type) = self.static_type_for_annotation_inner(
                &signature.type_node,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if self.static_types_compatible(key_type, parameter_type) {
                visited.remove(&format!("signature:{name}<{arguments:?}>"));
                return Some((value_type, signature.readonly));
            }
            fallback.get_or_insert((value_type, signature.readonly));
        }
        if fallback.is_some() {
            visited.remove(&format!("signature:{name}<{arguments:?}>"));
            return fallback;
        }
        for base in base_types {
            let Some(base_type) =
                self.static_type_for_annotation_inner(&base, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            let (base_name, base_arguments, base_is_interface) = match self.types.get(base_type) {
                Some(StaticType::Class(name)) => (name.clone(), Vec::new(), false),
                Some(StaticType::GenericClass { name, arguments }) => {
                    (name.clone(), arguments.clone(), false)
                }
                Some(StaticType::Interface(name)) => (name.clone(), Vec::new(), true),
                Some(StaticType::GenericInterface { name, arguments }) => {
                    (name.clone(), arguments.clone(), true)
                }
                _ => continue,
            };
            if let Some(result) = self.named_index_signature_type(
                &base_name,
                &base_arguments,
                key_type,
                base_is_interface,
                visited,
            ) {
                return Some(result);
            }
        }
        visited.remove(&format!("signature:{name}<{arguments:?}>"));
        None
    }

    pub(in crate::resolve) fn evaluate_named_indexed_access(
        &mut self,
        name: &str,
        arguments: &[usize],
        index: &StaticType,
        is_interface: bool,
        span: Span,
    ) -> Option<usize> {
        let key_type = self.intern_type(index.clone());
        let Some(member) = (match index {
            StaticType::Literal(StaticLiteral::String(member)) => Some(member.as_str()),
            _ => None,
        }) else {
            if let Some((value_type, _)) = self.named_index_signature_type(
                name,
                arguments,
                key_type,
                is_interface,
                &mut HashSet::new(),
            ) {
                return Some(value_type);
            }
            self.report_indexed_access_error(
                span,
                "indexed-access-invalid-index",
                if is_interface {
                    "interface indexed access requires a string literal member name or a matching index signature"
                } else {
                    "class indexed access requires a string literal member name or a matching index signature"
                },
            );
            return None;
        };

        let Some((owner, _, access)) = self.find_member_with_position(name, member, false) else {
            if let Some((value_type, _)) = self.named_index_signature_type(
                name,
                arguments,
                key_type,
                is_interface,
                &mut HashSet::new(),
            ) {
                return Some(value_type);
            }
            self.report_indexed_access_error(
                span,
                "indexed-access-member-missing",
                format!("type `{name}` has no instance member `{member}` for indexed access"),
            );
            return None;
        };
        if !self.indexed_access_member_visible(&owner, member, access, span) {
            return None;
        }

        let substitutions = self.class_type_substitutions(name, arguments);
        match self.class_member_contract(name, member, &mut HashSet::new()) {
            Some(ClassMemberContract::Property(property)) => {
                let mut property_type =
                    self.property_contract_static_type(&property, &substitutions);
                if property.optional {
                    if let Some(type_id) = property_type {
                        let undefined = self.intern_type(StaticType::Undefined);
                        property_type = Some(self.intern_union([type_id, undefined]));
                    }
                }
                property_type
            }
            Some(ClassMemberContract::Method(methods)) => {
                let signatures = methods
                    .iter()
                    .map(|method| {
                        self.static_function_signature_for_contract_with_substitutions(
                            method,
                            &substitutions,
                        )
                    })
                    .collect();
                Some(self.intern_type(StaticType::Function { signatures }))
            }
            None => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-member-missing",
                    format!("type `{name}` has no visible member `{member}`"),
                );
                None
            }
        }
    }

    pub(in crate::resolve) fn indexed_access_member_visible(
        &mut self,
        owner: &str,
        member: &str,
        access: MemberAccess,
        span: Span,
    ) -> bool {
        let current = self.class_context().map(|context| context.name.clone());
        match access {
            MemberAccess::Public => true,
            MemberAccess::Private if current.as_deref() == Some(owner) => true,
            MemberAccess::Private => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-private-member",
                    format!(
                        "private member `{}` is not accessible through indexed access outside class `{owner}`",
                        display_member_name(owner, member)
                    ),
                );
                false
            }
            MemberAccess::Protected
                if current
                    .as_deref()
                    .is_some_and(|current| self.class_derives_from(current, owner)) =>
            {
                true
            }
            MemberAccess::Protected => {
                self.report_indexed_access_error(
                    span,
                    "indexed-access-protected-member",
                    format!(
                        "protected member `{}` is only accessible through indexed access inside class `{owner}` or its subclasses",
                        display_member_name(owner, member)
                    ),
                );
                false
            }
        }
    }

    pub(in crate::resolve) fn report_indexed_access_error(
        &mut self,
        span: Span,
        code: &'static str,
        message: impl Into<String>,
    ) {
        if self
            .reported_indexed_access_errors
            .insert((span.start, span.end, code))
        {
            self.diagnostics
                .push(Diagnostic::error_with_code(span, code, message));
        }
    }

    pub(in crate::resolve) fn static_type_for_type_computation_alias(
        &mut self,
        declaration: &TypeAliasDeclaration,
        block: &TypeComputationBlock,
        arguments: &[usize],
        outer_substitutions: &HashMap<String, usize>,
        expanding_aliases: &mut HashSet<String>,
    ) -> Option<usize> {
        let mut substitutions = outer_substitutions.clone();
        let mut argument_ids = Vec::new();
        for (index, parameter) in declaration.type_parameters.iter().enumerate() {
            let type_id = match arguments.get(index).copied() {
                Some(type_id) => type_id,
                None => {
                    let argument = parameter.default.as_ref()?;
                    self.static_type_for_annotation_inner(
                        argument,
                        &substitutions,
                        expanding_aliases,
                    )?
                }
            };
            if let Some(constraint) = &parameter.constraint {
                let constraint_type = self.static_type_for_annotation_inner(
                    constraint,
                    &substitutions,
                    expanding_aliases,
                )?;
                if !self.static_types_compatible(constraint_type, type_id) {
                    return None;
                }
            }
            substitutions.insert(parameter.name.name.clone(), type_id);
            argument_ids.push(type_id);
        }
        if let Some(bound_node) = &declaration.return_type {
            if argument_ids
                .iter()
                .any(|type_id| self.static_type_contains_unresolved(*type_id))
            {
                return self.static_type_for_annotation_inner(
                    bound_node,
                    &substitutions,
                    expanding_aliases,
                );
            }
        }
        let result = self
            .evaluate_type_computation(declaration, block, substitutions.clone(), expanding_aliases)
            .or_else(|| {
                declaration.return_type.as_ref().and_then(|bound_node| {
                    self.static_type_for_annotation_inner(
                        bound_node,
                        &substitutions,
                        expanding_aliases,
                    )
                })
            })?;
        Some(result)
    }
}
