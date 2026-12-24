//! Namespace, readonly, enum, and assignment validation.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_assignment_target(&mut self, target: &Expression) {
        match &target.kind {
            ExpressionKind::Identifier(identifier) => {
                if let Some(binding) = self.lookup(&identifier.name) {
                    if !binding.kind.is_assignable() && binding.kind != BindingKind::Macro {
                        self.diagnostics.push(Diagnostic::error(
                            identifier.span,
                            format!("cannot assign to `{}`", identifier.name),
                        ));
                    }
                }
            }
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.check_assignment_target(expression);
                        }
                        ArrayElement::Spread(spread) => {
                            self.check_assignment_target(&spread.argument);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Member {
                object, property, ..
            } => {
                if self.check_module_namespace_write(object, property.span) {
                    return;
                }
                self.check_readonly_member_assignment(object, property);
                self.check_std_namespace_assignment(object, property.span);
                self.check_namespace_member_assignment(object, &property.name, property.span);
            }
            ExpressionKind::Index { object, index, .. } => {
                if self.check_module_namespace_write(object, index.span) {
                    return;
                }
                self.check_std_namespace_assignment(object, index.span);
                self.check_readonly_index_signature_assignment(object, index, index.span);
                if let ExpressionKind::StringLiteral(property) = &index.kind {
                    self.check_readonly_member_assignment_by_name(
                        object,
                        &property.value,
                        index.span,
                    );
                    self.check_namespace_member_assignment(object, &property.value, property.span);
                }
            }
            ExpressionKind::Parenthesized(inner) => self.check_assignment_target(inner),
            _ => {}
        }
    }

    pub(in crate::resolve) fn resolve_assignment_target_expression(&mut self, target: &Expression) {
        match &target.kind {
            ExpressionKind::ArrayLiteral(elements) => {
                for element in elements {
                    match element {
                        ArrayElement::Expression(expression) => {
                            self.resolve_assignment_target_expression(expression);
                        }
                        ArrayElement::Spread(spread) => {
                            self.resolve_assignment_target_expression(&spread.argument);
                        }
                        ArrayElement::Hole => {}
                    }
                }
            }
            ExpressionKind::Index {
                object,
                index,
                optional,
            } => {
                self.resolve_expression(object);
                let valid_receiver = self.check_access_receiver(object, *optional);
                if let ExpressionKind::StringLiteral(property) = &index.kind {
                    if valid_receiver && !self.uses_index_operator(object, index) {
                        self.check_member_access(object, &property.value, property.span, true);
                    }
                    if property.value == "prototype" || property.value == "__proto__" {
                        self.diagnostics.push(Diagnostic::error(
                            property.span,
                            format!(
                                "prototype access `{}` is not available at the value level",
                                property.value
                            ),
                        ));
                    }
                }
                self.resolve_expression(index);
                if valid_receiver {
                    self.check_sequence_index(object, index);
                }
            }
            ExpressionKind::Parenthesized(inner) => {
                self.resolve_assignment_target_expression(inner);
            }
            _ => self.resolve_expression(target),
        }
    }

    pub(in crate::resolve) fn check_module_namespace_write(
        &mut self,
        object: &Expression,
        span: Span,
    ) -> bool {
        let Some(module) = self.module_namespace_receiver(object) else {
            return false;
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "readonly-assignment",
            format!(
                "cannot assign to a member of read-only module namespace `{}`",
                module.path.display()
            ),
        ));
        true
    }

    pub(in crate::resolve) fn check_std_namespace_assignment(
        &mut self,
        object: &Expression,
        span: Span,
    ) {
        let Some(namespace) = self.std_namespace_root(object) else {
            return;
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "readonly-assignment",
            format!("cannot assign to a member of standard library namespace `{namespace}`"),
        ));
    }

    pub(in crate::resolve) fn check_namespace_member_assignment(
        &mut self,
        object: &Expression,
        property: &str,
        span: Span,
    ) {
        let Some(namespace) = self.namespace_path_key(object) else {
            return;
        };
        if self.std_namespaces.contains_key(&namespace) {
            return;
        }
        let Some(member) = self
            .namespace_member_entry(&namespace, property)
            .map(|(_, _, member)| member.clone())
        else {
            return;
        };
        let root = namespace.split('.').next().unwrap_or(namespace.as_str());
        if self.readonly_namespace_roots.contains(root) {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "readonly-assignment",
                format!(
                    "cannot assign to read-only module namespace member `{namespace}.{property}`"
                ),
            ));
            return;
        }
        if member.kind == BindingKind::Let {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "readonly-assignment",
            format!(
                "cannot assign to namespace member `{namespace}.{property}` because it is not declared with `let`"
            ),
        ));
    }

    pub(in crate::resolve) fn std_namespace_root(&self, expression: &Expression) -> Option<String> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier)
                if self.namespace_identifier_path(&identifier.name).as_deref()
                    == Some(identifier.name.as_str())
                    && self
                        .std_namespaces
                        .get(&identifier.name)
                        .is_some_and(|namespace| namespace.has_value) =>
            {
                Some(identifier.name.clone())
            }
            ExpressionKind::Member { object, .. }
            | ExpressionKind::Index { object, .. }
            | ExpressionKind::Parenthesized(object) => self.std_namespace_root(object),
            _ => None,
        }
    }

    pub(in crate::resolve) fn check_readonly_member_assignment(
        &mut self,
        object: &Expression,
        property: &Identifier,
    ) {
        self.check_readonly_member_assignment_by_name(object, &property.name, property.span);
    }

    pub(in crate::resolve) fn check_readonly_member_assignment_by_name(
        &mut self,
        object: &Expression,
        property: &str,
        span: Span,
    ) {
        if self.is_tuple_receiver(object) {
            if property == "length" {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "readonly-assignment",
                    "cannot assign to `length` because tuples have a fixed length",
                ));
            }
            return;
        }
        let Some(receiver) = self.known_receiver(object) else {
            return;
        };
        if let Some(type_id) = receiver.single().and_then(|member| member.type_id) {
            if let Some(StaticType::Structural(object_index)) = self.types.get(type_id).cloned() {
                let Some(structural_property) = self.structural_property(object_index, property)
                else {
                    return;
                };
                if !structural_property.readonly {
                    return;
                }
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "readonly-assignment",
                    format!(
                        "cannot assign to readonly mapped property `{property}` outside its initializer"
                    ),
                ));
                return;
            }
        }
        let property_views = self
            .receiver_member_views(&receiver, property)
            .into_iter()
            .filter_map(|view| {
                let ClassMemberContract::Property(property_contract) = &view.contract else {
                    return None;
                };
                Some((view.owner, view.is_static, property_contract.readonly))
            })
            .collect::<Vec<_>>();
        let Some((owner, is_static, _)) = property_views.first().cloned() else {
            return;
        };
        if property_views.iter().any(|(_, _, readonly)| !readonly) {
            return;
        }

        if let Some(context) = self.class_context() {
            if context.readonly_initialization
                && self.scopes[context.outer_scope_count..]
                    .iter()
                    .filter(|scope| scope.is_function_boundary)
                    .count()
                    == usize::from(context.is_constructor)
                && context.name == owner
                && context.is_static == is_static
            {
                let mut receiver = object;
                while let ExpressionKind::Parenthesized(inner) = &receiver.kind {
                    receiver = inner;
                }
                if is_static || matches!(receiver.kind, ExpressionKind::This) {
                    return;
                }
            }
        }

        {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "readonly-assignment",
                format!(
                    "cannot assign to readonly field `{}.{}` outside its initializer or constructor",
                    owner, property
                ),
            ));
        }
    }

    pub(in crate::resolve) fn check_readonly_index_signature_assignment(
        &mut self,
        object: &Expression,
        index: &Expression,
        span: Span,
    ) {
        let Some(object_type) = self.static_type_for_expression(object) else {
            return;
        };
        let Some(key_type) = self.static_type_for_expression(index) else {
            return;
        };
        if !matches!(index.kind, ExpressionKind::StringLiteral(_)) {
            if let Some(StaticType::Literal(StaticLiteral::String(property))) =
                self.types.get(key_type).cloned()
            {
                self.check_readonly_member_assignment_by_name(object, &property, index.span);
            }
        }
        let readonly = match self.types.get(object_type).cloned() {
            Some(StaticType::Class(name)) => self
                .named_index_signature_type(&name, &[], key_type, false, &mut HashSet::new())
                .map(|(_, readonly)| readonly),
            Some(StaticType::GenericClass { name, arguments }) => self
                .named_index_signature_type(&name, &arguments, key_type, false, &mut HashSet::new())
                .map(|(_, readonly)| readonly),
            Some(StaticType::Interface(name)) => self
                .named_index_signature_type(&name, &[], key_type, true, &mut HashSet::new())
                .map(|(_, readonly)| readonly),
            Some(StaticType::GenericInterface { name, arguments }) => self
                .named_index_signature_type(&name, &arguments, key_type, true, &mut HashSet::new())
                .map(|(_, readonly)| readonly),
            Some(StaticType::Structural(object_index)) => {
                let property = if let Some(StaticType::Literal(StaticLiteral::String(name))) =
                    self.types.get(key_type).cloned()
                {
                    self.structural_property(object_index, &name)
                        .map(|property| property.readonly)
                } else {
                    None
                };
                property.or_else(|| {
                    self.structural_index_signature(object_index, key_type)
                        .map(|signature| signature.readonly)
                })
            }
            _ => None,
        };
        if readonly == Some(true) {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "readonly-assignment",
                "cannot assign through a readonly index signature",
            ));
        }
    }

    pub(in crate::resolve) fn check_sequence_index(
        &mut self,
        object: &Expression,
        index: &Expression,
    ) {
        let Some(object_type) = self.present_chain_operand_type(object) else {
            return;
        };
        if let ExpressionKind::StringLiteral(property) = &index.kind {
            if matches!(
                self.types.get(object_type),
                Some(StaticType::Tuple(_) | StaticType::ReadonlyTuple(_))
            ) && (property.value == "length" || tuple_length_changing_mutator(&property.value))
            {
                return;
            }
        }
        let length = match self.types.get(object_type) {
            Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                Some(elements.len())
            }
            Some(StaticType::Array(_) | StaticType::ReadonlyArray(_)) => None,
            Some(StaticType::Literal(StaticLiteral::String(text))) => {
                let length = text.encode_utf16().count();
                if let Some(integer) = sequence_index_literal(index) {
                    match integer {
                        Some(integer) if integer >= 0 && integer < length as i128 => {}
                        Some(integer) => self.report_indexed_access_error(
                            index.span,
                            "indexed-access-out-of-bounds",
                            format!(
                                "string index {integer} is out of bounds; the string has {length} UTF-16 code unit(s)"
                            ),
                        ),
                        None => self.report_indexed_access_error(
                            index.span,
                            "invalid-index-type",
                            "string indices must be finite non-negative integers",
                        ),
                    }
                }
                return;
            }
            _ => return,
        };
        if let Some(integer) = sequence_index_literal(index) {
            self.check_sequence_literal_index(integer, length, index.span);
        } else if let Some(key) = self.static_type_for_expression(index) {
            self.check_sequence_key_type(key, length, index.span);
        }
    }

    pub(in crate::resolve) fn tuple_index_type(
        &mut self,
        elements: &[usize],
        index: &Expression,
    ) -> Option<usize> {
        let selected = self.tuple_index_elements(elements, index)?;
        Some(self.intern_union(selected))
    }

    pub(in crate::resolve) fn tuple_index_storage_type(
        &mut self,
        elements: &[usize],
        index: &Expression,
    ) -> Option<usize> {
        let selected = self.tuple_index_elements(elements, index)?;
        Some(if selected.is_empty() {
            self.intern_type(StaticType::Never)
        } else {
            self.intern_intersection(selected)
        })
    }

    pub(in crate::resolve) fn tuple_index_elements(
        &mut self,
        elements: &[usize],
        index: &Expression,
    ) -> Option<Vec<usize>> {
        let element_at = |integer: i128| elements.get(usize::try_from(integer).ok()?).copied();
        if let Some(literal) = sequence_index_literal(index) {
            return Some(vec![element_at(literal?)?]);
        }
        let key_type = self.static_type_for_expression(index);
        let keys = match key_type.and_then(|key| self.types.get(key)) {
            Some(StaticType::Literal(StaticLiteral::Int(value))) => {
                return Some(vec![element_at(literal_number_index(value)?)?]);
            }
            Some(StaticType::Union(members)) => members.clone(),
            None | Some(StaticType::Int) => {
                return Some(elements.to_vec());
            }
            _ => return None,
        };
        let mut selected = Vec::new();
        for key in keys {
            match self.types.get(key)? {
                StaticType::Int => return Some(elements.to_vec()),
                StaticType::Literal(StaticLiteral::Int(value)) => {
                    selected.push(element_at(literal_number_index(value)?)?)
                }
                _ => return None,
            }
        }
        Some(selected)
    }

    pub(in crate::resolve) fn check_sequence_key_type(
        &mut self,
        key: usize,
        length: Option<usize>,
        span: Span,
    ) {
        match self.types.get(key) {
            Some(StaticType::Int | StaticType::Never) => {}
            Some(StaticType::Literal(StaticLiteral::Int(value))) => {
                self.check_sequence_literal_index(literal_number_index(value), length, span);
            }
            Some(StaticType::Union(members)) => {
                for member in members.clone() {
                    self.check_sequence_key_type(member, length, span);
                }
            }
            _ => self.report_indexed_access_error(
                span,
                "invalid-index-type",
                "array and tuple indices must be numbers",
            ),
        }
    }

    pub(in crate::resolve) fn check_sequence_literal_index(
        &mut self,
        integer: Option<i128>,
        length: Option<usize>,
        span: Span,
    ) {
        if let (Some(integer), Some(length)) = (integer, length) {
            if !(0..length as i128).contains(&integer) {
                self.report_indexed_access_error(
                    span,
                    "tuple-index-out-of-bounds",
                    format!(
                        "tuple index {integer} is out of bounds; the tuple has {length} element(s)"
                    ),
                );
            }
        } else if integer.is_none_or(|integer| integer < 0) {
            self.report_indexed_access_error(
                span,
                "invalid-index-type",
                "array and tuple literal indices must be finite non-negative integers",
            );
        }
    }

    pub(in crate::resolve) fn enum_key_for_expression(
        &self,
        expression: &Expression,
    ) -> Option<String> {
        if let Some(identifier) = direct_identifier(expression) {
            let binding = self.lookup(&identifier.name)?;
            if !matches!(binding.kind, BindingKind::Enum | BindingKind::Import) {
                return None;
            }
            if let Some(canonical) = self
                .lookup_type_binding(&identifier.name)
                .and_then(|binding| binding.canonical)
                .filter(|name| self.enums.contains_key(name))
            {
                return Some(canonical.to_owned());
            }
            return self
                .enums
                .contains_key(&identifier.name)
                .then(|| identifier.name.clone());
        }
        if let Some((namespace, member)) = self.namespace_member_access(expression) {
            if let Some((_, _, value)) = self.namespace_member_entry(&namespace, &member) {
                if let Some(NamespaceValueDeclaration::Enum { canonical }) = &value.declaration {
                    return Some(canonical.clone());
                }
            }
        }
        let key = self.std_object_path(expression)?;
        self.enums.contains_key(&key).then_some(key)
    }

    pub(in crate::resolve) fn canonical_enum_type_name(&self, name: &str) -> Option<String> {
        let canonical = self
            .lookup_type_binding(name)
            .and_then(|binding| binding.canonical)
            .filter(|canonical| self.enums.contains_key(canonical));
        canonical.or_else(|| self.enums.contains_key(name).then(|| name.to_owned()))
    }

    pub(in crate::resolve) fn enum_annotation_type(
        &mut self,
        name: &str,
        nodes: &[TypeNode],
        outer: &HashMap<String, usize>,
        expanding: &mut HashSet<String>,
    ) -> Option<usize> {
        let info = self.enums.get(name)?.clone();
        let mut arguments = Vec::new();
        for node in nodes {
            let Some(id) = self.static_type_for_annotation_inner(node, outer, expanding) else {
                return Some(self.intern_type(StaticType::Enum(name.to_owned())));
            };
            arguments.push(id);
        }
        if info.standard_name == Some("IteratorResult") {
            return Some(self.enum_type_with_arguments(name, arguments));
        }
        let key = format!("enum:{name}");
        if !expanding.insert(key.clone()) {
            return Some(self.enum_type_with_arguments(name, arguments));
        }
        let evaluate = |resolver: &mut Self| {
            let mut bindings = HashMap::new();
            for (index, formal) in info.type_parameters.iter().enumerate() {
                let id = match arguments.get(index) {
                    Some(id) => *id,
                    None => {
                        let id = formal
                            .default
                            .as_ref()
                            .and_then(|node| {
                                resolver
                                    .static_type_for_annotation_inner(node, &bindings, expanding)
                            })
                            .unwrap_or_else(|| resolver.intern_type(StaticType::Unknown));
                        arguments.push(id);
                        id
                    }
                };
                bindings.insert(formal.name.name.clone(), id);
            }
            resolver.enum_type_with_arguments(name, arguments)
        };
        let id = match &info.namespace_block {
            Some(block) => self.with_namespace_block(block, evaluate),
            None => evaluate(self),
        };
        expanding.remove(&key);
        Some(id)
    }

    pub(in crate::resolve) fn enum_type_with_arguments(
        &mut self,
        name: &str,
        mut arguments: Vec<usize>,
    ) -> usize {
        let name = if self
            .enums
            .get(name)
            .is_some_and(|info| info.standard_name == Some("IteratorResult"))
        {
            if arguments.len() == 1 {
                arguments.push(self.intern_type(StaticType::Void));
            }
            if !self.enums.contains_key("IteratorResult") {
                let info = self.enums[name].clone();
                self.enums.insert("IteratorResult".to_owned(), info);
            }
            "IteratorResult"
        } else {
            name
        };
        if arguments.is_empty() {
            self.intern_type(StaticType::Enum(name.to_owned()))
        } else {
            self.intern_type(StaticType::GenericEnum {
                name: name.to_owned(),
                arguments,
            })
        }
    }

    pub(in crate::resolve) fn enum_member_call_type(
        &mut self,
        enum_name: &str,
        member: &str,
        type_arguments: &[TypeNode],
        arguments: &[CallArgument],
    ) -> Option<usize> {
        let info = self.enums.get(enum_name)?.clone();
        if !info.payload_fields.contains_key(member) {
            return None;
        }
        let names = info.type_parameter_names.clone();
        if names.is_empty() {
            return Some(self.intern_type(StaticType::Enum(enum_name.to_owned())));
        }

        let generic_names = names.iter().cloned().collect::<HashSet<_>>();
        let mut substitutions = HashMap::new();
        for (name, argument) in names.iter().zip(type_arguments) {
            if let Some(type_id) = self.static_type_for_annotation(argument) {
                substitutions.insert(name.clone(), type_id);
            }
        }

        if let Some(fields) = info.payload_fields.get(member) {
            for (field, argument) in fields.iter().zip(arguments) {
                let CallArgument::Expression(expression) = argument else {
                    continue;
                };
                let Some(actual) = self.static_type_for_expression(expression) else {
                    continue;
                };
                if self
                    .infer_generic_type_arguments(field, actual, &generic_names, &mut substitutions)
                    .is_err()
                {
                    break;
                }
            }
        }

        for (index, name) in names.iter().enumerate() {
            if index < type_arguments.len() {
                continue;
            }
            if let Some(type_id) = substitutions.get(name).copied() {
                substitutions.insert(name.clone(), self.widen_literal_type(type_id));
            }
        }

        for parameter in &info.type_parameters {
            if substitutions.contains_key(&parameter.name.name) {
                continue;
            }
            let Some(default) = &parameter.default else {
                continue;
            };
            if let Some(type_id) = self.static_type_for_annotation(default) {
                substitutions.insert(parameter.name.name.clone(), type_id);
            }
        }

        let arguments = names
            .iter()
            .map(|name| {
                substitutions
                    .get(name)
                    .copied()
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown))
            })
            .collect();
        Some(self.enum_type_with_arguments(enum_name, arguments))
    }

    pub(in crate::resolve) fn check_tagged_enum_constructor_against_type(
        &mut self,
        expected: usize,
        expression: &Expression,
        span: Span,
        code: &str,
        subject: &str,
    ) -> bool {
        let expected_type = self.types.get(expected).cloned();
        let (expected_name, expected_arguments) = match expected_type {
            Some(StaticType::Enum(name)) => (name, Vec::new()),
            Some(StaticType::GenericEnum { name, arguments }) => (name, arguments),
            _ => return false,
        };
        let ExpressionKind::Call {
            callee,
            arguments,
            trailing_closure: None,
            ..
        } = &expression.kind
        else {
            return false;
        };
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return false;
        };
        let Some(enum_name) = self.enum_key_for_expression(object) else {
            return false;
        };
        if enum_name != expected_name {
            return false;
        }
        let Some(info) = self.enums.get(&enum_name).cloned() else {
            return true;
        };
        let Some(fields) = info.payload_fields.get(&property.name).cloned() else {
            return true;
        };
        let substitutions = info
            .type_parameter_names
            .iter()
            .zip(expected_arguments)
            .map(|(name, argument)| (name.clone(), argument))
            .collect::<HashMap<_, _>>();
        for (field, argument) in fields.iter().zip(arguments) {
            let CallArgument::Expression(actual_expression) = argument else {
                continue;
            };
            let Some(field_type) =
                self.static_type_for_annotation_inner(field, &substitutions, &mut HashSet::new())
            else {
                continue;
            };
            let Some(actual_type) = self.static_type_for_expression(actual_expression) else {
                continue;
            };
            if self.static_types_compatible(field_type, actual_type) {
                continue;
            }
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                code,
                format!(
                    "{subject} expects `{}`, but a payload of enum member `{enum_name}.{}` receives `{}`",
                    self.display_static_type(expected),
                    property.name,
                    self.display_static_type(actual_type)
                ),
            ));
            return true;
        }
        true
    }

    pub(in crate::resolve) fn enum_key_for_entity_name(&self, name: &EntityName) -> Option<String> {
        if let Some(path) = self.qualified_type_path(name).ok()? {
            if self.is_local_namespace_path(&self.namespace_type_root(&name.segments[0].name)?) {
                return self.canonical_enum_type_name(&path);
            }
            if let Some(canonical) = self.canonical_enum_type_name(&path) {
                return Some(canonical);
            }
        }
        let last = name.segments.last()?.name.as_str();
        self.enums.contains_key(last).then(|| last.to_owned())
    }

    pub(in crate::resolve) fn enum_member_type_for_entity_name(
        &self,
        name: &EntityName,
    ) -> Option<(String, String)> {
        let (member, owner_segments) = name.segments.split_last()?;
        if owner_segments.is_empty() {
            return None;
        }
        let owner = EntityName {
            span: name.span,
            segments: owner_segments.to_vec(),
        };
        let enum_name = self.enum_key_for_entity_name(&owner)?;
        self.enums
            .get(&enum_name)?
            .members
            .contains(&member.name)
            .then(|| (enum_name, member.name.clone()))
    }

    pub(in crate::resolve) fn std_object_path(&self, expression: &Expression) -> Option<String> {
        match &expression.kind {
            ExpressionKind::Identifier(identifier) => self
                .std_namespaces
                .get(&identifier.name)
                .filter(|namespace| namespace.has_value)
                .map(|_| identifier.name.clone()),
            ExpressionKind::Member {
                object, property, ..
            } => {
                let base = self.std_object_path(object)?;
                self.std_namespaces
                    .get(&base)
                    .filter(|namespace| namespace.has_value)
                    .map(|_| format!("{base}.{}", property.name))
            }
            ExpressionKind::Parenthesized(inner) => self.std_object_path(inner),
            _ => None,
        }
    }

    pub(in crate::resolve) fn check_enum_member_access(
        &mut self,
        object: &Expression,
        member: &Identifier,
    ) -> bool {
        let Some(enum_name) = self.enum_key_for_expression(object) else {
            return false;
        };
        let Some(info) = self.enums.get(&enum_name) else {
            return true;
        };
        let category = info.category;
        if info.members.contains(&member.name) {
            if category == EnumCategory::Tagged
                && !self.enum_constructor_callees.contains(&member.span)
            {
                self.report_enum_member_value(
                    member.span,
                    &enum_name,
                    &member.name,
                    "tagged enum members construct values only when called",
                );
            }
            return true;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            member.span,
            "unknown-enum-member",
            format!("enum `{enum_name}` has no member `{}`", member.name),
        ));
        true
    }

    pub(in crate::resolve) fn report_enum_member_value(
        &mut self,
        span: Span,
        enum_name: &str,
        member: &str,
        message: &str,
    ) {
        if self
            .reported_expression_errors
            .insert((span.start, span.end, "enum-member-value"))
        {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "enum-member-value",
                format!("`{enum_name}.{member}`: {message}"),
            ));
        }
    }

    pub(in crate::resolve) fn check_enum_payload_arity(
        &mut self,
        callee: &Expression,
        arguments: &[CallArgument],
        trailing_closure: bool,
    ) {
        let ExpressionKind::Member {
            object, property, ..
        } = &callee.kind
        else {
            return;
        };
        let Some(enum_name) = self.enum_key_for_expression(object) else {
            return;
        };
        let Some(info) = self.enums.get(&enum_name).cloned() else {
            return;
        };
        if !info.members.contains(&property.name) {
            return;
        }
        let category = info.category;
        if category != EnumCategory::Tagged {
            self.report_enum_member_value(
                property.span,
                &enum_name,
                &property.name,
                "only tagged enum members are callable constructors",
            );
            return;
        }
        let payload_fields = info
            .payload_fields
            .get(&property.name)
            .cloned()
            .unwrap_or_default();
        let type_parameters = info.type_parameters.clone();
        let type_parameter_names = info.type_parameter_names.clone();
        let Some(expected) = info.payload_arities.get(&property.name).copied() else {
            return;
        };
        if arguments
            .iter()
            .any(|argument| matches!(argument, CallArgument::Spread(_)))
        {
            return;
        }
        let provided = arguments.len() + usize::from(trailing_closure);
        if provided != expected {
            self.diagnostics.push(Diagnostic::error_with_code(
                callee.span,
                "enum-payload-arity",
                format!(
                    "enum member `{enum_name}.{}` expects {expected} payload value(s), but {provided} were provided",
                    property.name
                ),
            ));
        }
        if trailing_closure || payload_fields.len() != arguments.len() {
            return;
        }
        let generic_names = type_parameter_names.into_iter().collect::<HashSet<_>>();
        let mut substitutions = HashMap::new();
        for (index, (argument, field_type)) in arguments.iter().zip(&payload_fields).enumerate() {
            let CallArgument::Expression(expression) = argument else {
                continue;
            };
            let Some(actual_type) = self.static_type_for_expression(expression) else {
                continue;
            };
            if self
                .infer_generic_type_arguments(
                    field_type,
                    actual_type,
                    &generic_names,
                    &mut substitutions,
                )
                .is_err()
            {
                continue;
            }
            if type_node_has_unresolved_parameter(field_type, &type_parameters, &substitutions) {
                continue;
            }
            let Some(expected_type) = self.static_type_for_annotation_inner(
                field_type,
                &substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            if self.static_types_compatible(expected_type, actual_type) {
                continue;
            }
            self.diagnostics.push(Diagnostic::error_with_code(
                expression.span,
                "enum-payload-type",
                format!(
                    "payload {} of enum member `{enum_name}.{}` expects `{}`, but received `{}`",
                    index + 1,
                    property.name,
                    self.display_static_type(expected_type),
                    self.display_static_type(actual_type)
                ),
            ));
        }
    }
}
