//! Function, binding, type-node, and namespace lookup.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn value_class_name(&self, name: &str) -> Option<String> {
        let binding = self.lookup(name)?;
        if binding.kind == BindingKind::Class {
            let scope = self.value_binding_scope(name)?;
            let (name, _) = self.quote_lookup_scope(name);
            let canonical = self
                .scope_type_binding(scope, name)
                .and_then(|binding| binding.canonical.as_deref())
                .unwrap_or(name);
            if self.class_definitions.contains(canonical) {
                return Some(canonical.to_owned());
            }
        }
        if !binding.constructible {
            return None;
        }
        let canonical = self
            .lookup_type_binding(name)
            .and_then(|binding| binding.canonical)?;
        let constructible = is_standard_class(&canonical)
            || std_export_for_canonical(&canonical).is_some_and(|export| export.constructible);
        constructible.then_some(canonical)
    }

    pub(in crate::resolve) fn function_signature(
        &mut self,
        type_parameters: &[TypeParameter],
        parameters: &[ParameterContract],
    ) -> FunctionSignature {
        method_signature(type_parameters, parameters, |node, names| {
            let mut normalized = alpha_normalized_type_node(node, names);
            if type_node_type_name(&normalized).is_some_and(|name| {
                !self.is_type_parameter(&name) && self.lookup_type_alias(&name).is_some()
            }) {
                if let Some(expanded) = self
                    .static_type_for_annotation(&normalized)
                    .and_then(|id| self.type_node_for_static_type_argument(id))
                {
                    normalized = expanded;
                }
            }
            // Inferred primitives carry their std origin. Use the short spelling only
            // when it denotes that same type at the declaration.
            bind_signature_type(&mut normalized, &HashSet::new(), &|root, suffix| {
                let short = std_prelude_class_name(&root.name)?;
                (suffix.is_empty()
                    && !self.is_type_parameter(short)
                    && self.canonical_type_name(short) == Some(root.name.as_str()))
                .then(|| short.to_owned())
            });
            normalized
        })
    }

    pub(in crate::resolve) fn declare_function(&mut self, function: &FunctionDeclaration) {
        if function.name.name.is_empty() {
            return;
        }

        let existing_kind = self
            .scopes
            .last()
            .and_then(|scope| scope.values.get(&function.name.name))
            .map(|binding| binding.kind);
        if existing_kind != Some(BindingKind::Function)
            && !self.declare(&function.name, BindingKind::Function, true)
        {
            return;
        }
        let mut contract = self.callable_contract(
            function.span,
            MemberAccess::Public,
            &function.type_parameters,
            &function.parameters,
            function.return_type.as_ref(),
            false,
            function.is_async && !function.is_generator,
            false,
        );
        if !function.type_parameters.is_empty() {
            contract.descriptor_owner = Some(self.function_descriptor_callable(function));
        }
        self.scopes
            .last_mut()
            .expect("scope exists")
            .function_contracts
            .entry(function.name.name.clone())
            .or_default()
            .push(contract);
    }

    pub(in crate::resolve) fn check_function_overload(&mut self, function: &FunctionDeclaration) {
        let name = &function.name.name;
        if self
            .scopes
            .last()
            .and_then(|scope| scope.function_contracts.get(name))
            .is_none_or(|contracts| contracts.len() < 2)
        {
            return;
        }
        let parameters = self.parameter_contracts(&function.parameters);
        let signature = self.function_signature(&function.type_parameters, &parameters);
        let signatures = self
            .scopes
            .last_mut()
            .expect("scope exists")
            .function_overloads
            .entry(name.clone())
            .or_default();
        if signatures.contains(&signature) {
            self.diagnostics.push(Diagnostic::error_with_code(
                function.name.span,
                "duplicate-overload",
                format!("duplicate function overload `{name}` with the same parameter signature"),
            ));
        } else {
            signatures.push(signature);
        }
    }

    pub(in crate::resolve) fn declare_linked_function_import(
        &mut self,
        function: &FunctionDeclaration,
        origin: Option<&str>,
    ) -> bool {
        let existing_kind = self
            .scopes
            .last()
            .and_then(|scope| scope.values.get(&function.name.name))
            .map(|binding| binding.kind);
        let already_declared = matches!(
            existing_kind,
            Some(BindingKind::Import | BindingKind::Function)
        );
        if !already_declared && !self.declare(&function.name, BindingKind::Import, true) {
            return false;
        }
        let mut contract = self.callable_contract(
            function.span,
            MemberAccess::Public,
            &function.type_parameters,
            &function.parameters,
            function.return_type.as_ref(),
            false,
            function.is_async && !function.is_generator,
            false,
        );
        contract.is_std_parse_ast = origin == Some(STD_PARSE_AST_ORIGIN);
        if !function.type_parameters.is_empty() {
            contract.descriptor_owner = origin.map(|origin| DescriptorCallable {
                origin: origin.to_owned(),
                span: function.span,
            });
        }
        self.scopes
            .last_mut()
            .expect("scope exists")
            .function_contracts
            .entry(function.name.name.clone())
            .or_default()
            .push(contract);
        true
    }

    pub(in crate::resolve) fn refresh_function_import_type(&mut self, name: &str) {
        let type_id = self.function_value_static_type(name);
        self.set_binding_type(name, type_id);
    }

    pub(in crate::resolve) fn declare_binding_pattern(
        &mut self,
        pattern: &BindingPattern,
        kind: BindingKind,
        initialized: bool,
    ) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                self.declare(identifier, kind, initialized);
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.declare_binding_pattern(pattern, kind, initialized);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.declare_binding_pattern(&rest.pattern, kind, initialized);
                        }
                    }
                }
            }
        }
    }

    pub(in crate::resolve) fn resolve_binding_pattern_defaults(
        &mut self,
        pattern: &BindingPattern,
    ) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                self.initialize_binding(&identifier.name);
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding {
                            pattern,
                            default_value,
                            ..
                        } => {
                            if let Some(default_value) = default_value {
                                self.resolve_expression(default_value);
                            }
                            self.resolve_binding_pattern_defaults(pattern);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.resolve_binding_pattern_defaults(&rest.pattern);
                        }
                    }
                }
            }
        }
    }

    pub(in crate::resolve) fn initialize_binding(&mut self, name: &str) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(name))
        {
            binding.initialized = true;
        }
    }

    pub(in crate::resolve) fn initialize_binding_if_kind(
        &mut self,
        name: &Identifier,
        kind: BindingKind,
    ) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.values.get_mut(&name.name))
        {
            if binding.kind == kind {
                binding.initialized = true;
            }
        }
    }

    pub(in crate::resolve) fn ensure_declared_initialized(
        &mut self,
        name: &Identifier,
        kind: BindingKind,
    ) {
        if self.current_scope_contains(&name.name) {
            self.initialize_binding(&name.name);
        } else {
            self.declare(name, kind, true);
        }
    }

    pub(in crate::resolve) fn declare_type_parameters(
        &mut self,
        type_parameters: &[TypeParameter],
    ) {
        let scope = self.scopes.last_mut().expect("scope exists");
        for parameter in type_parameters {
            scope.type_parameters.insert(parameter.name.name.clone());
        }
    }

    pub(in crate::resolve) fn is_type_parameter(&self, name: &str) -> bool {
        self.scopes
            .iter()
            .rev()
            .any(|scope| scope.type_parameters.contains(name))
            || self
                .inferred_types
                .iter()
                .rev()
                .any(|scope| scope.contains(name))
    }

    pub(in crate::resolve) fn lookup_type_binding(&self, name: &str) -> Option<TypeBinding> {
        let (spelling, scopes) = self.quote_lookup_scope(name);
        scopes
            .iter()
            .rev()
            .find_map(|scope| self.scope_type_binding(scope, spelling).cloned())
            .or_else(|| self.qualified_types.get(name).cloned())
    }

    pub(in crate::resolve) fn scope_type_binding<'scope>(
        &'scope self,
        scope: &'scope Scope,
        name: &str,
    ) -> Option<&'scope TypeBinding> {
        scope.types.get(name).or_else(|| {
            let block = scope.namespace_block.as_ref()?;
            self.qualified_types
                .get(&join_namespace_path(&block.private_path, name))
                .or_else(|| {
                    self.qualified_types
                        .get(&join_namespace_path(&block.path, name))
                })
        })
    }

    pub(in crate::resolve) fn canonical_std_type_name(
        &self,
        name: &EntityName,
    ) -> Option<&'static str> {
        match name.segments.as_slice() {
            [identifier] => {
                let canonical = self
                    .lookup_type_binding(&identifier.name)
                    .and_then(|binding| binding.canonical)?;
                std_prelude_class_name(&canonical).or_else(|| {
                    stdlib::export_by_name(&canonical)
                        .map(|export| export.name)
                        .or_else(|| {
                            stdlib::LANGUAGE_TYPES
                                .iter()
                                .copied()
                                .find(|name| *name == canonical)
                        })
                })
            }
            [namespace, member] => {
                let namespace = self.std_namespaces.get(&namespace.name)?;
                namespace
                    .exports
                    .iter()
                    .find(|export| export.name == member.name && export.has_type())
                    .map(|export| export.name)
            }
            _ => None,
        }
    }

    pub(in crate::resolve) fn std_value_name(
        &self,
        expression: &Expression,
    ) -> Option<&'static str> {
        let identifier = direct_identifier(expression)?;
        let canonical = self
            .lookup_type_binding(&identifier.name)
            .and_then(|binding| binding.canonical)?;
        stdlib::export_by_name(&canonical)
            .filter(|export| export.has_value())
            .map(|export| export.name)
    }

    pub(in crate::resolve) fn prelude_value_name(
        &mut self,
        expression: &Expression,
    ) -> Option<&'static str> {
        let type_id = self.static_type_for_expression(expression)?;
        let StaticType::Function { signatures } = self.types.get(type_id)? else {
            return None;
        };
        std_prelude_class_name(signatures.first()?.constructor_owner.as_deref()?)
    }

    pub(in crate::resolve) fn lookup_type_name(&self, name: &str) -> bool {
        self.lookup_type_binding(name).is_some()
    }

    pub(in crate::resolve) fn resolve_type_parameters(
        &mut self,
        type_parameters: &[TypeParameter],
    ) {
        self.resolve_type_parameters_with_receiver_defaults(type_parameters, false);
    }

    pub(in crate::resolve) fn resolve_type_parameters_with_receiver_defaults(
        &mut self,
        type_parameters: &[TypeParameter],
        allow_receiver_default: bool,
    ) {
        self.declare_type_parameters(type_parameters);
        for parameter in type_parameters {
            if let Some(constraint) = &parameter.constraint {
                self.resolve_type_node(constraint);
                if let Some(type_id) = self.lookup_runtime_type_parameter(&parameter.name.name) {
                    if let Some(constraint) = self.static_type_for_annotation(constraint) {
                        self.type_parameter_constraints.insert(type_id, constraint);
                    }
                }
            }
            if let Some(default) = &parameter.default {
                if allow_receiver_default
                    && matches!(&default.kind, TypeNodeKind::Named { name, arguments }
                        if name.name == "this" && arguments.is_empty())
                {
                    continue;
                }
                self.resolve_type_node(default);
            }
        }
    }

    pub(in crate::resolve) fn resolve_type_node(&mut self, type_node: &TypeNode) {
        match &type_node.kind {
            TypeNodeKind::Named { name, arguments } => {
                for argument in arguments {
                    self.resolve_type_node(argument);
                }
                self.check_heritage_application(type_node);
                self.check_type_reference(name, arguments);
                if self.expanded_intersection_constraints(type_node).is_some() {
                    if let Some(type_id) = self.static_type_for_annotation(type_node) {
                        self.report_intersection_member_conflicts(type_id, type_node.span);
                    }
                }
            }
            TypeNodeKind::Qualified { name, arguments } => {
                for argument in arguments {
                    self.resolve_type_node(argument);
                }
                self.check_heritage_application(type_node);
                if self.enum_member_type_for_entity_name(name).is_some() {
                    if !arguments.is_empty() {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            name.segments
                                .last()
                                .map_or(type_node.span, |segment| segment.span),
                            "type-argument-count",
                            format!(
                                "type `{}` expects 0 type argument(s), but {} were provided",
                                entity_name_key(name),
                                arguments.len()
                            ),
                        ));
                    }
                    return;
                }
                if name.segments.len() >= 2 {
                    let owner = EntityName {
                        span: name.span,
                        segments: name.segments[..name.segments.len() - 1].to_vec(),
                    };
                    if let Some(enum_name) = self.enum_key_for_entity_name(&owner) {
                        if let Some(member) = name.segments.last() {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                member.span,
                                "unknown-enum-member",
                                format!("enum `{enum_name}` has no member `{}`", member.name),
                            ));
                        }
                        return;
                    }
                }
                let Some(first) = name.segments.first() else {
                    return;
                };
                if let Some(source) = self.import_type_query_source(&first.name) {
                    let Some(module) = self.linked_module_for_specifier(&source) else {
                        return;
                    };
                    let path = name
                        .segments
                        .iter()
                        .skip(1)
                        .map(|segment| segment.name.clone())
                        .collect::<Vec<_>>();
                    if Self::linked_export_at_path(&module, &path).is_none() {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            name.segments
                                .last()
                                .map_or(first.span, |segment| segment.span),
                            "unknown-type",
                            format!(
                                "module query `{}` has no exported member `{}`",
                                first.name,
                                path.join(".")
                            ),
                        ));
                    }
                    return;
                }
                if let Some(namespace) = self.std_namespaces.get(&first.name).cloned() {
                    if name.segments.len() == 2
                        && self.namespace_type_root(&first.name).as_deref()
                            == Some(first.name.as_str())
                    {
                        self.check_std_namespace_type_access(&namespace, &name.segments, arguments);
                        return;
                    }
                }
                let qualified = match self.qualified_type_path(name) {
                    Ok(path) => path,
                    Err((namespace, member)) => {
                        self.report_private_namespace_member(&namespace, &member.name, member.span);
                        return;
                    }
                };
                if let Some((qualified, binding)) = qualified.as_ref().and_then(|path| {
                    self.qualified_types
                        .get(path)
                        .map(|binding| (path, binding))
                }) {
                    if let Some(arity) = binding
                        .arity
                        .filter(|arity| !arity.accepts(arguments.len()))
                    {
                        let expected = if arity.required == arity.total {
                            format!("{}", arity.total)
                        } else {
                            format!("{} to {}", arity.required, arity.total)
                        };
                        self.diagnostics.push(Diagnostic::error_with_code(
                            name.segments
                                .last()
                                .map_or(first.span, |segment| segment.span),
                            "type-argument-count",
                            format!(
                                "type `{}` expects {expected} type argument(s), but {} were provided",
                                display_namespace_path(qualified),
                                arguments.len()
                            ),
                        ));
                    }
                    return;
                }
                let first_binding = self.lookup_type_binding(&first.name);
                let known_namespace = first_binding
                    .as_ref()
                    .is_some_and(|binding| binding.kind == TypeBindingKind::Namespace);
                let known_import = first_binding
                    .as_ref()
                    .is_some_and(|binding| binding.kind == TypeBindingKind::Import);
                let enum_owner = first_binding
                    .as_ref()
                    .is_some_and(|binding| binding.kind == TypeBindingKind::Enum);
                if enum_owner && name.segments.len() == 2 {
                    let member = &name.segments[1];
                    let owner = first_binding
                        .as_ref()
                        .and_then(|binding| binding.canonical.as_deref())
                        .unwrap_or(&first.name);
                    if self
                        .enums
                        .get(owner)
                        .is_some_and(|info| info.members.contains(&member.name))
                    {
                        return;
                    }
                    self.diagnostics.push(Diagnostic::error_with_code(
                        member.span,
                        "unknown-enum-member",
                        format!("enum `{}` has no member `{}`", first.name, member.name),
                    ));
                    return;
                }
                if known_import {
                    return;
                }
                if known_namespace {
                    self.unknown_type(
                        &entity_name_key(name),
                        name.segments.last().map_or(first.span, |s| s.span),
                    );
                } else {
                    self.unknown_type(&first.name, first.span);
                }
            }
            TypeNodeKind::Infer { constraint, .. } => {
                if let Some(constraint) = constraint {
                    self.resolve_type_node(constraint);
                }
            }
            TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) => {}
            TypeNodeKind::TypeQuery(query) => match &query.operand {
                TypeQueryOperand::Import(_) => {}
                TypeQueryOperand::EntityName(name) => {
                    let Some(first) = name.segments.first() else {
                        return;
                    };
                    if self.lookup(&first.name).is_none() {
                        if self.is_type_parameter(&first.name) {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                first.span,
                                "type-parameter-as-value",
                                format!(
                                    "type parameter `{}` cannot be used in a `typeof` type query",
                                    first.name
                                ),
                            ));
                        } else {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                first.span,
                                "unknown-name",
                                format!("cannot find name `{}`", first.name),
                            ));
                        }
                    } else if let Some(identifier) = self.macro_name_in_type_query(name) {
                        self.report_macro_as_value(identifier.span, &identifier.name);
                    } else {
                        self.report_missing_namespace_member_for_type_query(name);
                    }
                }
            },
            TypeNodeKind::Array(inner)
            | TypeNodeKind::Readonly(inner)
            | TypeNodeKind::Optional(inner)
            | TypeNodeKind::Rest(inner)
            | TypeNodeKind::Parenthesized(inner) => self.resolve_type_node(inner),
            TypeNodeKind::IndexedAccess {
                object_type,
                index_type,
            } => {
                self.resolve_type_node(object_type);
                self.resolve_type_node(index_type);
            }
            TypeNodeKind::Tuple(elements) => {
                for element in elements {
                    self.resolve_type_node(element);
                }
            }
            TypeNodeKind::Union(members) => {
                for member in members {
                    self.resolve_type_node(member);
                }
            }
            TypeNodeKind::Intersection(members) => {
                for member in members {
                    self.resolve_type_node(member);
                }
                if let Some(type_id) = self.static_type_for_annotation(type_node) {
                    self.report_intersection_member_conflicts(type_id, type_node.span);
                }
            }
            TypeNodeKind::NamedTupleElement { type_node, .. } => self.resolve_type_node(type_node),
            TypeNodeKind::Function(function) => {
                self.push_scope();
                self.resolve_type_parameters(&function.type_parameters);
                for parameter in &function.parameters {
                    self.resolve_type_node(&parameter.type_node);
                }
                self.resolve_type_node(&function.type_node);
                self.pop_scope();
            }
            TypeNodeKind::Conditional {
                check_type,
                extends_type,
                true_type,
                false_type,
            } => {
                self.resolve_type_node(check_type);
                let inferred = inferred_type_names(extends_type);
                self.resolve_type_node(extends_type);
                self.inferred_types.push(inferred);
                self.resolve_type_node(true_type);
                self.inferred_types.pop();
                self.resolve_type_node(false_type);
            }
            TypeNodeKind::Comparison { left, right, .. } => {
                self.resolve_type_node(left);
                self.resolve_type_node(right);
            }
            TypeNodeKind::Object(object) => {
                for member in &object.members {
                    match &member.kind {
                        TypeMemberKind::Property(property) => {
                            self.resolve_type_node(&property.type_node);
                        }
                        TypeMemberKind::Method(method)
                        | TypeMemberKind::Getter(method)
                        | TypeMemberKind::Setter(method) => {
                            self.push_scope();
                            self.resolve_type_parameters(&method.type_parameters);
                            for parameter in &method.parameters {
                                self.resolve_type_node(&parameter.type_node);
                            }
                            if let Some(return_type) = &method.return_type {
                                self.resolve_type_node(return_type);
                            }
                            self.pop_scope();
                        }
                        TypeMemberKind::CallSignature(signature)
                        | TypeMemberKind::ConstructSignature(signature) => {
                            self.resolve_type_function(signature);
                        }
                        TypeMemberKind::IndexSignature(signature) => {
                            self.resolve_type_node(&signature.parameter_type);
                            self.resolve_type_node(&signature.type_node);
                        }
                    }
                }
            }
            TypeNodeKind::Mapped(mapped) => {
                self.resolve_type_node(&mapped.constraint);
                self.push_scope();
                self.scopes
                    .last_mut()
                    .expect("scope exists")
                    .type_parameters
                    .insert(mapped.type_parameter.name.clone());
                if let Some(name_type) = &mapped.name_type {
                    self.resolve_type_node(name_type);
                }
                self.resolve_type_node(&mapped.value_type);
                self.pop_scope();
            }
            TypeNodeKind::TemplateLiteral(template) => {
                for type_node in &template.types {
                    self.resolve_type_node(type_node);
                }
            }
            TypeNodeKind::Match(match_expression) => {
                self.resolve_type_node(&match_expression.subject);
                for arm in &match_expression.arms {
                    let inferred = inferred_type_names(&arm.pattern);
                    self.resolve_type_node(&arm.pattern);
                    self.inferred_types.push(inferred);
                    if let Some(guard) = &arm.guard {
                        self.resolve_type_node(guard);
                    }
                    match &arm.body {
                        TypeMatchArmBody::Type(type_node) => self.resolve_type_node(type_node),
                        TypeMatchArmBody::Block(block) => {
                            for statement in &block.statements {
                                match statement {
                                    TypeMatchBlockStatement::Yield { type_node, .. }
                                    | TypeMatchBlockStatement::Return { type_node, .. }
                                    | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                        self.resolve_type_node(type_node);
                                    }
                                }
                            }
                        }
                    }
                    self.inferred_types.pop();
                }
                self.check_type_match_exhaustiveness(match_expression);
            }
        }
    }

    pub(in crate::resolve) fn resolve_type_function(&mut self, function: &TypeFunction) {
        self.push_scope();
        self.resolve_type_parameters(&function.type_parameters);
        for parameter in &function.parameters {
            self.resolve_type_node(&parameter.type_node);
        }
        self.resolve_type_node(&function.type_node);
        self.pop_scope();
    }

    pub(in crate::resolve) fn check_type_reference(
        &mut self,
        name: &Identifier,
        arguments: &[TypeNode],
    ) {
        let argument_count = arguments.len();
        if self.is_type_parameter(&name.name)
            || (name.name == "this" && self.lexical_receiver().is_some())
        {
            if argument_count != 0 {
                self.diagnostics.push(Diagnostic::error_with_code(
                    name.span,
                    "type-argument-count",
                    format!(
                        "type parameter `{}` cannot receive type arguments",
                        name.name
                    ),
                ));
            }
            return;
        }

        let Some(binding) = self.lookup_type_binding(&name.name) else {
            self.unknown_type(&name.name, name.span);
            return;
        };
        if let Some(arity) = binding.arity.filter(|arity| !arity.accepts(argument_count)) {
            let expected = if arity.required == arity.total {
                format!("{}", arity.total)
            } else {
                format!("{} to {}", arity.required, arity.total)
            };
            self.diagnostics.push(Diagnostic::error_with_code(
                name.span,
                "type-argument-count",
                format!(
                    "type `{}` expects {} type argument(s), but {} were provided",
                    name.name, expected, argument_count
                ),
            ));
        }
        if let Some(parameters) = self.lookup_generic_type_parameters(&name.name) {
            self.check_type_argument_constraints(&name.name, &parameters, arguments);
        } else if let Some(contract) = self.standard_type_contract_for_binding(&name.name) {
            let parameters = standard_contract_type_parameters(contract);
            self.check_type_argument_constraints(&name.name, &parameters, arguments);
        }
    }

    pub(in crate::resolve) fn check_type_argument_constraints(
        &mut self,
        type_name: &str,
        parameters: &[TypeParameter],
        arguments: &[TypeNode],
    ) {
        for (parameter, argument) in parameters.iter().zip(arguments) {
            let Some(constraint) = &parameter.constraint else {
                continue;
            };
            let Some(constraint_type) = self.static_type_for_annotation(constraint) else {
                continue;
            };
            let Some(argument_type) = self.static_type_for_annotation(argument) else {
                continue;
            };
            if self.static_types_compatible(constraint_type, argument_type) {
                continue;
            }
            self.diagnostics.push(Diagnostic::error_with_code(
                argument.span,
                "type-argument-constraint",
                format!(
                    "type argument `{}` does not satisfy constraint `{}` for type parameter `{}` of `{type_name}`",
                    self.display_static_type(argument_type),
                    self.display_static_type(constraint_type),
                    parameter.name.name
                ),
            ));
        }
    }

    pub(in crate::resolve) fn check_std_namespace_type_access(
        &mut self,
        namespace: &StdNamespaceImport,
        segments: &[Identifier],
        arguments: &[TypeNode],
    ) {
        let Some(first) = segments.first() else {
            return;
        };
        let qualified = segments
            .iter()
            .map(|segment| segment.name.as_str())
            .collect::<Vec<_>>()
            .join(".");
        if segments.len() != 2 {
            self.unknown_type(
                &qualified,
                segments.last().map_or(first.span, |segment| segment.span),
            );
            return;
        }

        let member = &segments[1];
        let Some(export) = namespace
            .exports
            .iter()
            .find(|export| export.name == member.name)
        else {
            self.diagnostics.push(Diagnostic::error_with_code(
                member.span,
                "unknown-std-export",
                format!(
                    "standard module `{}` does not export `{}`",
                    namespace.specifier, member.name
                ),
            ));
            return;
        };
        if !export.has_type() {
            self.diagnostics.push(Diagnostic::error_with_code(
                member.span,
                "std-value-only-type-access",
                format!(
                    "`{}` is a value-only export of `{}` and cannot be used as a type",
                    member.name, namespace.specifier
                ),
            ));
            return;
        }

        let arity = export
            .type_arguments
            .map(|(required, total)| TypeArity { required, total })
            .unwrap_or(TypeArity {
                required: 0,
                total: 0,
            });
        if arity.accepts(arguments.len()) {
            if let Some(contract) =
                stdlib::type_contract_for_export(&namespace.specifier, export.name)
            {
                let parameters = standard_contract_type_parameters(contract);
                self.check_type_argument_constraints(&qualified, &parameters, arguments);
            }
            return;
        }
        let expected = if arity.required == arity.total {
            format!("{}", arity.total)
        } else {
            format!("{} to {}", arity.required, arity.total)
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            member.span,
            "type-argument-count",
            format!(
                "type `{qualified}` expects {expected} type argument(s), but {} were provided",
                arguments.len()
            ),
        ));
    }

    pub(in crate::resolve) fn unknown_type(&mut self, name: &str, span: Span) {
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "unknown-type",
            format!("cannot find type name `{name}`"),
        ));
    }

    pub(in crate::resolve) fn namespace_type_root(&self, name: &str) -> Option<String> {
        let (name, scopes) = self.quote_lookup_scope(name);
        for scope in scopes.iter().rev() {
            if scope.type_parameters.contains(name) {
                return None;
            }
            if let Some(path) = scope.namespace_roots.get(name) {
                return Some(path.clone());
            }
            if let Some(binding) = scope.types.get(name) {
                let has_qualified_members = self.qualified_types.keys().any(|key| {
                    key.len() > name.len()
                        && key.starts_with(name)
                        && key.as_bytes().get(name.len()) == Some(&b'.')
                });
                return if matches!(
                    binding.kind,
                    TypeBindingKind::Namespace | TypeBindingKind::Import
                ) || binding
                    .canonical
                    .as_deref()
                    .is_some_and(|path| path.contains("::"))
                    || has_qualified_members
                {
                    Some(name.to_owned())
                } else {
                    None
                };
            }
            if let Some(block) = &scope.namespace_block {
                let path = self.namespace_type_member_path(&block.path, name);
                if self.qualified_types.contains_key(&path) {
                    return Some(path);
                }
            }
        }
        None
    }

    pub(in crate::resolve) fn qualified_type_path<'ast>(
        &self,
        name: &'ast EntityName,
    ) -> Result<Option<String>, (String, &'ast Identifier)> {
        let Some((first, rest)) = name.segments.split_first() else {
            return Ok(None);
        };
        let Some(mut path) = self.namespace_type_root(&first.name) else {
            return Ok(self.value_namespace_type_path(first, rest));
        };
        for segment in rest {
            if let Some(canonical) = self
                .qualified_types
                .get(&path)
                .and_then(|binding| binding.canonical.as_ref())
                .filter(|canonical| self.is_local_namespace_path(canonical))
            {
                path = canonical.clone();
            }
            let member = self.namespace_type_member_path(&path, &segment.name);
            if !self.qualified_types.contains_key(&member)
                && self
                    .namespace_private_paths
                    .get(&path)
                    .is_some_and(|paths| {
                        paths.iter().any(|private| {
                            self.qualified_types
                                .contains_key(&join_namespace_path(private, &segment.name))
                        })
                    })
            {
                return Err((path, segment));
            }
            path = member;
        }
        Ok(Some(path))
    }

    fn value_namespace_type_path(&self, first: &Identifier, rest: &[Identifier]) -> Option<String> {
        if rest.is_empty() {
            return None;
        }
        let binding = self.lookup(&first.name)?;
        if binding.kind != BindingKind::Namespace {
            return None;
        }
        let mut path = first.name.clone();
        for segment in rest {
            path = self.namespace_type_member_path(&path, &segment.name);
            if !self.qualified_types.contains_key(&path) {
                return None;
            }
        }
        Some(path)
    }

    pub(in crate::resolve) fn namespace_identifier_path(&self, name: &str) -> Option<String> {
        let (name, scopes) = self.quote_lookup_scope(name);
        for scope in scopes.iter().rev() {
            if let Some(path) = scope.namespace_roots.get(name) {
                return Some(path.clone());
            }
            if let Some(binding) = scope.values.get(name) {
                if let Some(StaticType::Namespace(path)) =
                    binding.type_id.and_then(|type_id| self.types.get(type_id))
                {
                    return Some(path.clone());
                }
                let namespace_import = binding.kind == BindingKind::Import
                    && (self.std_namespaces.contains_key(name)
                        || self.namespace_members.contains_key(name)
                        || scope
                            .types
                            .get(name)
                            .is_some_and(|ty| ty.kind == TypeBindingKind::Namespace));
                return (namespace_import || binding.kind == BindingKind::Namespace)
                    .then(|| name.to_owned());
            }
            if self.type_only_namespaces.contains(name)
                && scope
                    .types
                    .get(name)
                    .is_some_and(|ty| ty.kind == TypeBindingKind::Namespace)
            {
                return Some(name.to_owned());
            }
            if let Some((path, name, member)) = self.scope_namespace_member(scope, name) {
                return member.namespace.then(|| join_namespace_path(path, name));
            }
        }
        None
    }

    pub(in crate::resolve) fn scope_namespace_member<'scope>(
        &'scope self,
        scope: &'scope Scope,
        name: &'scope str,
    ) -> Option<(&'scope str, &'scope str, &'scope QualifiedValue)> {
        let block = scope.namespace_block.as_ref()?;
        self.namespace_member_at(&block.private_path, name)
            .or_else(|| self.namespace_member_at(&block.path, name))
    }

    pub(in crate::resolve) fn value_binding_scope(&self, name: &str) -> Option<&Scope> {
        let (name, scopes) = self.quote_lookup_scope(name);
        scopes.iter().rev().find(|scope| {
            scope.values.contains_key(name) || self.scope_namespace_member(scope, name).is_some()
        })
    }

    pub(in crate::resolve) fn lookup(&self, name: &str) -> Option<Binding> {
        let mut binding = self.declared_binding(name)?;
        if !self.nullish_refinements.is_empty() {
            let (name, _) = self.quote_lookup_scope(name);
            if let Some(narrowed) = self
                .nullish_refinements
                .get(&(binding.scope_id, name.to_owned()))
            {
                binding.type_id = Some(*narrowed);
            }
        }
        Some(binding)
    }

    pub(in crate::resolve) fn declared_binding(&self, name: &str) -> Option<Binding> {
        let scope = self.value_binding_scope(name)?;
        let (name, _) = self.quote_lookup_scope(name);
        scope.values.get(name).copied().or_else(|| {
            let (_, _, member) = self.scope_namespace_member(scope, name)?;
            Some(Binding {
                kind: member.kind,
                span: member.span,
                initialized: true,
                scope_id: scope.id,
                type_id: member.type_id,
                constructible: member.constructible,
            })
        })
    }

    pub(in crate::resolve) fn check_binding_initialized(
        &mut self,
        identifier: &Identifier,
        binding: Binding,
    ) {
        if binding.initialized || self.binding_access_is_deferred(binding.scope_id) {
            return;
        }
        self.diagnostics.push(Diagnostic::error(
            identifier.span,
            format!(
                "cannot access `{}` before its declaration (temporal dead zone)",
                identifier.name
            ),
        ));
    }

    pub(in crate::resolve) fn binding_access_is_deferred(&self, binding_scope_id: usize) -> bool {
        let mut passed_binding_scope = false;
        for scope in &self.scopes {
            if scope.id == binding_scope_id {
                passed_binding_scope = true;
                continue;
            }
            if passed_binding_scope && scope.is_function_boundary {
                return true;
            }
        }
        false
    }

    pub(in crate::resolve) fn resolve_identifier(&mut self, identifier: &Identifier) {
        if let Some(binding) = self.lookup(&identifier.name) {
            if binding.kind == BindingKind::Macro {
                self.report_macro_as_value(identifier.span, &identifier.name);
            } else {
                self.check_binding_initialized(identifier, binding);
            }
        } else if self.type_only_import_names.contains(&identifier.name) {
            self.diagnostics.push(Diagnostic::error_with_code(
                identifier.span,
                "type-only-import-value",
                format!(
                    "`{}` is a type-only import and cannot be used as a value",
                    identifier.name
                ),
            ));
        } else if self.is_type_parameter(&identifier.name) {
            self.diagnostics.push(Diagnostic::error(
                identifier.span,
                format!(
                    "type parameter `{}` cannot be used as a value",
                    identifier.name
                ),
            ));
        } else if self.conditional_function_unavailable(&identifier.name) {
            self.report_conditional_function_unavailable(identifier.span, &identifier.name);
        } else {
            self.diagnostics.push(Diagnostic::error(
                identifier.span,
                format!("cannot find name `{}`", identifier.name),
            ));
        }
    }

    pub(in crate::resolve) fn resolve_direct_callee(
        &mut self,
        callee: &Expression,
        is_new: bool,
    ) -> bool {
        let Some(identifier) = direct_identifier(callee) else {
            return false;
        };

        if let Some(binding) = self.lookup(&identifier.name) {
            if binding.kind == BindingKind::Macro {
                self.report_macro_as_value(identifier.span, &identifier.name);
                return true;
            }
            self.check_binding_initialized(identifier, binding);
            let has_construct_signature = is_new
                && binding
                    .type_id
                    .is_some_and(|type_id| self.has_construct_signature(type_id));
            if is_new
                && binding.kind != BindingKind::Class
                && !binding.constructible
                && !has_construct_signature
                && binding.kind == BindingKind::Function
            {
                self.diagnostics.push(Diagnostic::error(
                    identifier.span,
                    format!(
                        "cannot construct ordinary function `{}`; ordinary functions are not constructors",
                        identifier.name
                    ),
                ));
            } else if is_new
                && binding.kind != BindingKind::Class
                && !binding.constructible
                && !has_construct_signature
            {
                self.diagnostics.push(Diagnostic::error_with_code(
                    identifier.span,
                    "not-constructible",
                    format!(
                        "value `{}` does not have a construct signature",
                        identifier.name
                    ),
                ));
            }
            if binding.kind == BindingKind::Class {
                let class_name = self
                    .value_class_name(&identifier.name)
                    .unwrap_or_else(|| identifier.name.clone());
                self.check_constructor_access(&class_name, false, identifier.span);
            } else if let Some(owner) = self.binding_constructor_owner(binding) {
                self.check_constructor_access(&owner, false, identifier.span);
            }
            return true;
        }

        if self.is_type_parameter(&identifier.name) {
            let use_site = if is_new {
                "as a constructor"
            } else {
                "as a value"
            };
            self.diagnostics.push(Diagnostic::error(
                identifier.span,
                format!(
                    "type parameter `{}` cannot be used {}",
                    identifier.name, use_site
                ),
            ));
            return true;
        }

        if self.conditional_function_unavailable(&identifier.name) {
            self.report_conditional_function_unavailable(identifier.span, &identifier.name);
            return true;
        }

        false
    }
}
