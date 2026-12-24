//! Resolver statement submodule.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn declare_catch_binding(&mut self, identifier: &Identifier) {
        if !self.current_scope_contains(&identifier.name) {
            self.declare(identifier, BindingKind::Const, true);
        }
    }

    pub(in crate::resolve) fn declare_match_pattern_bindings(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Binding(identifier)
            | PatternKind::Type {
                binding: Some(identifier),
                ..
            } => {
                if !self.current_scope_contains(&identifier.name) {
                    self.declare(identifier, BindingKind::Const, true);
                }
            }
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.declare_match_pattern_bindings(alternative);
                }
            }
            PatternKind::Array(array) => {
                for element in &array.elements {
                    self.declare_match_pattern_bindings(element);
                }
            }
            PatternKind::Enum { payload, .. } => {
                if let Some(payload) = payload {
                    for element in payload {
                        self.declare_match_pattern_bindings(element);
                    }
                }
            }
            PatternKind::Rest(inner) => self.declare_match_pattern_bindings(inner),
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_)
            | PatternKind::Type { binding: None, .. } => {}
        }
    }

    pub(in crate::resolve) fn narrow_match_subject_type(
        &mut self,
        subject_type: Option<usize>,
        pattern: &Pattern,
    ) -> Option<usize> {
        match &pattern.kind {
            PatternKind::Type { type_node, .. } => {
                let pattern_type = self.static_type_for_annotation(type_node);
                self.narrow_to_pattern_type(subject_type, pattern_type)
            }
            PatternKind::Or(alternatives) => {
                let narrowed = alternatives
                    .iter()
                    .filter_map(|alternative| {
                        self.narrow_match_subject_type(subject_type, alternative)
                    })
                    .collect::<Vec<_>>();
                if narrowed.is_empty() {
                    subject_type
                } else {
                    Some(self.intern_union(narrowed))
                }
            }
            PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Binding(_)
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_)
            | PatternKind::Array(_)
            | PatternKind::Enum { .. }
            | PatternKind::Rest(_) => subject_type,
        }
    }

    pub(in crate::resolve) fn exclude_match_pattern_type(
        &mut self,
        subject_type: Option<usize>,
        pattern: &Pattern,
    ) -> Option<usize> {
        let subject_type = subject_type?;
        let Some(StaticType::Union(members)) = self.types.get(subject_type).cloned() else {
            return Some(subject_type);
        };
        let remaining = members
            .into_iter()
            .filter(|member| !self.match_pattern_covers_type(pattern, *member))
            .collect::<Vec<_>>();
        Some(self.intern_union(remaining))
    }

    pub(in crate::resolve) fn match_pattern_covers_type(
        &mut self,
        pattern: &Pattern,
        type_id: usize,
    ) -> bool {
        if self.pattern_covers_whole_subject(pattern, type_id) {
            return true;
        }
        let Some(domain) = self.runtime_match_domain_for_static_type(type_id) else {
            return false;
        };
        let mut covered = HashSet::new();
        let mut catch_all = false;
        let mut uncertain = false;
        collect_runtime_pattern_coverage(
            self,
            pattern,
            &domain,
            &mut covered,
            &mut catch_all,
            &mut uncertain,
        );
        catch_all
            || match domain {
                MatchDomain::Boolean => covered.contains("true") && covered.contains("false"),
                MatchDomain::Values(values) => values.is_subset(&covered),
                MatchDomain::Enum { members, .. } => members.is_subset(&covered),
                _ => false,
            }
    }

    pub(in crate::resolve) fn narrow_to_pattern_type(
        &mut self,
        subject_type: Option<usize>,
        pattern_type: Option<usize>,
    ) -> Option<usize> {
        let Some(pattern_type) = pattern_type else {
            return subject_type;
        };
        let Some(subject_type) = subject_type else {
            return Some(pattern_type);
        };
        match self.types.get(subject_type).cloned() {
            Some(StaticType::Unknown) => Some(pattern_type),
            Some(StaticType::Union(members)) => {
                let narrowed = members
                    .into_iter()
                    .filter(|member| self.static_types_compatible(pattern_type, *member))
                    .collect::<Vec<_>>();
                Some(self.intern_union(narrowed))
            }
            _ if self.static_types_compatible(pattern_type, subject_type) => Some(subject_type),
            _ => Some(pattern_type),
        }
    }

    pub(in crate::resolve) fn apply_match_pattern_types(
        &mut self,
        pattern: &Pattern,
        subject_type: Option<usize>,
    ) {
        match &pattern.kind {
            PatternKind::Binding(identifier) => {
                self.set_binding_type(&identifier.name, subject_type);
            }
            PatternKind::Type {
                binding: Some(identifier),
                type_node,
            } => {
                let pattern_type = self.static_type_for_annotation(type_node);
                let binding_type = self.narrow_to_pattern_type(subject_type, pattern_type);
                self.set_binding_type(&identifier.name, binding_type.or(pattern_type));
            }
            PatternKind::Type { binding: None, .. }
            | PatternKind::Wildcard
            | PatternKind::Hole
            | PatternKind::Literal(_)
            | PatternKind::FloatConstant(_) => {}
            PatternKind::Or(alternatives) => {
                for alternative in alternatives {
                    self.apply_match_pattern_types(alternative, subject_type);
                }
                let binding_types = alternatives
                    .iter()
                    .map(|alternative| match_pattern_binding_types(self, alternative, subject_type))
                    .collect::<Vec<_>>();
                let names = match_pattern_binding_names(pattern);
                for name in names {
                    let types = binding_types
                        .iter()
                        .filter_map(|bindings| bindings.get(name).copied())
                        .collect::<Vec<_>>();
                    if types.is_empty() {
                        continue;
                    }
                    if let Some(common) = self.common_type_for_values(&types) {
                        self.set_binding_type(name, Some(common));
                    } else {
                        self.set_binding_type(name, None);
                        self.diagnostics.push(Diagnostic::error_with_code(
                            alternative_span(alternatives),
                            "pattern-binding-type",
                            format!(
                                "multi-pattern binding `{name}` has no unique common type; add an explicit type annotation"
                            ),
                        ));
                    }
                }
            }
            PatternKind::Array(array) => {
                let tuple_elements =
                    match subject_type.and_then(|type_id| self.types.get(type_id).cloned()) {
                        Some(StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements)) => {
                            Some(elements)
                        }
                        _ => None,
                    };
                let array_element =
                    match subject_type.and_then(|type_id| self.types.get(type_id).cloned()) {
                        Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                            Some(element)
                        }
                        _ => None,
                    };
                let mut index = 0usize;
                for element in &array.elements {
                    if matches!(element.kind, PatternKind::Rest(_)) {
                        let rest_type = tuple_elements.as_ref().map(|elements| {
                            self.intern_type(StaticType::Tuple(
                                elements.get(index..).unwrap_or_default().to_vec(),
                            ))
                        });
                        self.apply_match_pattern_types(element, rest_type.or(array_element));
                    } else {
                        let element_type = tuple_elements
                            .as_ref()
                            .and_then(|elements| elements.get(index).copied())
                            .or(array_element);
                        self.apply_match_pattern_types(element, element_type);
                        index += 1;
                    }
                }
            }
            PatternKind::Enum {
                name,
                member,
                payload,
            } => {
                if let Some(payload) = payload {
                    let payload_fields = self
                        .enum_key_for_entity_name(name)
                        .and_then(|enum_name| self.enums.get(&enum_name).cloned())
                        .and_then(|info| {
                            info.payload_fields
                                .get(&member.name)
                                .cloned()
                                .map(|fields| {
                                    (fields, info.type_parameters, info.type_parameter_names)
                                })
                        });
                    let substitutions =
                        match subject_type.and_then(|type_id| self.types.get(type_id).cloned()) {
                            Some(StaticType::GenericEnum { arguments, .. }) => payload_fields
                                .as_ref()
                                .map(|(_, _, names)| {
                                    names
                                        .iter()
                                        .cloned()
                                        .zip(arguments.iter().copied())
                                        .collect::<HashMap<_, _>>()
                                })
                                .unwrap_or_default(),
                            _ => HashMap::new(),
                        };
                    for (index, element) in payload.iter().enumerate() {
                        let field_type =
                            payload_fields.as_ref().and_then(|(fields, parameters, _)| {
                                let field = fields.get(index)?;
                                if type_node_has_unresolved_parameter(
                                    field,
                                    parameters,
                                    &substitutions,
                                ) {
                                    None
                                } else {
                                    self.static_type_for_annotation_inner(
                                        field,
                                        &substitutions,
                                        &mut HashSet::new(),
                                    )
                                }
                            });
                        self.apply_match_pattern_types(element, field_type);
                    }
                }
            }
            PatternKind::Rest(inner) => {
                self.apply_match_pattern_types(inner, subject_type);
            }
        }
    }
}
