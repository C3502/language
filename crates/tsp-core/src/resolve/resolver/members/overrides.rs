//! Resolver members: overrides.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn prelude_class_for_type_node(
        &self,
        type_node: &TypeNode,
    ) -> Option<&'static str> {
        if !type_node_arguments(type_node).is_empty() {
            return None;
        }
        std_prelude_class_name(&self.canonical_type_node_name(type_node)?)
    }

    pub(in crate::resolve) fn report_missing_match_members(
        &mut self,
        domain: &MatchDomain,
        covered: &HashSet<String>,
        payload_missing: &HashMap<String, Vec<String>>,
        catch_all: bool,
        uncertain: bool,
        span: Span,
    ) {
        if catch_all
            || (uncertain && matches!(domain, MatchDomain::Boolean | MatchDomain::Enum { .. }))
        {
            return;
        }
        let (prefix, missing) = match domain {
            MatchDomain::Empty => return,
            MatchDomain::Values(values) => {
                let missing = values
                    .iter()
                    .filter(|value| !covered.contains(value.as_str()))
                    .map(|value| display_match_value(value))
                    .collect::<Vec<_>>();
                ("", missing)
            }
            MatchDomain::Types(members) => {
                let missing = members
                    .iter()
                    .filter(|member| !covered.contains(member.as_str()))
                    .cloned()
                    .collect::<Vec<_>>();
                ("", missing)
            }
            MatchDomain::Boolean => {
                let mut missing = Vec::new();
                if !covered.contains("true") {
                    missing.push("true".to_owned());
                }
                if !covered.contains("false") {
                    missing.push("false".to_owned());
                }
                ("", missing)
            }
            MatchDomain::Enum { name, members } => {
                let missing = members
                    .iter()
                    .filter(|member| !covered.contains(member.as_str()))
                    .map(|member| {
                        payload_missing.get(member).map_or_else(
                            || member.clone(),
                            |values| {
                                if values.is_empty() {
                                    member.clone()
                                } else {
                                    format!("{member}({})", values.join(" | "))
                                }
                            },
                        )
                    })
                    .collect::<Vec<_>>();
                (name.as_str(), missing)
            }
            MatchDomain::Tuple { .. } => {
                let missing = payload_missing
                    .get("tuple")
                    .into_iter()
                    .flatten()
                    .map(|values| format!("[{values}]"))
                    .collect::<Vec<_>>();
                ("", missing)
            }
            MatchDomain::Open { label } => {
                self.diagnostics.push(Diagnostic::error_with_code(
                    span,
                    "non-exhaustive-match",
                    format!(
                        "match over open type `{label}` is not exhaustive; add an unguarded catch-all arm"
                    ),
                ));
                return;
            }
        };
        if missing.is_empty() {
            return;
        }
        let mut missing = missing;
        missing.sort();
        let missing = missing
            .into_iter()
            .map(|member| {
                if prefix.is_empty() {
                    format!("`{member}`")
                } else {
                    format!("`{prefix}.{member}`")
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "non-exhaustive-match",
            format!("match is not exhaustive; missing {missing}"),
        ));
    }

    pub(in crate::resolve) fn override_target(
        &self,
        class_name: &str,
        member: &str,
        is_static: bool,
    ) -> OverrideLookup {
        let Some(info) = self.classes.get(class_name) else {
            return OverrideLookup::Unknown;
        };
        if info.bases.is_empty() {
            return OverrideLookup::NotFound;
        }

        let mut pending = info.bases.clone();
        let mut visited = HashSet::new();
        let mut saw_known_base = false;
        let mut unknown_member = false;
        let mut wrong_static = false;
        while let Some(base) = pending.pop() {
            if !visited.insert(base.clone()) {
                continue;
            }
            let Some(base_info) = self.classes.get(&base) else {
                continue;
            };
            saw_known_base = true;
            let same = if is_static {
                &base_info.static_members
            } else {
                &base_info.instance_members
            };
            let opposite = if is_static {
                &base_info.instance_members
            } else {
                &base_info.static_members
            };
            if same.contains(member) {
                let Some(contract) = self.declared_class_member_contract(&base, member, is_static)
                else {
                    unknown_member = true;
                    pending.extend(base_info.bases.iter().cloned());
                    continue;
                };
                let access = if is_static {
                    base_info.static_access.get(member)
                } else {
                    base_info.instance_access.get(member)
                }
                .copied()
                .unwrap_or(MemberAccess::Public);
                return OverrideLookup::Found(OverrideMember {
                    owner: base,
                    contract,
                    access,
                });
            }
            if opposite.contains(member) {
                wrong_static = true;
            }
            pending.extend(base_info.bases.iter().cloned());
        }

        if unknown_member {
            OverrideLookup::Unknown
        } else if wrong_static {
            OverrideLookup::StaticMismatch
        } else if saw_known_base {
            OverrideLookup::NotFound
        } else {
            OverrideLookup::Unknown
        }
    }

    pub(in crate::resolve) fn check_member_overrides(
        &mut self,
        class_name: &str,
        members: &[ClassMember],
        instance: usize,
        constructor: Option<usize>,
    ) {
        let mut checked = HashSet::new();
        for member in members {
            let (name, is_static, access) = match &member.kind {
                ClassMemberKind::Field(field) if field.modifiers.is_override => (
                    member_name_key(&field.name),
                    field.modifiers.is_static,
                    MemberAccess::from_modifier(field.modifiers.access),
                ),
                ClassMemberKind::Method(method) if method.modifiers.is_override => (
                    member_name_key(&method.name),
                    method.modifiers.is_static,
                    MemberAccess::from_modifier(method.modifiers.access),
                ),
                ClassMemberKind::Getter(accessor) | ClassMemberKind::Setter(accessor)
                    if accessor.modifiers.is_override =>
                {
                    (
                        member_name_key(&accessor.name),
                        accessor.modifiers.is_static,
                        MemberAccess::from_modifier(accessor.modifiers.access),
                    )
                }
                _ => continue,
            };
            let Some(name) = name else {
                continue;
            };
            if !checked.insert((name.clone(), is_static)) {
                continue;
            }
            self.scopes.last_mut().expect("class scope").receiver = if is_static {
                constructor
            } else {
                Some(instance)
            };
            match self.override_target(class_name, &name, is_static) {
                OverrideLookup::Unknown => {}
                OverrideLookup::Found(target) => {
                    let member_label = display_member_name(class_name, &name);
                    let base_label = display_member_name(&target.owner, &name);
                    if Self::access_is_tighter(target.access, access) {
                        self.diagnostics.push(Diagnostic::error_with_code(
                            member.span,
                            "override-access-tightened",
                            format!(
                                "`override` member `{member_label}` cannot use stricter access than base member `{base_label}`"
                            ),
                        ));
                        continue;
                    }
                    let Some(current) =
                        self.declared_class_member_contract(class_name, &name, is_static)
                    else {
                        continue;
                    };
                    match (target.contract, current) {
                        (
                            ClassMemberContract::Property(base_property),
                            ClassMemberContract::Property(current_property),
                        ) => {
                            self.check_override_property_contract(
                                &member_label,
                                member.span,
                                &base_property,
                                &current_property,
                                &base_label,
                            );
                        }
                        (
                            ClassMemberContract::Method(base_methods),
                            ClassMemberContract::Method(current_methods),
                        ) => {
                            match self
                                .override_method_contract_status(&base_methods, &current_methods)
                            {
                                OverrideContractStatus::Compatible
                                | OverrideContractStatus::Unknown => {}
                                OverrideContractStatus::GenericMismatch => {
                                    self.diagnostics.push(Diagnostic::error_with_code(
                                        member.span,
                                        "override-generic-signature",
                                        format!(
                                            "`override` method `{member_label}` has generic parameters incompatible with base method `{base_label}`"
                                        ),
                                    ));
                                }
                                OverrideContractStatus::SignatureMismatch => {
                                    self.diagnostics.push(Diagnostic::error_with_code(
                                        member.span,
                                        "override-method-signature",
                                        format!(
                                            "`override` method `{member_label}` is not compatible with base method `{base_label}`"
                                        ),
                                    ));
                                }
                            }
                        }
                        (base_contract, current_contract) => {
                            self.diagnostics.push(Diagnostic::error_with_code(
                                member.span,
                                "override-member-kind",
                                format!(
                                    "`override` member `{member_label}` is a {}, but base member `{base_label}` is a {}",
                                    Self::class_member_contract_kind(&current_contract),
                                    Self::class_member_contract_kind(&base_contract)
                                ),
                            ));
                        }
                    }
                }
                OverrideLookup::NotFound => {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        member.span,
                        "override-member-not-found",
                        format!(
                            "`override` member `{}` does not exist on a base class",
                            display_member_name(class_name, &name)
                        ),
                    ));
                }
                OverrideLookup::StaticMismatch => {
                    self.diagnostics.push(Diagnostic::error_with_code(
                        member.span,
                        "override-static-mismatch",
                        format!(
                            "`override` member `{}` must use the same static or instance placement as its base member",
                            display_member_name(class_name, &name)
                        ),
                    ));
                }
            }
        }
    }

    pub(in crate::resolve) fn declared_class_member_contract(
        &self,
        class_name: &str,
        member: &str,
        is_static: bool,
    ) -> Option<ClassMemberContract> {
        let info = self.classes.get(class_name)?;
        let properties = if is_static {
            &info.static_properties
        } else {
            &info.instance_properties
        };
        if let Some(property) = properties.get(member) {
            return Some(ClassMemberContract::Property(Box::new(property.clone())));
        }
        let methods = if is_static {
            &info.static_methods
        } else {
            &info.instance_methods
        };
        methods
            .get(member)
            .cloned()
            .map(ClassMemberContract::Method)
    }

    pub(in crate::resolve) fn access_is_tighter(base: MemberAccess, current: MemberAccess) -> bool {
        match base {
            MemberAccess::Public => !current.is_public(),
            MemberAccess::Protected => current == MemberAccess::Private,
            MemberAccess::Private => false,
        }
    }

    pub(in crate::resolve) fn class_member_contract_kind(
        contract: &ClassMemberContract,
    ) -> &'static str {
        match contract {
            ClassMemberContract::Property(_) => "property",
            ClassMemberContract::Method(_) => "method",
        }
    }

    pub(in crate::resolve) fn check_override_property_contract(
        &mut self,
        member_label: &str,
        span: Span,
        base_property: &PropertyContract,
        current_property: &PropertyContract,
        base_label: &str,
    ) {
        if !base_property.optional && current_property.optional {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "override-property-optionality",
                format!(
                    "`override` member `{member_label}` cannot make required base member `{base_label}` optional"
                ),
            ));
            return;
        }
        if !base_property.readonly && current_property.readonly {
            self.diagnostics.push(Diagnostic::error_with_code(
                span,
                "override-property-readonly",
                format!(
                    "`override` member `{member_label}` cannot add `readonly` to mutable base member `{base_label}`"
                ),
            ));
            return;
        }

        let Some(base_type) = self.property_contract_static_type(base_property, &HashMap::new())
        else {
            return;
        };
        let Some(current_type) =
            self.property_contract_static_type(current_property, &HashMap::new())
        else {
            return;
        };
        if self.static_types_compatible(base_type, current_type) {
            return;
        }
        self.diagnostics.push(Diagnostic::error_with_code(
            span,
            "override-property-type",
            format!(
                "`override` member `{member_label}` has type `{}`, which is not compatible with base member `{base_label}` type `{}`",
                self.display_static_type(current_type),
                self.display_static_type(base_type)
            ),
        ));
    }

    pub(in crate::resolve) fn property_contract_static_type(
        &mut self,
        property: &PropertyContract,
        substitutions: &HashMap<String, usize>,
    ) -> Option<usize> {
        if let Some(annotation) = &property.type_node {
            return self.static_type_for_annotation_inner(
                annotation,
                substitutions,
                &mut HashSet::new(),
            );
        }
        let inferred = self.static_type_for_expression(property.initializer.as_ref()?)?;
        Some(if property.readonly {
            inferred
        } else {
            self.widen_literal_type(inferred)
        })
    }

    pub(in crate::resolve) fn override_method_contract_status(
        &mut self,
        base_methods: &[CallableContract],
        current_methods: &[CallableContract],
    ) -> OverrideContractStatus {
        let mut any_base = false;
        let mut generic_unknown = false;
        let mut signature_unknown = false;
        for base_method in base_methods {
            any_base = true;
            let mut generic_compatible = false;
            let mut base_generic_unknown = false;
            for current_method in current_methods {
                match self.generic_contract_compatibility(base_method, current_method) {
                    ContractCompatibility::Compatible => generic_compatible = true,
                    ContractCompatibility::Unknown => base_generic_unknown = true,
                    ContractCompatibility::Mismatch => {}
                }
            }
            if !generic_compatible {
                if base_generic_unknown {
                    generic_unknown = true;
                    continue;
                }
                return OverrideContractStatus::GenericMismatch;
            }

            let mut signature_compatible = false;
            let mut base_signature_unknown = false;
            for current_method in current_methods {
                if self.generic_contract_compatibility(base_method, current_method)
                    == ContractCompatibility::Mismatch
                {
                    continue;
                }
                match self.callable_contract_compatibility(
                    base_method,
                    current_method,
                    &HashMap::new(),
                ) {
                    ContractCompatibility::Compatible => signature_compatible = true,
                    ContractCompatibility::Unknown => base_signature_unknown = true,
                    ContractCompatibility::Mismatch => {}
                }
            }
            if !signature_compatible {
                if base_signature_unknown {
                    signature_unknown = true;
                } else {
                    return OverrideContractStatus::SignatureMismatch;
                }
            }
        }

        if !any_base || generic_unknown || signature_unknown {
            OverrideContractStatus::Unknown
        } else {
            OverrideContractStatus::Compatible
        }
    }

    pub(in crate::resolve) fn generic_contract_compatibility(
        &mut self,
        base: &CallableContract,
        current: &CallableContract,
    ) -> ContractCompatibility {
        self.generic_contract_compatibility_with_substitutions(base, &HashMap::new(), current)
    }

    pub(in crate::resolve) fn generic_contract_compatibility_with_substitutions(
        &mut self,
        base: &CallableContract,
        base_substitutions: &HashMap<String, usize>,
        current: &CallableContract,
    ) -> ContractCompatibility {
        if base.type_parameters.len() != current.type_parameters.len() {
            return ContractCompatibility::Mismatch;
        }
        let mut unknown = false;
        for (base_parameter, current_parameter) in
            base.type_parameters.iter().zip(&current.type_parameters)
        {
            match (&base_parameter.constraint, &current_parameter.constraint) {
                (None, None) => {}
                (None, Some(_)) => return ContractCompatibility::Mismatch,
                (Some(_), None) => {}
                (Some(base_constraint), Some(current_constraint)) => {
                    let base_type = self.static_type_for_annotation_inner(
                        base_constraint,
                        base_substitutions,
                        &mut HashSet::new(),
                    );
                    let current_type = self.static_type_for_annotation(current_constraint);
                    match (base_type, current_type) {
                        (Some(base_type), Some(current_type))
                            if !self.static_types_compatible(current_type, base_type) =>
                        {
                            return ContractCompatibility::Mismatch;
                        }
                        (Some(_), Some(_)) => {}
                        _ => {
                            if alpha_normalized_type_key_for_parameters(
                                base_constraint,
                                &base.type_parameters,
                            ) != alpha_normalized_type_key_for_parameters(
                                current_constraint,
                                &current.type_parameters,
                            ) {
                                unknown = true;
                            }
                        }
                    }
                }
            }

            match (&base_parameter.default, &current_parameter.default) {
                (None, _) => {}
                (Some(_), None) => return ContractCompatibility::Mismatch,
                (Some(base_default), Some(current_default)) => {
                    let base_type = self.static_type_for_annotation_inner(
                        base_default,
                        base_substitutions,
                        &mut HashSet::new(),
                    );
                    let current_type = self.static_type_for_annotation(current_default);
                    let compatible = match (base_type, current_type) {
                        (Some(base_type), Some(current_type)) => {
                            self.static_types_compatible(base_type, current_type)
                                && self.static_types_compatible(current_type, base_type)
                        }
                        _ => {
                            alpha_normalized_type_key_for_parameters(
                                base_default,
                                &base.type_parameters,
                            ) == alpha_normalized_type_key_for_parameters(
                                current_default,
                                &current.type_parameters,
                            )
                        }
                    };
                    if !compatible {
                        unknown = true;
                    }
                }
            }
        }
        if unknown {
            ContractCompatibility::Unknown
        } else {
            ContractCompatibility::Compatible
        }
    }
}
