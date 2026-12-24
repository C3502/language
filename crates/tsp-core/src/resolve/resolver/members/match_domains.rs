//! Resolver members: match domains.

use super::*;

impl Resolver {
    pub(in crate::resolve) fn runtime_match_domain_for_static_type(
        &self,
        type_id: usize,
    ) -> Option<MatchDomain> {
        if let Some(key) = self.types.get(type_id).and_then(open_scalar_match_key) {
            return Some(MatchDomain::Values(HashSet::from([key.to_owned()])));
        }
        self.match_domain_for_static_type(type_id, false)
    }

    pub(in crate::resolve) fn match_domain_for_static_type(
        &self,
        type_id: usize,
        open_unsupported: bool,
    ) -> Option<MatchDomain> {
        let Some(static_type) = self.types.get(type_id) else {
            return Some(MatchDomain::Open {
                label: self.display_static_type(type_id),
            });
        };
        if open_unsupported
            && matches!(
                static_type,
                StaticType::Tuple(_) | StaticType::ReadonlyTuple(_)
            )
        {
            return Some(MatchDomain::Open {
                label: self.display_static_type(type_id),
            });
        }
        match static_type {
            StaticType::Never => Some(MatchDomain::Empty),
            StaticType::Boolean => Some(MatchDomain::Boolean),
            StaticType::Literal(
                literal @ (StaticLiteral::Boolean(_)
                | StaticLiteral::Int(_)
                | StaticLiteral::String(_)
                | StaticLiteral::Float(_)),
            ) if !open_unsupported => Some(MatchDomain::Values(HashSet::from([
                static_literal_match_value(literal),
            ]))),
            StaticType::Literal(StaticLiteral::Boolean(_)) => Some(MatchDomain::Boolean),
            StaticType::Enum(name)
            | StaticType::GenericEnum { name, .. }
            | StaticType::EnumMember {
                enum_name: name, ..
            } => {
                let canonical = self
                    .canonical_enum_type_name(name)
                    .unwrap_or_else(|| name.clone());
                self.enums.get(&canonical).map_or_else(
                    || {
                        open_unsupported.then(|| MatchDomain::Open {
                            label: self.display_static_type(type_id),
                        })
                    },
                    |info| {
                        Some(MatchDomain::Enum {
                            name: canonical,
                            members: info.members.clone(),
                        })
                    },
                )
            }
            StaticType::Union(members) => {
                if open_unsupported {
                    let labels = members
                        .iter()
                        .map(|member| {
                            self.types
                                .get(*member)
                                .and_then(prelude_type_match_label)
                                .map(str::to_owned)
                        })
                        .collect::<Option<HashSet<_>>>();
                    if let Some(labels) = labels.filter(|labels| !labels.is_empty()) {
                        return Some(MatchDomain::Types(labels));
                    }
                }
                let mut domain = MatchDomain::Empty;
                for member in members {
                    let member_domain = if open_unsupported {
                        self.match_domain_for_static_type(*member, true)?
                    } else {
                        self.runtime_match_domain_for_static_type(*member)?
                    };
                    domain = match merge_match_domains(domain, member_domain) {
                        Some(next) => next,
                        None => {
                            return Some(MatchDomain::Open {
                                label: self.display_static_type(type_id),
                            });
                        }
                    };
                }
                Some(domain)
            }
            StaticType::Tuple(elements) | StaticType::ReadonlyTuple(elements) => {
                let mut element_domains = Vec::with_capacity(elements.len());
                for element in elements {
                    element_domains.push(self.tuple_element_match_domain(*element));
                }
                let mut finite_combinations = 1usize;
                for element_domain in &element_domains {
                    match structured_match_domain_size(element_domain) {
                        Some(0) => return Some(MatchDomain::Empty),
                        Some(size) => {
                            finite_combinations = finite_combinations.saturating_mul(size);
                            if finite_combinations > 256 {
                                return Some(MatchDomain::Open {
                                    label: self.display_static_type(type_id),
                                });
                            }
                        }
                        None => {}
                    }
                }
                Some(MatchDomain::Tuple {
                    elements: element_domains,
                })
            }
            _ => Some(MatchDomain::Open {
                label: self.display_static_type(type_id),
            }),
        }
    }

    pub(in crate::resolve) fn tuple_element_match_domain(&self, type_id: usize) -> MatchDomain {
        let Some(static_type) = self.types.get(type_id) else {
            return MatchDomain::Open {
                label: self.display_static_type(type_id),
            };
        };
        match static_type {
            StaticType::Literal(StaticLiteral::Boolean(_)) => MatchDomain::Boolean,
            StaticType::Literal(literal) => {
                MatchDomain::Values(HashSet::from([static_literal_match_value(literal)]))
            }
            StaticType::Null => MatchDomain::Values(HashSet::from(["null".to_owned()])),
            StaticType::Undefined => MatchDomain::Values(HashSet::from(["undefined".to_owned()])),
            StaticType::Union(members) => {
                let mut domain = MatchDomain::Empty;
                for member in members {
                    let member_domain = match self.tuple_element_match_domain(*member) {
                        MatchDomain::Open { label } => {
                            MatchDomain::Values(HashSet::from([open_match_value(&label)]))
                        }
                        domain => domain,
                    };
                    domain = match merge_match_domains(domain, member_domain) {
                        Some(next) => next,
                        None => {
                            return MatchDomain::Open {
                                label: self.display_static_type(type_id),
                            };
                        }
                    };
                }
                domain
            }
            _ => self
                .match_domain_for_static_type(type_id, false)
                .unwrap_or_else(|| MatchDomain::Open {
                    label: self.display_static_type(type_id),
                }),
        }
    }

