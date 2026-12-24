//! Class and interface heritage and protocol contracts.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_implements_contracts(
        &mut self,
        class_name: &str,
        implements: &[TypeNode],
    ) {
        if implements.is_empty() || class_name.is_empty() {
            return;
        }

        let mut members = HashSet::new();
        let mut public_members = HashSet::new();
        if !self.collect_class_members(
            class_name,
            &mut members,
            &mut public_members,
            &mut HashSet::new(),
        ) {
            return;
        }

        let parameter_constraints = self
            .classes
            .get(class_name)
            .map(|info| Self::type_parameter_constraint_map(&info.type_parameters))
            .unwrap_or_default();
        let mut interface_types = Vec::new();
        for interface_type in implements {
            let mut expanded = Vec::new();
            let mut invalid = false;
            self.collect_object_interface_constraints(
                interface_type,
                &parameter_constraints,
                &mut expanded,
                &mut invalid,
                false,
            );
            if invalid {
                self.diagnostics.push(Diagnostic::error_with_code(
                    interface_type.span,
                    "implements-transparent-invalid",
                    "a class may only implement transparent constraints that expand to ordinary object interfaces",
                ));
            } else {
                interface_types.extend(expanded);
            }
        }

        for interface_type in &interface_types {
            let mut required_members = HashMap::new();
            let mut unsupported = false;
            if !self.collect_interface_requirements(
                interface_type,
                &parameter_constraints,
                &HashMap::new(),
                &mut required_members,
                &mut unsupported,
                &mut HashSet::new(),
            ) || unsupported
            {
                continue;
            }
            for (member, origin) in required_members {
                if !members.contains(&member) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        interface_type.span,
                        "implements-member-missing",
                        format!(
                            "class `{class_name}` does not implement required member `{member}` from interface `{origin}`"
                        ),
                    ));
                } else if !public_members.contains(&member) {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        interface_type.span,
                        "implements-member-not-public",
                        format!(
                            "class `{class_name}` must implement interface member `{member}` as a public member"
                        ),
                    ));
                }
            }
            self.check_implements_member_types(class_name, interface_type);
        }

        for interface_type in implements {
            if self
                .std_interface_name_from_type_node(interface_type)
                .is_some()
            {
                self.check_implements_member_types(class_name, interface_type);
            }
        }
    }

    pub(in crate::resolve) fn expanded_intersection_constraints(
        &self,
        type_node: &TypeNode,
    ) -> Option<Vec<TypeNode>> {
        let expanded =
            self.expand_heritage_type_node(type_node, &HashMap::new(), &mut HashSet::new());
        match &expanded.kind {
            TypeNodeKind::Parenthesized(inner) => self.expanded_intersection_constraints(inner),
            TypeNodeKind::Intersection(members) => Some(members.clone()),
            _ => {
                let canonical = self.canonical_type_node_name(&expanded)?;
                if canonical == "Intersection" {
                    return Some(type_node_arguments(&expanded).to_vec());
                }
                None
            }
        }
    }

    pub(in crate::resolve) fn type_parameter_constraint_map(
        type_parameters: &[TypeParameter],
    ) -> HashMap<String, TypeNode> {
        type_parameters
            .iter()
            .filter_map(|parameter| {
                parameter
                    .constraint
                    .as_ref()
                    .map(|constraint| (parameter.name.name.clone(), constraint.clone()))
            })
            .collect()
    }

    pub(in crate::resolve) fn expand_heritage_type_node(
        &self,
        type_node: &TypeNode,
        parameter_constraints: &HashMap<String, TypeNode>,
        aliases: &mut HashSet<String>,
    ) -> TypeNode {
        match &type_node.kind {
            TypeNodeKind::Parenthesized(inner) => {
                self.expand_heritage_type_node(inner, parameter_constraints, aliases)
            }
            TypeNodeKind::Named { name, arguments } => {
                if arguments.is_empty() {
                    if let Some(constraint) = parameter_constraints.get(&name.name) {
                        if !aliases.insert(name.name.clone()) {
                            return type_node.clone();
                        }
                        let expanded = self.expand_heritage_type_node(
                            constraint,
                            parameter_constraints,
                            aliases,
                        );
                        aliases.remove(&name.name);
                        return expanded;
                    }
                }
                let Some(alias) = self.lookup_type_alias(&name.name) else {
                    return type_node.clone();
                };
                if alias.alias_type().is_none() {
                    return type_node.clone();
                }
                self.expand_heritage_alias(&alias, arguments, parameter_constraints, aliases)
            }
            TypeNodeKind::Qualified { name, arguments } => {
                let qualified = self
                    .qualified_type_path(name)
                    .ok()
                    .flatten()
                    .unwrap_or_else(|| entity_name_key(name));
                let Some(alias) = self.qualified_type_aliases.get(&qualified).cloned() else {
                    return type_node.clone();
                };
                if alias.alias_type().is_none() {
                    return type_node.clone();
                }
                self.expand_heritage_alias(&alias, arguments, parameter_constraints, aliases)
            }
            _ => type_node.clone(),
        }
    }

    pub(in crate::resolve) fn expand_heritage_alias(
        &self,
        alias: &TypeAliasDeclaration,
        arguments: &[TypeNode],
        parameter_constraints: &HashMap<String, TypeNode>,
        aliases: &mut HashSet<String>,
    ) -> TypeNode {
        let alias_key = format!(
            "{}<{}>",
            alias.name.name,
            arguments.iter().map(type_key).collect::<Vec<_>>().join(",")
        );
        let Some(alias_type_node) = alias.alias_type() else {
            return TypeNode {
                span: alias.span,
                kind: TypeNodeKind::Named {
                    name: alias.name.clone(),
                    arguments: arguments.to_vec(),
                },
            };
        };
        if !aliases.insert(alias_key.clone()) {
            return alias_type_node.clone();
        }
        let mut substitutions = alias
            .type_parameters
            .iter()
            .enumerate()
            .filter_map(|(index, parameter)| {
                arguments
                    .get(index)
                    .or(parameter.default.as_ref())
                    .map(|argument| (parameter.name.name.clone(), argument.clone()))
            })
            .collect::<HashMap<_, _>>();
        let mut target = alias_type_node.clone();
        if let Some(block) = self.namespace_type_alias_blocks.get(&alias.name.name) {
            let formal_names = alias
                .type_parameters
                .iter()
                .map(|parameter| parameter.name.name.clone())
                .collect::<HashSet<_>>();
            bind_signature_type(&mut target, &formal_names, &|root, suffix| {
                let mut relative = root.name.clone();
                for segment in suffix {
                    relative.push('.');
                    relative.push_str(&segment.name);
                }
                let mut current = Some(block);
                while let Some(ns) = current {
                    for prefix in [&ns.private_path, &ns.path] {
                        let candidate = join_namespace_path(prefix, &relative);
                        if self.qualified_types.contains_key(&candidate) {
                            return Some(candidate);
                        }
                    }
                    current = ns.parent.as_deref();
                }
                None
            });
        }
        for value in substitutions.values_mut() {
            *value = self.expand_heritage_type_node(value, parameter_constraints, aliases);
        }
        let expanded = substitute_type_node(&target, &substitutions);
        let expanded = self.expand_heritage_type_node(&expanded, parameter_constraints, aliases);
        aliases.remove(&alias_key);
        expanded
    }

    pub(in crate::resolve) fn collect_expanded_interface_names(
        &self,
        type_node: &TypeNode,
        names: &mut Vec<String>,
        visited: &mut HashSet<String>,
    ) {
        if let Some(constraints) = self.expanded_intersection_constraints(type_node) {
            for constraint in constraints {
                self.collect_expanded_interface_names(&constraint, names, visited);
            }
            return;
        }
        let Some(name) = self.canonical_type_node_name(type_node) else {
            return;
        };
        if self.interfaces.contains_key(&name) {
            if visited.insert(name.clone()) {
                names.push(name);
            }
        } else if let Some(canonical) = self.std_interface_name_from_type_node(type_node) {
            if visited.insert(canonical.to_owned()) {
                names.push(canonical.to_owned());
            }
        } else if let Some(canonical) = self.canonical_type_name(&name) {
            if crate::stdlib::is_interface_name(canonical) && visited.insert(canonical.to_owned()) {
                names.push(canonical.to_owned());
            }
        }
    }

    pub(in crate::resolve) fn std_interface_name_from_type_node(
        &self,
        type_node: &TypeNode,
    ) -> Option<&'static str> {
        if let Some(protocol) = self
            .canonical_type_node_name(type_node)
            .as_deref()
            .and_then(std_operator_protocol)
        {
            return Some(protocol);
        }
        match &type_node.kind {
            TypeNodeKind::Named { name, .. } => self.std_interface_name_from_binding(&name.name),
            TypeNodeKind::Qualified { name, .. } => {
                if name.segments.len() != 2 {
                    return None;
                }
                if self.qualified_types.contains_key(&entity_name_key(name)) {
                    return None;
                }
                let namespace = self.std_namespaces.get(&name.segments[0].name)?;
                let export = namespace
                    .exports
                    .iter()
                    .find(|export| export.name == name.segments[1].name)?;
                stdlib::is_interface_name(export.name).then_some(export.name)
            }
            TypeNodeKind::Parenthesized(inner) => self.std_interface_name_from_type_node(inner),
            _ => None,
        }
    }

    pub(in crate::resolve) fn std_interface_name_from_binding(
        &self,
        name: &str,
    ) -> Option<&'static str> {
        if self.interfaces.contains_key(name) || self.classes.contains_key(name) {
            return None;
        }
        let binding = self.lookup_type_binding(name)?;
        let canonical = binding.canonical?;
        stdlib::export_by_name(&canonical)
            .filter(|export| {
                stdlib::is_interface_name(export.name)
                    && !stdlib::operator_protocols().contains(&export.name)
            })
            .map(|export| export.name)
    }

    pub(in crate::resolve) fn collect_std_interface_names(
        &self,
        type_node: &TypeNode,
        names: &mut Vec<String>,
        visited: &mut HashSet<String>,
    ) {
        if let Some(canonical) = self.std_interface_name_from_type_node(type_node) {
            if visited.insert(canonical.to_owned()) {
                names.push(canonical.to_owned());
            }
            return;
        }
        if let Some(constraints) = self.expanded_intersection_constraints(type_node) {
            for constraint in constraints {
                self.collect_std_interface_names(&constraint, names, visited);
            }
            return;
        }
        let Some(name) = self.canonical_type_node_name(type_node) else {
            return;
        };
        let Some(contract) = self.interfaces.get(&name) else {
            return;
        };
        if !visited.insert(format!("interface:{name}")) {
            return;
        }
        for base in &contract.base_types {
            self.collect_std_interface_names(base, names, visited);
        }
    }

    pub(in crate::resolve) fn class_implements_std_interface(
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
            if info
                .implemented_std_interfaces
                .iter()
                .any(|implemented| implemented == interface_name)
            {
                return true;
            }
            pending.extend(info.bases.iter().cloned());
        }
        false
    }

    pub(in crate::resolve) fn interface_implements_std_protocol(
        &self,
        interface_name: &str,
        protocol: &str,
    ) -> bool {
        self.interface_implements_std_protocol_inner(interface_name, protocol, &mut HashSet::new())
    }

    pub(in crate::resolve) fn interface_implements_std_protocol_inner(
        &self,
        interface_name: &str,
        protocol: &str,
        visited: &mut HashSet<String>,
    ) -> bool {
        if std_operator_protocol(interface_name) == Some(protocol) {
            return true;
        }
        if !visited.insert(interface_name.to_owned()) {
            return false;
        }
        let Some(contract) = self.interfaces.get(interface_name) else {
            return false;
        };
        for base in &contract.base_types {
            if self.std_interface_name_from_type_node(base) == Some(protocol) {
                return true;
            }
            let Some(base_name) = self.canonical_type_node_name(base) else {
                continue;
            };
            if self.interface_implements_std_protocol_inner(&base_name, protocol, visited) {
                return true;
            }
        }
        false
    }

    pub(in crate::resolve) fn collect_object_interface_constraints(
        &self,
        type_node: &TypeNode,
        parameter_constraints: &HashMap<String, TypeNode>,
        constraints: &mut Vec<TypeNode>,
        invalid: &mut bool,
        via_transparent: bool,
    ) {
        let type_node =
            self.expand_heritage_type_node(type_node, parameter_constraints, &mut HashSet::new());
        if let Some(expanded) = self.expanded_intersection_constraints(&type_node) {
            for constraint in expanded {
                self.collect_object_interface_constraints(
                    &constraint,
                    parameter_constraints,
                    constraints,
                    invalid,
                    true,
                );
            }
            return;
        }
        if self.std_interface_name_from_type_node(&type_node).is_some() {
            return;
        }
        let Some(name) = self.canonical_type_node_name(&type_node) else {
            *invalid = true;
            return;
        };
        if self.interfaces.contains_key(&name) {
            if via_transparent
                && self.interfaces.get(&name).is_some_and(|contract| {
                    contract.unsupported
                        || !contract.call_signatures.is_empty()
                        || !contract.construct_signatures.is_empty()
                })
            {
                *invalid = true;
            } else {
                constraints.push(type_node.clone());
            }
        } else {
            let unresolved_import = self.lookup_type_binding(&name).is_none_or(|binding| {
                binding.kind == TypeBindingKind::Import && binding.canonical.is_none()
            });
            if !unresolved_import {
                *invalid = true;
            }
        }
    }

    pub(in crate::resolve) fn collect_class_members(
        &self,
        class_name: &str,
        members: &mut HashSet<String>,
        public_members: &mut HashSet<String>,
        visited: &mut HashSet<String>,
    ) -> bool {
        if !visited.insert(class_name.to_owned()) {
            return true;
        }
        if !self.class_definitions.contains(class_name) {
            return false;
        }
        let Some(info) = self.classes.get(class_name) else {
            return false;
        };
        members.extend(info.instance_members.iter().cloned());
        public_members.extend(
            info.instance_access
                .iter()
                .filter(|(_, access)| access.is_public())
                .map(|(name, _)| name.clone()),
        );
        for base in &info.bases {
            if !self.collect_class_members(base, members, public_members, visited) {
                return false;
            }
        }
        true
    }

    pub(in crate::resolve) fn collect_interface_requirements(
        &self,
        interface_type: &TypeNode,
        parameter_constraints: &HashMap<String, TypeNode>,
        outer_substitutions: &HashMap<String, TypeNode>,
        required_members: &mut HashMap<String, String>,
        unsupported: &mut bool,
        visited: &mut HashSet<String>,
    ) -> bool {
        let interface_type = self.expand_heritage_type_node(
            &substitute_transparent_constraint(interface_type, outer_substitutions),
            parameter_constraints,
            &mut HashSet::new(),
        );
        if let Some(constraints) = self.expanded_intersection_constraints(&interface_type) {
            for constraint in constraints {
                if !self.collect_interface_requirements(
                    &constraint,
                    parameter_constraints,
                    &HashMap::new(),
                    required_members,
                    unsupported,
                    visited,
                ) {
                    return false;
                }
            }
            return true;
        }
        let Some(interface_name) = self.canonical_type_node_name(&interface_type) else {
            return true;
        };
        let Some(contract) = self.interfaces.get(&interface_name) else {
            return true;
        };
        let arguments = type_node_arguments(&interface_type);
        let resolved_arguments = contract
            .type_parameters
            .iter()
            .enumerate()
            .filter_map(|(index, parameter)| {
                arguments.get(index).or(parameter.default.as_ref()).cloned()
            })
            .collect::<Vec<_>>();
        let visit_key = format!(
            "{interface_name}<{}>",
            resolved_arguments
                .iter()
                .map(type_key)
                .collect::<Vec<_>>()
                .join(",")
        );
        if !visited.insert(visit_key) {
            return true;
        }
        for member in &contract.required_members {
            required_members
                .entry(member.clone())
                .or_insert_with(|| interface_name.clone());
        }
        *unsupported |= contract.unsupported;
        let substitutions = contract
            .type_parameters
            .iter()
            .enumerate()
            .filter_map(|(index, parameter)| {
                arguments
                    .get(index)
                    .or(parameter.default.as_ref())
                    .map(|argument| (parameter.name.name.clone(), argument.clone()))
            })
            .collect::<HashMap<_, _>>();
        for base in &contract.base_types {
            let base = substitute_transparent_constraint(base, &substitutions);
            if !self.collect_interface_requirements(
                &base,
                parameter_constraints,
                &HashMap::new(),
                required_members,
                unsupported,
                visited,
            ) {
                return false;
            }
        }
        true
    }

    pub(in crate::resolve) fn check_implements_member_types(
        &mut self,
        class_name: &str,
        interface_type: &TypeNode,
    ) {
        if let Some(protocol) = self.std_interface_name_from_type_node(interface_type) {
            self.check_standard_protocol_implementation(class_name, protocol, interface_type);
            return;
        }
        let Some(interface_name) = self.canonical_type_node_name(interface_type) else {
            return;
        };
        let Some(contract) = self.interfaces.get(&interface_name).cloned() else {
            return;
        };
        if contract.unsupported {
            return;
        }
        let expects_static_members = !contract.construct_signatures.is_empty()
            || self.interface_is_construct_interface(&interface_name, &mut HashSet::new());
        if expects_static_members {
            if let Some(expected) = self.static_type_for_annotation(interface_type) {
                self.check_constructor_interface_static_contract(
                    expected,
                    class_name,
                    interface_type.span,
                    "implements-static-member",
                    &format!("class `{class_name}` implementing `{interface_name}`"),
                );
            }
        }
        let arguments = type_node_arguments(interface_type);
        let substitutions = self.resolve_type_parameter_substitutions(
            &contract.type_parameters,
            arguments,
            &HashMap::new(),
        );
        self.install_interface_default_methods(class_name, interface_type, &mut HashSet::new());
        self.check_interface_type_members(
            class_name,
            &interface_name,
            &contract,
            &substitutions,
            &mut HashSet::new(),
        );
    }

    pub(in crate::resolve) fn install_interface_default_methods(
        &mut self,
        class_name: &str,
        interface_type: &TypeNode,
        visiting: &mut HashSet<String>,
    ) {
        let Some(interface_name) = self.canonical_type_node_name(interface_type) else {
            return;
        };
        let Some(contract) = self.interfaces.get(&interface_name).cloned() else {
            return;
        };
        if !visiting.insert(interface_name.clone()) {
            return;
        }
        let arguments = type_node_arguments(interface_type);
        let substitutions = contract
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

        for (member_name, methods) in contract.default_methods.clone() {
            if let Some((owner, is_static, _)) = self.find_member(class_name, &member_name, false) {
                if owner != class_name
                    || is_static
                    || self.class_has_explicit_instance_member(class_name, &member_name)
                {
                    continue;
                }
            }
            let mut substituted = Vec::new();
            for mut method in methods {
                for parameter in &mut method.parameters {
                    if let Some(type_node) = parameter.type_node.as_mut() {
                        *type_node = substitute_type_node(type_node, &substitutions);
                    }
                }
                if let Some(return_type) = method.return_type.as_mut() {
                    *return_type = substitute_type_node(return_type, &substitutions);
                }
                substituted.push(method);
            }
            let Some(info) = self.classes.get_mut(class_name) else {
                return;
            };
            info.instance_members.insert(member_name.clone());
            info.instance_access
                .entry(member_name.clone())
                .or_insert(MemberAccess::Public);
            let mut methods = Vec::new();
            let mut conflict_span = None;
            {
                let installed = info
                    .installed_default_methods
                    .entry(member_name.clone())
                    .or_default();
                for method in substituted {
                    let signature = callable_contract_signature(&method);
                    if installed.iter().any(|existing| {
                        existing.span == method.span
                            && callable_contract_signature(existing) == signature
                    }) {
                        continue;
                    }
                    if installed
                        .iter()
                        .any(|existing| callable_contract_signature(existing) == signature)
                    {
                        conflict_span.get_or_insert(method.span);
                    }
                    installed.push(method.clone());
                    methods.push(method);
                }
            }
            info.instance_methods
                .entry(member_name.clone())
                .or_default()
                .extend(methods);
            if let Some(span) = conflict_span {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "implements-default-method-conflict",
                    format!(
                        "class `{class_name}` must implement `{member_name}` explicitly because its interfaces provide conflicting default method implementations"
                    ),
                ));
            }
        }

        for (member_name, property) in contract.default_properties.clone() {
            if let Some((owner, is_static, _)) = self.find_member(class_name, &member_name, false) {
                if owner != class_name
                    || is_static
                    || self.class_has_explicit_instance_member(class_name, &member_name)
                {
                    continue;
                }
            }
            let mut property = property;
            if let Some(type_node) = property.type_node.as_mut() {
                *type_node = substitute_type_node(type_node, &substitutions);
            }
            let mut conflict_span = None;
            {
                let Some(info) = self.classes.get_mut(class_name) else {
                    return;
                };
                info.instance_members.insert(member_name.clone());
                info.instance_access
                    .entry(member_name.clone())
                    .or_insert(MemberAccess::Public);
                let installed = info
                    .installed_default_properties
                    .entry(member_name.clone())
                    .or_default();
                let duplicate = installed
                    .iter()
                    .any(|existing| existing.span == property.span && *existing == property);
                if !duplicate {
                    if !installed.is_empty() {
                        conflict_span = Some(property.span);
                    }
                    installed.push(property.clone());
                    info.instance_properties
                        .insert(member_name.clone(), property);
                }
            }
            if let Some(span) = conflict_span {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "implements-default-method-conflict",
                    format!(
                        "class `{class_name}` must implement `{member_name}` explicitly because its interfaces provide conflicting default member implementations"
                    ),
                ));
            }
        }

        for base_type in &contract.base_types {
            if self.std_interface_name_from_type_node(base_type).is_some() {
                continue;
            }
            let base_type = substitute_type_node(base_type, &substitutions);
            self.install_interface_default_methods(class_name, &base_type, visiting);
        }
        visiting.remove(&interface_name);
    }

    pub(in crate::resolve) fn class_has_explicit_instance_member(
        &self,
        class_name: &str,
        member: &str,
    ) -> bool {
        let Some(info) = self.classes.get(class_name) else {
            return false;
        };
        if let Some(property) = info.instance_properties.get(member) {
            let installed = info.installed_default_properties.get(member);
            return !installed.is_some_and(|installed| {
                installed
                    .iter()
                    .any(|default| default.span == property.span)
            });
        }
        if let Some(methods) = info.instance_methods.get(member) {
            let installed = info.installed_default_methods.get(member);
            return methods.iter().any(|method| {
                !installed.is_some_and(|installed| {
                    installed.iter().any(|default| default.span == method.span)
                })
            });
        }
        info.bases
            .iter()
            .any(|base| self.class_has_explicit_instance_member(base, member))
    }

    pub(in crate::resolve) fn check_interface_type_members(
        &mut self,
        class_name: &str,
        interface_name: &str,
        contract: &InterfaceContract,
        substitutions: &HashMap<String, usize>,
        visited: &mut HashSet<String>,
    ) {
        if !visited.insert(interface_name.to_owned()) || contract.unsupported {
            return;
        }

        for (member_name, property) in contract.properties.clone() {
            let Some(contract_member) =
                self.class_member_contract(class_name, &member_name, &mut HashSet::new())
            else {
                continue;
            };
            match contract_member {
                ClassMemberContract::Property(class_property) => {
                    self.check_interface_property_contract(
                        class_name,
                        interface_name,
                        &member_name,
                        &property,
                        &class_property,
                        substitutions,
                    );
                }
                ClassMemberContract::Method(_) => {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        property.span,
                        "implements-member-type",
                        format!(
                            "interface member `{interface_name}.{member_name}` is a property, but class `{class_name}` implements it as a method"
                        ),
                    ));
                }
            }
        }

        for (member_name, interface_methods) in contract.methods.clone() {
            let Some(contract_member) =
                self.class_member_contract(class_name, &member_name, &mut HashSet::new())
            else {
                continue;
            };
            match contract_member {
                ClassMemberContract::Property(_) => {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        interface_methods
                            .first()
                            .map_or(Span::new(0, 0), |method| method.span),
                        "implements-member-type",
                        format!(
                            "interface member `{interface_name}.{member_name}` is a method, but class `{class_name}` implements it as a property"
                        ),
                    ));
                }
                ClassMemberContract::Method(class_methods) => {
                    for interface_method in &interface_methods {
                        let compatibility = self.interface_method_compatibility(
                            interface_method,
                            &class_methods,
                            substitutions,
                        );
                        if compatibility == ContractCompatibility::Mismatch {
                            let member_span = class_methods
                                .first()
                                .map_or(interface_method.span, |method| method.span);
                            self.diagnostics.push(Diagnostic::error_with_code(
                                member_span,
                                "implements-member-type",
                                format!(
                                    "class `{class_name}` method `{member_name}` is not compatible with interface `{interface_name}.{member_name}`"
                                ),
                            ));
                        }
                    }
                }
            }
        }

        for base_type in &contract.base_types {
            if let Some(protocol) = self.std_interface_name_from_type_node(base_type) {
                self.check_standard_protocol_base_implementation(
                    class_name,
                    protocol,
                    base_type,
                    substitutions,
                );
                continue;
            }
            let Some(base_type_id) = self.static_type_for_annotation_inner(
                base_type,
                substitutions,
                &mut HashSet::new(),
            ) else {
                continue;
            };
            let Some((base_name, base_arguments)) = self.interface_type_parts(base_type_id) else {
                continue;
            };
            let Some(base_contract) = self.interfaces.get(&base_name).cloned() else {
                continue;
            };
            let base_substitutions = base_contract
                .type_parameters
                .iter()
                .zip(base_arguments)
                .map(|(parameter, argument)| (parameter.name.name.clone(), argument))
                .collect::<HashMap<_, _>>();
            self.check_interface_type_members(
                class_name,
                &base_name,
                &base_contract,
                &base_substitutions,
                visited,
            );
        }
    }

    pub(in crate::resolve) fn check_standard_protocol_implementation(
        &mut self,
        class_name: &str,
        protocol: &str,
        interface_type: &TypeNode,
    ) {
        self.check_standard_protocol_base_implementation(
            class_name,
            protocol,
            interface_type,
            &HashMap::new(),
        );
    }

    pub(in crate::resolve) fn check_standard_protocol_base_implementation(
        &mut self,
        class_name: &str,
        protocol: &str,
        interface_type: &TypeNode,
        substitutions: &HashMap<String, usize>,
    ) {
        let Some(operator_protocol) = crate::operator::OperatorProtocol::from_name(protocol) else {
            return;
        };
        let receiver = self.class_instance_type_id(class_name);
        let arguments = type_node_arguments(interface_type)
            .iter()
            .map(|argument| {
                self.static_type_for_annotation_inner(argument, substitutions, &mut HashSet::new())
            })
            .collect::<Option<Vec<_>>>();
        let Some(arguments) = arguments else {
            return;
        };
        let Some(signature) = self.std_protocol_signature_from_arguments(
            protocol,
            operator_protocol.method_name(),
            &arguments,
            receiver,
        ) else {
            return;
        };
        let method_name = operator_protocol.method_name();
        let Some(contract) =
            self.class_member_contract(class_name, method_name, &mut HashSet::new())
        else {
            self.diagnostics.push(Diagnostic::error_with_code(
                interface_type.span,
                "implements-member-missing",
                format!(
                    "class `{class_name}` does not implement required member `{protocol}.{method_name}`"
                ),
            ));
            return;
        };
        let ClassMemberContract::Method(methods) = contract else {
            self.diagnostics.push(Diagnostic::error_with_code(
                interface_type.span,
                "implements-member-type",
                format!(
                    "standard protocol member `{protocol}.{method_name}` must be implemented as a method"
                ),
            ));
            return;
        };
        let public_methods = methods
            .iter()
            .filter(|method| method.access.is_public())
            .collect::<Vec<_>>();
        if public_methods.is_empty() {
            self.diagnostics.push(Diagnostic::error_with_code(
                interface_type.span,
                "implements-member-not-public",
                format!(
                    "class `{class_name}` must implement `{protocol}.{method_name}` as a public method"
                ),
            ));
            return;
        }

        let mut unknown = false;
        for method in public_methods {
            match self.class_method_matches_standard_signature(method, &signature, receiver) {
                ContractCompatibility::Compatible => return,
                ContractCompatibility::Unknown => unknown = true,
                ContractCompatibility::Mismatch => {}
            }
        }
        if unknown {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            interface_type.span,
            "implements-member-type",
            format!(
                "class `{class_name}` method `{method_name}` is not compatible with standard protocol `{protocol}.{method_name}`"
            ),
        ));
    }
}
