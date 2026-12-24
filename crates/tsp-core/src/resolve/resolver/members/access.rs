//! Resolver members: access.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn check_access_receiver(
        &mut self,
        receiver: &Expression,
        optional: bool,
    ) -> bool {
        let Some(type_id) = self.static_type_during_chain(receiver) else {
            return true;
        };
        if matches!(self.types.get(type_id), Some(StaticType::Unknown)) {
            self.diagnostics.push(Diagnostic::error_with_code(
                receiver.span,
                "unknown-access",
                "narrow a value of type `unknown` before accessing or calling it",
            ));
            return false;
        }
        if optional || !self.static_type_may_be_nullish(type_id) {
            return true;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            receiver.span,
            "nullish-access",
            format!(
                "receiver of type `{}` may be null or undefined; narrow it or use `?.`",
                self.display_static_type(type_id)
            ),
        ));
        false
    }

    pub(in crate::resolve) fn check_member_access(
        &mut self,
        object: &Expression,
        member: &str,
        span: Span,
        allow_index_signature: bool,
    ) {
        if let ExpressionKind::Parenthesized(inner) = &object.kind {
            self.check_member_access(inner, member, span, allow_index_signature);
            return;
        }
        if self.is_tuple_receiver(object) {
            if member == "length" {
                return;
            }
            if tuple_length_changing_mutator(member) {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "member-not-found",
                    format!(
                        "tuple member `{member}` is not available because tuples have a fixed length"
                    ),
                ));
            }
            return;
        }
        if let Some(module) = self
            .static_type_for_expression(object)
            .and_then(|object_type| self.module_namespace_types.get(&object_type).cloned())
        {
            let path = [member.to_owned()];
            match Self::linked_export_at_path(&module, &path) {
                Some(LinkedExport {
                    value: Some(LinkedValue::Macro(_)),
                    ..
                }) => self.report_macro_as_value(span, member),
                Some(export) if export.value.is_some() || export.namespace.is_some() => {}
                _ => self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "namespace-member-missing",
                    format!(
                        "module `{}` has no exported member `{member}`",
                        module.path.display()
                    ),
                )),
            }
            return;
        }
        let Some(receiver) = self.known_receiver(object) else {
            if let ExpressionKind::As { expression, .. } = &object.kind {
                self.check_member_access(expression, member, span, allow_index_signature);
            }
            return;
        };
        let mut resolved = Vec::new();
        for receiver_member in &receiver.members {
            let entry = self.find_member(
                &receiver_member.class_name,
                member,
                receiver_member.is_static,
            );
            if let Some(entry) = entry {
                resolved.push((receiver_member.clone(), entry));
            }
        }
        if resolved.is_empty() {
            if let ExpressionKind::As { expression, .. } = &object.kind {
                self.check_member_access(expression, member, span, allow_index_signature);
            } else if self.should_report_missing_receiver_member(
                &receiver,
                member,
                allow_index_signature,
            ) {
                self.report_missing_receiver_member(&receiver, member, span);
            }
            return;
        }

        for (receiver_member, (owner, member_is_static, access)) in resolved {
            if receiver_member.is_static && !member_is_static {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "instance-member-on-class",
                    format!(
                        "instance member `{}` cannot be accessed on the class constructor `{}`",
                        display_member_name(&owner, member),
                        receiver_member.class_name
                    ),
                ));
                continue;
            }
            if !receiver_member.is_static && member_is_static {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "static-member-on-instance",
                    format!(
                        "static member `{}` must be accessed on the class constructor `{}`",
                        display_member_name(&owner, member),
                        receiver_member.class_name
                    ),
                ));
                continue;
            }

            let current = self.class_context().map(|context| context.name.clone());
            match access {
                MemberAccess::Public => {}
                MemberAccess::Private => {
                    if current.as_deref() != Some(owner.as_str()) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            span,
                            "private-member-access",
                            format!(
                                "private member `{}` is only accessible inside class `{owner}`",
                                display_member_name(&owner, member)
                            ),
                        ));
                    }
                }
                MemberAccess::Protected => {
                    let Some(current) = current else {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            span,
                            "protected-member-access",
                            format!(
                                "protected member `{}` is only accessible inside class `{owner}` or its subclasses",
                                display_member_name(&owner, member)
                            ),
                        ));
                        continue;
                    };
                    if !self.class_derives_from(&current, &owner) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            span,
                            "protected-member-access",
                            format!(
                                "protected member `{}` is only accessible inside class `{owner}` or its subclasses",
                                display_member_name(&owner, member)
                            ),
                        ));
                        continue;
                    }
                    if let Some(instance_class) = &receiver_member.instance_class {
                        if !self.class_derives_from(instance_class, &current) {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                span,
                                "protected-member-access",
                                format!(
                                    "protected member `{}` cannot be accessed through an instance of `{instance_class}` inside class `{current}`",
                                    display_member_name(&owner, member)
                                ),
                            ));
                        }
                    }
                }
            }
        }
    }

    pub(in crate::resolve) fn should_report_missing_receiver_member(
        &mut self,
        receiver: &KnownReceiver,
        member: &str,
        allow_index_signature: bool,
    ) -> bool {
        if receiver.is_intersection || matches!(member, "prototype" | "__proto__") {
            return false;
        }
        let Some(named) = receiver.single() else {
            return false;
        };
        let class_name = named.class_name.clone();
        if !self.classes.contains_key(&class_name) {
            return false;
        }
        if self.nominal_receiver_has_unresolved_bases(&class_name, &mut HashSet::new()) {
            return false;
        }
        if allow_index_signature && !named.is_static {
            let key_type = self.intern_type(StaticType::Literal(StaticLiteral::String(
                member.to_owned(),
            )));
            let is_interface = self.interfaces.contains_key(&class_name);
            if self
                .named_index_signature_type(
                    &class_name,
                    &named.class_arguments,
                    key_type,
                    is_interface,
                    &mut HashSet::new(),
                )
                .is_some()
            {
                return false;
            }
        }
        if self.nominal_receiver_has_interface_member(
            &class_name,
            member,
            named.is_static,
            &mut HashSet::new(),
        ) {
            return false;
        }
        !self.nominal_receiver_has_standard_member(
            &class_name,
            member,
            named.is_static,
            &mut HashSet::new(),
        )
    }

    pub(in crate::resolve) fn nominal_receiver_has_unresolved_bases(
        &self,
        name: &str,
        visited: &mut HashSet<String>,
    ) -> bool {
        if !visited.insert(name.to_owned()) {
            return false;
        }
        let Some(info) = self.classes.get(name) else {
            return true;
        };
        for base in &info.bases {
            let base_name = self.canonical_type_name(base).unwrap_or(base);
            if self.classes.contains_key(base_name) {
                if self.nominal_receiver_has_unresolved_bases(base_name, visited) {
                    return true;
                }
                continue;
            }
            let standard_base =
                stdlib::type_contract(base).or_else(|| stdlib::type_contract(base_name));
            if standard_base.is_none() {
                return true;
            }
        }
        for implemented in &info.implemented_interface_types {
            let Some(interface_name) = self.canonical_type_node_name(implemented) else {
                return true;
            };
            if self.classes.contains_key(&interface_name) {
                if self.nominal_receiver_has_unresolved_bases(&interface_name, visited) {
                    return true;
                }
                continue;
            }
            if stdlib::type_contract(&interface_name).is_none() {
                return true;
            }
        }
        false
    }

    pub(in crate::resolve) fn nominal_receiver_has_interface_member(
        &self,
        class_name: &str,
        member: &str,
        is_static: bool,
        visited: &mut HashSet<String>,
    ) -> bool {
        if !visited.insert(class_name.to_owned()) {
            return false;
        }
        let Some(info) = self.classes.get(class_name) else {
            return false;
        };
        let implemented_interface_member = info
            .implemented_interface_types
            .iter()
            .filter_map(|type_node| self.canonical_type_node_name(type_node))
            .chain(info.implemented_interfaces.iter().cloned())
            .any(|interface| self.interface_contract_has_member(&interface, member, is_static));
        if implemented_interface_member {
            return true;
        }
        info.bases.iter().any(|base| {
            self.classes.contains_key(base)
                && self.nominal_receiver_has_interface_member(base, member, is_static, visited)
        })
    }

    pub(in crate::resolve) fn interface_contract_has_member(
        &self,
        interface_name: &str,
        member: &str,
        is_static: bool,
    ) -> bool {
        let mut pending = vec![interface_name.to_owned()];
        let mut visited = HashSet::new();
        while let Some(interface_name) = pending.pop() {
            if !visited.insert(interface_name.clone()) {
                continue;
            }
            let Some(contract) = self.interfaces.get(&interface_name) else {
                continue;
            };
            let found = !is_static
                && (contract.default_methods.contains_key(member)
                    || contract.default_properties.contains_key(member));
            if found {
                return true;
            }
            pending.extend(
                contract
                    .base_types
                    .iter()
                    .filter_map(|base| self.canonical_type_node_name(base)),
            );
            pending.extend(contract.bases.iter().cloned());
        }
        false
    }

    pub(in crate::resolve) fn nominal_receiver_has_standard_member(
        &self,
        name: &str,
        member: &str,
        is_static: bool,
        visited: &mut HashSet<String>,
    ) -> bool {
        if !visited.insert(name.to_owned()) {
            return false;
        }
        let Some(info) = self.classes.get(name) else {
            return false;
        };
        if info.implemented_std_interfaces.iter().any(|interface| {
            stdlib::type_contract(interface).is_some_and(|contract| {
                stdlib::contract_member(contract, member, is_static).is_some()
            })
        }) {
            return true;
        }
        for base in &info.bases {
            if self.classes.contains_key(base) {
                if self.nominal_receiver_has_standard_member(base, member, is_static, visited) {
                    return true;
                }
                continue;
            }
            let standard_base = stdlib::type_contract(base).or_else(|| {
                self.canonical_type_name(base)
                    .and_then(stdlib::type_contract)
            });
            if standard_base.is_some_and(|contract| {
                stdlib::contract_member(contract, member, is_static).is_some()
            }) {
                return true;
            }
        }
        false
    }

    pub(in crate::resolve) fn report_missing_receiver_member(
        &mut self,
        receiver: &KnownReceiver,
        member: &str,
        span: Span,
    ) {
        let Some(named) = receiver.single() else {
            return;
        };
        let owner_kind = if self.interfaces.contains_key(&named.class_name) {
            "interface"
        } else {
            "class"
        };
        let member_kind = if named.is_static {
            "static member"
        } else {
            "member"
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "member-not-found",
            format!(
                "{owner_kind} `{}` has no {member_kind} `{member}`",
                named.class_name
            ),
        ));
    }

    pub(in crate::resolve) fn check_implicit_super_constructor_access(
        &mut self,
        class_name: &str,
        extends: Option<&ClassHeritage>,
        span: Span,
    ) {
        let Some(base) = extends.and_then(|heritage| match heritage {
            ClassHeritage::Type(type_node) => self.canonical_type_node_name(type_node),
            ClassHeritage::Expression(expression) => {
                direct_identifier(expression).map(|identifier| identifier.name.clone())
            }
        }) else {
            return;
        };
        let current = if class_name.is_empty() {
            base.as_str()
        } else {
            class_name
        };
        self.check_constructor_access_in_context(&base, true, Some(current), span);
    }

    pub(in crate::resolve) fn check_constructor_access(
        &mut self,
        class_name: &str,
        is_super: bool,
        span: Span,
    ) {
        let current = self.class_context().map(|context| context.name.clone());
        self.check_constructor_access_in_context(class_name, is_super, current.as_deref(), span);
    }

    pub(in crate::resolve) fn check_constructor_access_in_context(
        &mut self,
        class_name: &str,
        is_super: bool,
        current: Option<&str>,
        span: Span,
    ) {
        let Some(info) = self.classes.get(class_name) else {
            return;
        };
        let is_abstract = info.is_abstract;
        let access = info.constructor_access.unwrap_or(MemberAccess::Public);
        if is_abstract && !is_super {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "abstract-class-instantiation",
                format!("cannot instantiate abstract class `{class_name}`"),
            ));
            return;
        }
        if access == MemberAccess::Public {
            return;
        }

        let allowed = if is_super {
            access == MemberAccess::Protected
                && current.is_some_and(|current| self.class_derives_from(current, class_name))
        } else {
            current == Some(class_name)
        };
        if allowed {
            return;
        }
        let label = match access {
            MemberAccess::Private => "private",
            MemberAccess::Protected => "protected",
            MemberAccess::Public => return,
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "inaccessible-constructor",
            format!("{label} constructor of class `{class_name}` is not accessible here"),
        ));
    }

    pub(in crate::resolve) fn check_super_constructor_access(&mut self, span: Span) {
        let Some(context) = self.class_context() else {
            return;
        };
        let Some(info) = self.classes.get(&context.name) else {
            return;
        };
        let Some(base) = info.bases.first() else {
            return;
        };
        if !context.is_constructor || context.is_static {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "super-call-outside-constructor",
                "`super()` is only allowed inside the constructor of a derived class",
            ));
            return;
        }
        let base = base.clone();
        self.check_constructor_access(&base, true, span);
    }
}