    pub(in crate::resolve) fn check_match_exhaustiveness(
        &mut self,
        match_expression: &MatchExpression,
    ) {
        let subject = self
            .static_type_for_expression(&match_expression.subject)
            .unwrap_or_else(|| self.intern_type(StaticType::Unknown));
        let domain = self
            .runtime_match_domain_for_static_type(subject)
            .unwrap_or_else(|| MatchDomain::Open {
                label: self.display_static_type(subject),
            });
        let mut covered = HashSet::new();
        let mut covered_enum_values = HashSet::new();
        let mut payload_missing = HashMap::new();
        let mut catch_all = false;
        let mut uncertain = false;
        for arm in &match_expression.arms {
            if catch_all {
                self.diagnostics.push(Diagnostic::error_with_code(
                    arm.pattern.span,
                    "unreachable-match-arm",
                    "match arm is already covered by earlier unguarded patterns",
                ));
                continue;
            }
            let mut arm_values = HashSet::new();
            self.check_pattern_alternatives(
                &arm.pattern,
                subject,
                &domain,
                &covered_enum_values,
                &mut arm_values,
            );
            if arm.guard.is_some() {
                continue;
            }
            covered_enum_values.extend(arm_values);
            if self.pattern_covers_whole_subject(&arm.pattern, subject) {
                catch_all = true;
                continue;
            }
            collect_runtime_pattern_coverage(
                self,
                &arm.pattern,
                &domain,
                &mut covered,
                &mut catch_all,
                &mut uncertain,
            );
        }
        if matches!(domain, MatchDomain::Open { .. } | MatchDomain::Tuple { .. }) {
            if !catch_all {
                self.check_structured_match(subject, match_expression);
            }
            return;
        }
        if let MatchDomain::Enum { name, members } = &domain {
            let members = members.clone();
            let name = name.clone();
            for member in members {
                if covered.contains(&member) {
                    continue;
                }
                if let Some(missing) = self.missing_enum_payload_labels(
                    &match_expression.arms,
                    subject,
                    &name,
                    &member,
                ) {
                    if missing.is_empty() {
                        covered.insert(member);
                    } else {
                        payload_missing.insert(member, missing);
                    }
                }
            }
        }
        self.report_missing_match_members(
            &domain,
            &covered,
            &payload_missing,
            catch_all,
            false,
            match_expression.span,
        );
    }

    pub(in crate::resolve) fn runtime_match_value_satisfies_type(
        &self,
        value: &str,
        type_id: usize,
    ) -> bool {
        let Some(static_type) = self.types.get(type_id) else {
            return false;
        };
        match static_type {
            StaticType::Unknown => true,
            StaticType::Literal(literal) => static_literal_match_value(literal) == value,
            StaticType::Boolean => match_value_key_covers("bool:*", value),
            StaticType::Union(members) => members
                .iter()
                .any(|member| self.runtime_match_value_satisfies_type(value, *member)),
            StaticType::Intersection(members) => members
                .iter()
                .all(|member| self.runtime_match_value_satisfies_type(value, *member)),
            _ => open_scalar_match_key(static_type)
                .is_some_and(|key| match_value_key_covers(key, value)),
        }
    }

    pub(in crate::resolve) fn check_type_match_exhaustiveness(
        &mut self,
        match_expression: &TypeMatchExpression,
    ) {
        let (domain, subject_type) =
            match self.static_type_for_annotation(&match_expression.subject) {
                Some(subject_type) => (
                    self.match_domain_for_static_type(subject_type, true)
                        .expect("type-level match domains are always checkable"),
                    subject_type,
                ),
                None => (
                    MatchDomain::Open {
                        label: type_node_label(&match_expression.subject),
                    },
                    usize::MAX,
                ),
            };
        self.check_type_match_exhaustiveness_for_domain(match_expression, domain, subject_type);
    }

    pub(in crate::resolve) fn check_type_match_exhaustiveness_for_domain(
        &mut self,
        match_expression: &TypeMatchExpression,
        domain: MatchDomain,
        subject_type: usize,
    ) {
        if !self.reported_type_match_instances.insert((
            match_expression.span.start,
            match_expression.span.end,
            subject_type,
        )) {
            return;
        }
        let mut covered = HashSet::new();
        let mut catch_all = false;
        let mut uncertain = false;
        for arm in &match_expression.arms {
            if arm.guard.is_some() {
                continue;
            }
            collect_type_pattern_coverage(
                self,
                &arm.pattern,
                &domain,
                &mut covered,
                &mut catch_all,
                &mut uncertain,
            );
        }
        self.report_missing_match_members(
            &domain,
            &covered,
            &HashMap::new(),
            catch_all,
            uncertain,
            match_expression.span,
        );
    }
}
