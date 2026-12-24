//! Declaration registration and symbol binding.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn predeclare_variable(&mut self, variable: &VariableStatement) {
        let kind = match variable.kind {
            VariableKind::Let => BindingKind::Let,
            VariableKind::Const => BindingKind::Const,
        };
        for declaration in &variable.declarations {
            self.declare_binding_pattern(&declaration.pattern, kind, false);
            if let Some(identifier) = declaration.pattern.as_identifier() {
                let type_id = match (&declaration.type_node, &declaration.initializer) {
                    (Some(annotation), _) => self.static_type_for_annotation(annotation),
                    (None, Some(value)) => {
                        self.static_literal_type_for_expression(value).map(|id| {
                            if kind == BindingKind::Let {
                                self.widen_literal_type(id)
                            } else {
                                id
                            }
                        })
                    }
                    _ => None,
                };
                self.set_binding_type(&identifier.name, type_id);
            }
        }
    }

    pub(in crate::resolve) fn ensure_binding_pattern_declared(
        &mut self,
        pattern: &BindingPattern,
        kind: BindingKind,
    ) {
        match pattern {
            BindingPattern::Identifier(identifier) => {
                if !self.current_scope_contains(&identifier.name) {
                    self.declare(identifier, kind, false);
                }
            }
            BindingPattern::Array(array) => {
                for element in &array.elements {
                    match element {
                        ArrayBindingElement::Binding { pattern, .. } => {
                            self.ensure_binding_pattern_declared(pattern, kind);
                        }
                        ArrayBindingElement::Hole(_) => {}
                        ArrayBindingElement::Rest(rest) => {
                            self.ensure_binding_pattern_declared(&rest.pattern, kind);
                        }
                    }
                }
            }
        }
    }

    pub(in crate::resolve) fn declare(
        &mut self,
        name: &Identifier,
        kind: BindingKind,
        initialized: bool,
    ) -> bool {
        let existing = self
            .scopes
            .last()
            .and_then(|scope| scope.values.get(&name.name))
            .copied();

        if let Some(existing) = existing {
            if value_declarations_merge(existing.kind, kind) {
                let binding = self
                    .scopes
                    .last_mut()
                    .and_then(|scope| scope.values.get_mut(&name.name))
                    .expect("existing binding");
                match (existing.kind, kind) {
                    (BindingKind::Class, _) => {}
                    (_, BindingKind::Class) => {
                        binding.kind = BindingKind::Class;
                        binding.initialized = initialized;
                    }
                    _ => {
                        binding.initialized |= initialized;
                    }
                }
                return true;
            }
            self.diagnostics.push(Diagnostic::error(
                name.span,
                format!("duplicate binding `{}`", name.name),
            ));
            return false;
        }

        let scope = self.scopes.last_mut().expect("scope exists");
        let scope_id = scope.id;
        scope.values.insert(
            name.name.clone(),
            Binding {
                kind,
                span: name.span,
                initialized,
                scope_id,
                type_id: None,
                constructible: false,
            },
        );
        true
    }

    pub(in crate::resolve) fn declare_type_name(
        &mut self,
        name: &Identifier,
        kind: TypeBindingKind,
        arity: Option<TypeArity>,
    ) -> bool {
        let scope = self.scopes.last_mut().expect("scope exists");
        if let Some(existing) = scope.types.get(&name.name).cloned() {
            if type_declarations_merge(existing.kind, kind) {
                if kind == TypeBindingKind::Class || existing.kind != TypeBindingKind::Class {
                    let binding = scope
                        .types
                        .get_mut(&name.name)
                        .expect("type binding exists");
                    if kind == TypeBindingKind::Class || kind == TypeBindingKind::Interface {
                        binding.kind = kind;
                    }
                    if binding.arity.is_some() && arity.is_some() && binding.arity != arity {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            name.span,
                            "type-parameter-mismatch",
                            format!(
                                "declaration `{}` merges different generic parameter lists",
                                name.name
                            ),
                        ));
                    }
                    if binding.arity.is_none() {
                        binding.arity = arity;
                    }
                }
                return true;
            }
            self.diagnostics.push(Diagnostic::error(
                name.span,
                format!(
                    "duplicate type declaration `{}`; first declared at byte {}",
                    name.name, existing.span.start
                ),
            ));
            return false;
        }
        scope.types.insert(
            name.name.clone(),
            TypeBinding {
                span: name.span,
                kind,
                arity,
                canonical: None,
            },
        );
        true
    }

    pub(in crate::resolve) fn set_type_binding_canonical(
        &mut self,
        name: &str,
        canonical: Option<String>,
    ) {
        if let Some(binding) = self
            .scopes
            .last_mut()
            .and_then(|scope| scope.types.get_mut(name))
        {
            binding.canonical = canonical;
        }
    }

    pub(in crate::resolve) fn record_type_alias(&mut self, type_alias: &TypeAliasDeclaration) {
        let scope = self.scopes.last_mut().expect("scope exists");
        scope
            .type_aliases
            .entry(type_alias.name.name.clone())
            .or_insert_with(|| type_alias.clone());
    }

    pub(in crate::resolve) fn lookup_type_alias(&self, name: &str) -> Option<TypeAliasDeclaration> {
        let (name, scopes) = self.quote_lookup_scope(name);
        if scopes.len() != self.scopes.len() {
            return scopes
                .iter()
                .rev()
                .find_map(|scope| scope.type_aliases.get(name).cloned());
        }
        self.local_type_aliases
            .iter()
            .rev()
            .find_map(|aliases| aliases.get(name).map(|alias| alias.declaration.clone()))
            .or_else(|| {
                let (scope, binding) = scopes.iter().rev().find_map(|scope| {
                    self.scope_type_binding(scope, name)
                        .map(|binding| (scope, binding))
                })?;
                binding
                    .canonical
                    .as_deref()
                    .filter(|canonical| self.namespace_type_alias_blocks.contains_key(*canonical))
                    .and_then(|canonical| self.qualified_type_aliases.get(canonical).cloned())
                    .or_else(|| scope.type_aliases.get(name).cloned())
            })
            .or_else(|| self.qualified_type_aliases.get(name).cloned())
    }

    pub(in crate::resolve) fn import_type_query_source(&self, name: &str) -> Option<String> {
        let alias = self.lookup_type_alias(name)?;
        let alias_type = alias.alias_type()?;
        let TypeNodeKind::TypeQuery(query) = &alias_type.kind else {
            return None;
        };
        let TypeQueryOperand::Import(source) = &query.operand else {
            return None;
        };
        Some(source.value.clone())
    }

    pub(in crate::resolve) fn record_generic_type_parameters(
        &mut self,
        name: &str,
        parameters: &[TypeParameter],
    ) {
        if parameters.is_empty() {
            return;
        }
        let scope = self.scopes.last_mut().expect("scope exists");
        scope
            .generic_type_parameters
            .entry(name.to_owned())
            .or_insert_with(|| parameters.to_vec());
    }

    pub(in crate::resolve) fn lookup_generic_type_parameters(
        &self,
        name: &str,
    ) -> Option<Vec<TypeParameter>> {
        let (name, scopes) = self.quote_lookup_scope(name);
        scopes
            .iter()
            .rev()
            .find_map(|scope| scope.generic_type_parameters.get(name).cloned())
    }

    pub(in crate::resolve) fn standard_type_contract_for_binding(
        &self,
        name: &str,
    ) -> Option<stdlib::StdTypeContract> {
        let binding = self.lookup_type_binding(name)?;
        let canonical = binding.canonical.as_deref()?;
        stdlib::type_contract(canonical).or_else(|| {
            std_export_for_canonical(canonical)
                .and_then(|export| stdlib::type_contract(export.name))
        })
    }

    pub(in crate::resolve) fn same_std_nominal_identity(&self, left: &str, right: &str) -> bool {
        self.std_nominal_export(left)
            .zip(self.std_nominal_export(right))
            .is_some_and(|(left, right)| left.identity == right.identity)
    }

    pub(in crate::resolve) fn std_nominal_export(&self, name: &str) -> Option<stdlib::StdExport> {
        if let Some(export) = std_export_for_canonical(name) {
            return Some(export);
        }
        if let Some(export) = self
            .lookup_type_binding(name)
            .and_then(|binding| binding.canonical)
            .as_deref()
            .and_then(std_export_for_canonical)
        {
            return Some(export);
        }
        if self
            .enums
            .get(name)
            .is_some_and(|info| info.standard_name.is_some())
            || self.standard_type_identities.contains(name)
            || (self.lookup_type_binding(name).is_none()
                && self.classes.contains_key(&core_std_origin(name)))
        {
            return stdlib::export_by_name(name);
        }
        None
    }

    pub(in crate::resolve) fn std_nominal_origin(&self, name: &str) -> Option<String> {
        if let Some(export) = std_export_for_canonical(name) {
            return self.standard_nominal_origin_for_export(export.name);
        }
        let Some(binding) = self.lookup_type_binding(name) else {
            return self.standard_nominal_origin_for_export(name);
        };
        let canonical = binding.canonical.as_deref()?;
        let export = std_export_for_canonical(canonical).or_else(|| {
            self.standard_type_identities
                .contains(canonical)
                .then(|| stdlib::export_by_name(canonical))
                .flatten()
        })?;
        self.standard_nominal_origin_for_export(export.name)
    }

    pub(in crate::resolve) fn standard_nominal_origin_for_export(
        &self,
        name: &str,
    ) -> Option<String> {
        let export = stdlib::export_by_name(name)?;
        let canonical = std_declaration_origin(export.name)?;
        if self.classes.contains_key(&canonical) || self.interfaces.contains_key(&canonical) {
            return Some(canonical);
        }
        (self.standard_type_identities.contains(export.identity)
            && (self.classes.contains_key(export.identity)
                || self.interfaces.contains_key(export.identity)))
        .then(|| export.identity.to_owned())
    }

    pub(in crate::resolve) fn ensure_standard_collection_types(&mut self) {
        if self.standard_collection_types_installed {
            return;
        }
        self.standard_collection_types_installed = true;
        for specifier in ["std/operator", "std/types", "std/collections"] {
            let Some(module) = crate::project::standard_declaration_module(specifier) else {
                continue;
            };
            self.register_linked_module_types(&module);
        }
    }

    pub(in crate::resolve) fn standard_type_contract_for_callee(
        &self,
        expression: &Expression,
    ) -> Option<stdlib::StdTypeContract> {
        if let Some(identifier) = direct_identifier(expression) {
            return self.standard_type_contract_for_binding(&identifier.name);
        }
        let ExpressionKind::Member {
            object, property, ..
        } = &expression.kind
        else {
            return None;
        };
        let ExpressionKind::Identifier(namespace) = &object.kind else {
            return None;
        };
        let namespace = self.std_namespaces.get(&namespace.name)?;
        let export = namespace
            .exports
            .iter()
            .find(|export| export.name == property.name && export.has_type())?;
        stdlib::type_contract_for_export(&namespace.specifier, export.name)
    }

    pub(in crate::resolve) fn insert_qualified_type_binding(
        &mut self,
        canonical: &str,
        span: Span,
        kind: TypeBindingKind,
        arity: Option<TypeArity>,
    ) -> bool {
        if let Some(existing) = self.qualified_types.get(canonical).cloned() {
            if !type_declarations_merge(existing.kind, kind) {
                self.diagnostics.push(Diagnostic::error(
                    span,
                    format!(
                        "duplicate type declaration `{}`; first declared at byte {}",
                        canonical.rsplit('.').next().unwrap_or(canonical),
                        existing.span.start
                    ),
                ));
                return false;
            }
            let binding = self
                .qualified_types
                .get_mut(canonical)
                .expect("qualified type binding exists");
            if kind == TypeBindingKind::Class
                || kind == TypeBindingKind::Interface
                || existing.kind != TypeBindingKind::Class
            {
                if kind == TypeBindingKind::Class
                    || kind == TypeBindingKind::Interface
                    || existing.kind == TypeBindingKind::Namespace
                {
                    binding.kind = kind;
                    binding.span = span;
                }
                if binding.arity.is_some() && arity.is_some() && binding.arity != arity {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        span,
                        "type-parameter-mismatch",
                        format!(
                            "declaration `{canonical}` merges different generic parameter lists"
                        ),
                    ));
                }
                if binding.arity.is_none() {
                    binding.arity = arity;
                }
            }
            return true;
        }
        self.qualified_types.insert(
            canonical.to_owned(),
            TypeBinding {
                span,
                kind,
                arity,
                canonical: Some(canonical.to_owned()),
            },
        );
        true
    }

    pub(in crate::resolve) fn declaration_canonical_name(&self, name: &str) -> String {
        if self.current_namespace_block().is_none()
            && self.standard_library
            && stdlib::PRELUDE_VALUES.contains(&name)
        {
            return core_std_origin(name);
        }
        self.current_namespace_block().map_or_else(
            || name.to_owned(),
            |block| self.namespace_type_member_path(&block.path, name),
        )
    }

    pub(in crate::resolve) fn current_namespace_block(&self) -> Option<&NamespaceBlock> {
        self.scopes.last()?.namespace_block.as_ref()
    }

    pub(in crate::resolve) fn with_namespace_block<Output>(
        &mut self,
        block: &NamespaceBlock,
        resolve: impl FnOnce(&mut Self) -> Output,
    ) -> Output {
        let mut missing = Vec::new();
        let mut current = Some(block);
        let scope_count = loop {
            let Some(block) = current else {
                break self
                    .scopes
                    .iter()
                    .position(|scope| scope.id == block.enclosing_scope_id)
                    .map_or(self.scopes.len().min(2), |index| index + 1);
            };
            if let Some(index) = self.scopes.iter().position(|scope| {
                scope
                    .namespace_block
                    .as_ref()
                    .is_some_and(|active| active.private_path == block.private_path)
            }) {
                break index + 1;
            }
            missing.push(block);
            current = block.parent.as_deref();
        };
        let caller_scopes = self.scopes.split_off(scope_count);
        for block in missing.into_iter().rev() {
            self.push_scope();
            self.scopes
                .last_mut()
                .expect("scope exists")
                .namespace_block = Some(block.clone());
        }
        let result = resolve(self);
        self.scopes.truncate(scope_count);
        self.scopes.extend(caller_scopes);
        result
    }

    #[allow(clippy::too_many_arguments)]
    pub(in crate::resolve) fn register_class(
        &mut self,
        class_name: &str,
        descriptor_owner: DescriptorCallable,
        is_abstract: bool,
        extends: Option<&ClassHeritage>,
        type_parameters: &[TypeParameter],
        implements: &[TypeNode],
        members: &[ClassMember],
    ) {
        let mut readonly_fields = HashSet::new();
        let mut static_readonly_fields = HashSet::new();
        let mut instance_members = HashSet::new();
        let mut static_members = HashSet::new();
        let mut instance_access = HashMap::new();
        let mut static_access = HashMap::new();
        let mut constructor_access = None;
        let mut constructor_signatures = Vec::new();
        let mut instance_properties = HashMap::new();
        let mut static_properties = HashMap::new();
        let mut instance_methods: HashMap<String, Vec<CallableContract>> = HashMap::new();
        let mut static_methods: HashMap<String, Vec<CallableContract>> = HashMap::new();
        let mut index_signatures = Vec::new();
        let mut constructors = Vec::new();
        for member in members {
            match &member.kind {
                ClassMemberKind::Field(field) => {
                    if let Some(name) = member_name_key(&field.name) {
                        let access = MemberAccess::from_modifier(field.modifiers.access);
                        if field.modifiers.is_static {
                            static_members.insert(name.clone());
                            static_access.insert(name.clone(), access);
                            static_properties.insert(
                                name.clone(),
                                PropertyContract {
                                    span: field.span,
                                    type_node: field.type_node.clone(),
                                    initializer: field.initializer.clone(),
                                    readonly: field.modifiers.is_readonly,
                                    optional: field.optional,
                                },
                            );
                        } else {
                            instance_members.insert(name.clone());
                            instance_access.insert(name.clone(), access);
                            instance_properties.insert(
                                name.clone(),
                                PropertyContract {
                                    span: field.span,
                                    type_node: field.type_node.clone(),
                                    initializer: field.initializer.clone(),
                                    readonly: field.modifiers.is_readonly,
                                    optional: field.optional,
                                },
                            );
                            if field.modifiers.is_readonly {
                                readonly_fields.insert(name.clone());
                            }
                        }
                        if field.modifiers.is_static && field.modifiers.is_readonly {
                            static_readonly_fields.insert(name);
                        }
                    }
                }
                ClassMemberKind::Method(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        let access = MemberAccess::from_modifier(method.modifiers.access);
                        let mut contract = self.callable_contract(
                            method.span,
                            access,
                            &method.type_parameters,
                            &method.parameters,
                            method.return_type.as_ref(),
                            false,
                            method.is_async && !method.is_generator,
                            false,
                        );
                        if !method.type_parameters.is_empty() {
                            contract.descriptor_owner =
                                Some(descriptor_owner.member(&name, method.span));
                        }
                        if method.modifiers.is_static {
                            static_members.insert(name.clone());
                            static_access.insert(name, access);
                            static_methods
                                .entry(member_name_key(&method.name).expect("method name is known"))
                                .or_default()
                                .push(contract);
                        } else {
                            instance_members.insert(name.clone());
                            instance_access.insert(name, access);
                            instance_methods
                                .entry(member_name_key(&method.name).expect("method name is known"))
                                .or_default()
                                .push(contract);
                        }
                    }
                }
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor) => {
                    if let Some(name) = member_name_key(&accessor.name) {
                        let access = MemberAccess::from_modifier(accessor.modifiers.access);
                        let is_getter = matches!(member.kind, ClassMemberKind::Getter(_));
                        if accessor.modifiers.is_static {
                            static_members.insert(name.clone());
                            static_access.insert(name.clone(), access);
                            let property =
                                static_properties
                                    .entry(name)
                                    .or_insert_with(|| PropertyContract {
                                        span: accessor.span,
                                        type_node: if is_getter {
                                            accessor.return_type.clone()
                                        } else {
                                            accessor
                                                .parameters
                                                .first()
                                                .and_then(|parameter| parameter.type_node.clone())
                                        },
                                        initializer: None,
                                        readonly: is_getter,
                                        optional: false,
                                    });
                            if !is_getter {
                                property.readonly = false;
                            }
                        } else {
                            instance_members.insert(name.clone());
                            instance_access.insert(name.clone(), access);
                            let property = instance_properties.entry(name).or_insert_with(|| {
                                PropertyContract {
                                    span: accessor.span,
                                    type_node: if is_getter {
                                        accessor.return_type.clone()
                                    } else {
                                        accessor
                                            .parameters
                                            .first()
                                            .and_then(|parameter| parameter.type_node.clone())
                                    },
                                    initializer: None,
                                    readonly: is_getter,
                                    optional: false,
                                }
                            });
                            if !is_getter {
                                property.readonly = false;
                            }
                        }
                    }
                }
                ClassMemberKind::Constructor(constructor) => {
                    let access = MemberAccess::from_modifier(constructor.modifiers.access);
                    constructor_access = Some(match (constructor_access, access) {
                        (Some(MemberAccess::Private), _) | (_, MemberAccess::Private) => {
                            MemberAccess::Private
                        }
                        (Some(MemberAccess::Protected), _) | (_, MemberAccess::Protected) => {
                            MemberAccess::Protected
                        }
                        _ => MemberAccess::Public,
                    });
                    let mut contract = self.callable_contract(
                        constructor.span,
                        access,
                        &constructor.type_parameters,
                        &constructor.parameters,
                        None,
                        false,
                        false,
                        true,
                    );
                    if !constructor.type_parameters.is_empty() {
                        contract.descriptor_owner =
                            Some(descriptor_owner.member("constructor", constructor.span));
                    }
                    constructor_signatures.push(
                        self.function_signature(&constructor.type_parameters, &contract.parameters),
                    );
                    constructors.push(contract);
                    for parameter in &constructor.parameters {
                        if let Some(identifier) = parameter.pattern.as_identifier() {
                            if parameter.modifiers.iter().any(|modifier| {
                                matches!(
                                    modifier,
                                    ParameterModifier::Public
                                        | ParameterModifier::Private
                                        | ParameterModifier::Protected
                                        | ParameterModifier::Readonly
                                )
                            }) {
                                instance_members.insert(identifier.name.clone());
                                instance_access
                                    .insert(identifier.name.clone(), parameter_access(parameter));
                            }
                            if parameter
                                .modifiers
                                .iter()
                                .any(|modifier| matches!(modifier, ParameterModifier::Readonly))
                            {
                                readonly_fields.insert(identifier.name.clone());
                            }
                            if parameter.modifiers.iter().any(|modifier| {
                                matches!(
                                    modifier,
                                    ParameterModifier::Public
                                        | ParameterModifier::Private
                                        | ParameterModifier::Protected
                                        | ParameterModifier::Readonly
                                )
                            }) {
                                instance_properties.insert(
                                    identifier.name.clone(),
                                    PropertyContract {
                                        span: parameter.span,
                                        type_node: parameter.type_node.clone(),
                                        initializer: parameter.default_value.clone(),
                                        readonly: parameter.modifiers.iter().any(|modifier| {
                                            matches!(modifier, ParameterModifier::Readonly)
                                        }),
                                        optional: parameter.optional
                                            || parameter.default_value.is_some(),
                                    },
                                );
                            }
                        }
                    }
                }
                ClassMemberKind::IndexSignature(signature) => {
                    index_signatures.push(IndexSignatureContract {
                        span: signature.span,
                        parameter_type: signature.parameter_type.clone(),
                        type_node: signature.type_node.clone(),
                        readonly: signature.readonly,
                    });
                }
                _ => {}
            }
        }
        let bases: Vec<String> = extends
            .and_then(|heritage| match heritage {
                ClassHeritage::Type(type_node) => self.canonical_type_node_name(type_node),
                ClassHeritage::Expression(expression) => {
                    direct_identifier(expression).map(|identifier| identifier.name.clone())
                }
            })
            .into_iter()
            .collect();
        let base_types = extends
            .and_then(|heritage| match heritage {
                ClassHeritage::Type(type_node) => Some(type_node.clone()),
                ClassHeritage::Expression(_) => None,
            })
            .into_iter()
            .collect::<Vec<_>>();
        self.class_definitions.insert(class_name.to_owned());
        let mut implemented_interfaces = Vec::new();
        let mut implemented_std_interfaces = Vec::new();
        for interface_type in implements {
            self.collect_expanded_interface_names(
                interface_type,
                &mut implemented_interfaces,
                &mut HashSet::new(),
            );
            self.collect_std_interface_names(
                interface_type,
                &mut implemented_std_interfaces,
                &mut HashSet::new(),
            );
        }
        let info = self.classes.entry(class_name.to_owned()).or_default();
        info.descriptor_owner = Some(descriptor_owner);
        info.readonly_fields.extend(readonly_fields);
        info.static_readonly_fields.extend(static_readonly_fields);
        info.bases.extend(bases);
        info.base_types.extend(base_types);
        info.implemented_interface_types
            .extend(implements.iter().cloned());
        info.instance_members.extend(instance_members);
        info.static_members.extend(static_members);
        info.instance_access.extend(instance_access);
        info.static_access.extend(static_access);
        if info.type_parameters.is_empty() {
            info.type_parameters = type_parameters.to_vec();
        }
        for interface in implemented_interfaces {
            if !info.implemented_interfaces.contains(&interface) {
                info.implemented_interfaces.push(interface);
            }
        }
        for interface in implemented_std_interfaces {
            if !info.implemented_std_interfaces.contains(&interface) {
                info.implemented_std_interfaces.push(interface);
            }
        }
        info.instance_properties.extend(instance_properties);
        info.static_properties.extend(static_properties);
        info.index_signatures.extend(index_signatures);
        for (name, methods) in instance_methods {
            merge_class_overloads(info.instance_methods.entry(name).or_default(), methods);
        }
        for (name, methods) in static_methods {
            merge_class_overloads(info.static_methods.entry(name).or_default(), methods);
        }
        merge_class_overloads(&mut info.constructors, constructors);
        if constructor_access.is_some() {
            info.constructor_access = constructor_access;
        }
        for signature in constructor_signatures {
            if !info.constructor_signatures.contains(&signature) {
                info.constructor_signatures.push(signature);
            }
        }
        info.is_abstract |= is_abstract;
    }

    pub(in crate::resolve) fn enum_category(
        &self,
        enum_declaration: &EnumDeclaration,
        _declaration_module: Option<&LinkedModule>,
    ) -> EnumCategory {
        enum_declaration.category()
    }

    pub(in crate::resolve) fn register_enum(
        &mut self,
        enum_declaration: &EnumDeclaration,
        category: EnumCategory,
    ) {
        let known_values = if category == EnumCategory::Constant {
            crate::pattern_values::enum_values(enum_declaration)
        } else {
            HashMap::new()
        };
        let constant_values = if category == EnumCategory::Constant {
            enum_declaration
                .members
                .iter()
                .filter_map(|member| {
                    use crate::annotations::ConstantValue;
                    let key = match known_values.get(member.name.name.as_str()) {
                        Some(ConstantValue::Int(number)) => number_match_value(&number.to_string()),
                        Some(ConstantValue::String(string)) => string_match_value(string),
                        _ => {
                            let id = self
                                .static_literal_type_for_expression(member.initializer.as_ref()?)?;
                            let StaticType::Literal(literal) = self.types.get(id)? else {
                                return None;
                            };
                            static_literal_match_value(literal)
                        }
                    };
                    Some((member.name.name.clone(), key))
                })
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let info = self
            .enums
            .entry(enum_declaration.name.name.clone())
            .or_default();
        info.category = category;
        if category.diagnostic().is_some() {
            return;
        }
        info.constant_values.extend(constant_values);
        for member in &enum_declaration.members {
            info.members.insert(member.name.name.clone());
            if category == EnumCategory::Tagged {
                let Some(fields) = &member.fields else {
                    continue;
                };
                info.payload_arities
                    .insert(member.name.name.clone(), fields.len());
                info.payload_fields.insert(
                    member.name.name.clone(),
                    fields.iter().map(|field| field.type_node.clone()).collect(),
                );
            }
        }
        if info.type_parameters.is_empty() {
            info.type_parameters = enum_declaration.type_parameters.clone();
        }
        if info.type_parameter_names.is_empty() {
            info.type_parameter_names = enum_declaration
                .type_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect();
        }
    }

    pub(in crate::resolve) fn register_annotation_properties(
        &mut self,
        canonical: &str,
        annotation: &AnnotationDeclaration,
        module: Option<&LinkedModule>,
    ) {
        let mut contract = InterfaceContract::default();
        let mut info = ClassInfo {
            annotation: true,
            ..ClassInfo::default()
        };
        for parameter in annotation
            .constructor
            .iter()
            .flat_map(|ctor| &ctor.parameters)
        {
            if parameter.modifiers.is_empty() {
                continue;
            }
            let Some(name) = parameter.pattern.as_identifier() else {
                continue;
            };
            let property = PropertyContract {
                span: parameter.span,
                type_node: parameter.type_node.as_ref().map(|ty| match module {
                    Some(module) => self.rewrite_linked_type_node(ty, module),
                    None => ty.clone(),
                }),
                initializer: None,
                readonly: true,
                optional: parameter.optional,
            };
            info.instance_access
                .insert(name.name.clone(), parameter_access(parameter));
            info.instance_members.insert(name.name.clone());
            info.readonly_fields.insert(name.name.clone());
            info.instance_properties
                .insert(name.name.clone(), property.clone());
            contract.properties.insert(name.name.clone(), property);
        }
        self.classes.insert(canonical.to_owned(), info);
        self.interfaces.insert(canonical.to_owned(), contract);
    }

    pub(in crate::resolve) fn register_interface(&mut self, interface: &InterfaceDeclaration) {
        self.register_interface_in_module(interface, None);
    }

    pub(in crate::resolve) fn register_interface_in_module(
        &mut self,
        interface: &InterfaceDeclaration,
        _module: Option<&LinkedModule>,
    ) {
        if !self
            .registered_interface_declarations
            .insert((interface.name.name.clone(), interface.span))
        {
            return;
        }
        let mut readonly_fields = HashSet::new();
        let mut instance_members = HashSet::new();
        let mut instance_access = HashMap::new();
        let mut properties = HashMap::new();
        let mut methods: HashMap<String, Vec<CallableContract>> = HashMap::new();
        let mut default_methods: HashMap<String, Vec<CallableContract>> = HashMap::new();
        let mut default_properties: HashMap<String, PropertyContract> = HashMap::new();
        let mut contract = InterfaceContract::default();
        for member in &interface.members {
            match &member.kind {
                InterfaceMemberKind::Field(field) => {
                    if let Some(name) = member_name_key(&field.name) {
                        instance_members.insert(name.clone());
                        instance_access.insert(name.clone(), MemberAccess::Public);
                        if field.modifiers.is_readonly {
                            readonly_fields.insert(name.clone());
                        }
                        properties.insert(
                            name.clone(),
                            PropertyContract {
                                span: field.span,
                                type_node: Some(field.type_node.clone()),
                                initializer: None,
                                readonly: field.modifiers.is_readonly,
                                optional: field.optional,
                            },
                        );
                        if !field.optional {
                            contract.required_members.insert(name);
                        }
                    }
                }
                InterfaceMemberKind::Method(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        instance_members.insert(name.clone());
                        instance_access.insert(name.clone(), MemberAccess::Public);
                        if !method.has_default_implementation() && !method.optional {
                            contract.required_members.insert(name.clone());
                        }
                        let contract = self.callable_contract(
                            method.span,
                            MemberAccess::Public,
                            &method.type_parameters,
                            &method.parameters,
                            method.return_type.as_ref(),
                            method.optional,
                            method.is_async && !method.is_generator,
                            false,
                        );
                        methods
                            .entry(name.clone())
                            .or_default()
                            .push(contract.clone());
                        if method.has_default_implementation() {
                            default_methods.entry(name).or_default().push(contract);
                        }
                    }
                }
                InterfaceMemberKind::Getter(method) | InterfaceMemberKind::Setter(method) => {
                    if let Some(name) = member_name_key(&method.name) {
                        instance_members.insert(name.clone());
                        instance_access.insert(name.clone(), MemberAccess::Public);
                        let has_default = method.has_default_implementation();
                        if !has_default && !method.optional {
                            contract.required_members.insert(name.clone());
                        }
                        let is_getter = matches!(member.kind, InterfaceMemberKind::Getter(_));
                        let declared_property = PropertyContract {
                            span: method.span,
                            type_node: if is_getter {
                                method.return_type.clone()
                            } else {
                                method
                                    .parameters
                                    .first()
                                    .and_then(|parameter| parameter.type_node.clone())
                            },
                            initializer: None,
                            readonly: is_getter,
                            optional: method.optional,
                        };
                        let property = properties
                            .entry(name.clone())
                            .or_insert_with(|| declared_property.clone());
                        if !is_getter {
                            property.readonly = false;
                        }
                        if has_default {
                            let default_property = default_properties
                                .entry(name)
                                .or_insert_with(|| declared_property);
                            if !is_getter {
                                default_property.readonly = false;
                            }
                        }
                    }
                }
                InterfaceMemberKind::IndexSignature(signature) => {
                    if signature.readonly {
                        readonly_fields.insert(format!("[{}]", signature.parameter_name.name));
                    }
                    contract.index_signatures.push(IndexSignatureContract {
                        span: signature.span,
                        parameter_type: signature.parameter_type.clone(),
                        type_node: signature.type_node.clone(),
                        readonly: signature.readonly,
                    });
                    contract.unsupported = true;
                }
                InterfaceMemberKind::CallSignature(signature) => {
                    contract.call_signatures.push(self.callable_contract(
                        signature.span,
                        MemberAccess::Public,
                        &signature.type_parameters,
                        &signature.parameters,
                        Some(&signature.return_type),
                        false,
                        false,
                        false,
                    ));
                }
                InterfaceMemberKind::ConstructSignature(signature) => {
                    contract.construct_signatures.push(self.callable_contract(
                        signature.span,
                        MemberAccess::Public,
                        &signature.type_parameters,
                        &signature.parameters,
                        Some(&signature.return_type),
                        false,
                        false,
                        true,
                    ));
                }
            }
        }
        let is_construct_interface = !contract.construct_signatures.is_empty()
            || contract.base_types.iter().any(|base| {
                self.canonical_type_node_name(base).is_some_and(|name| {
                    self.interface_is_construct_interface(&name, &mut HashSet::new())
                })
            });
        if is_construct_interface {
            contract.static_properties = properties;
            contract.static_methods = methods;
            contract.required_members.clear();
            contract.properties.clear();
            contract.methods.clear();
            contract.default_methods.clear();
            contract.default_properties.clear();
        } else {
            contract.properties = properties;
            contract.methods = methods;
            contract.default_methods = default_methods;
            contract.default_properties = default_properties;
        }
        contract.bases = interface
            .extends
            .iter()
            .filter_map(type_node_type_name)
            .collect();
        contract.base_types = interface.extends.clone();
        contract.type_parameters = interface.type_parameters.clone();
        let info = self.classes.entry(interface.name.name.clone()).or_default();
        info.bases.extend(contract.bases.iter().cloned());
        if is_construct_interface {
            info.static_readonly_fields.extend(readonly_fields);
            info.static_members
                .extend(contract.static_properties.keys().cloned());
            info.static_members
                .extend(contract.static_methods.keys().cloned());
            for name in contract.static_properties.keys() {
                info.static_access
                    .insert(name.clone(), MemberAccess::Public);
            }
            for name in contract.static_methods.keys() {
                info.static_access
                    .insert(name.clone(), MemberAccess::Public);
            }
            info.static_properties
                .extend(contract.static_properties.clone());
            for (name, signatures) in &contract.static_methods {
                info.static_methods
                    .entry(name.clone())
                    .or_default()
                    .extend(signatures.iter().cloned());
            }
        } else {
            info.readonly_fields.extend(readonly_fields);
            info.instance_members.extend(instance_members);
            info.instance_access.extend(instance_access);
            info.instance_properties.extend(contract.properties.clone());
            for (name, signatures) in &contract.methods {
                info.instance_methods
                    .entry(name.clone())
                    .or_default()
                    .extend(signatures.iter().cloned());
            }
            info.index_signatures
                .extend(contract.index_signatures.clone());
        }
        if info.type_parameters.is_empty() {
            info.type_parameters = contract.type_parameters.clone();
        }

        let merged = self
            .interfaces
            .entry(interface.name.name.clone())
            .or_default();
        merged.required_members.extend(contract.required_members);
        // Namespace predeclaration can register the same source heritage clause twice.
        for base in contract.base_types {
            if !merged.base_types.contains(&base) {
                merged.bases.extend(type_node_type_name(&base));
                merged.base_types.push(base);
            }
        }
        if merged.type_parameters.is_empty() {
            merged.type_parameters = contract.type_parameters;
        }
        merged.properties.extend(contract.properties);
        merged
            .default_properties
            .extend(contract.default_properties);
        merged.static_properties.extend(contract.static_properties);
        for (name, signatures) in contract.methods {
            merged.methods.entry(name).or_default().extend(signatures);
        }
        for (name, signatures) in contract.static_methods {
            merged
                .static_methods
                .entry(name)
                .or_default()
                .extend(signatures);
        }
        merged.call_signatures.extend(contract.call_signatures);
        merged
            .construct_signatures
            .extend(contract.construct_signatures);
        merged.index_signatures.extend(contract.index_signatures);
        for (name, signatures) in contract.default_methods {
            merged
                .default_methods
                .entry(name)
                .or_default()
                .extend(signatures);
        }
        merged.unsupported |= contract.unsupported;
    }
}
