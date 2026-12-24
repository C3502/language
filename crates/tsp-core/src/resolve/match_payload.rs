use super::*;
use std::collections::BTreeSet;

// Specialize the pattern matrix one field at a time. Preserving rows keeps
// correlations between sibling fields, including fields of nested variants.
type Row<'a> = Vec<Option<&'a Pattern>>;

enum Shape {
    Scalar(String),
    Variant {
        owner: String,
        member: String,
        fields: Vec<usize>,
        constant: Option<String>,
    },
    Tuple(Vec<usize>),
    Open,
}

impl Shape {
    fn fields(&self) -> &[usize] {
        match self {
            Self::Variant { fields, .. } | Self::Tuple(fields) => fields,
            _ => &[],
        }
    }

    fn label(&self, values: &[String]) -> String {
        match self {
            Self::Scalar(key) => display_match_value(key),
            Self::Variant { member, .. } if values.is_empty() => member.clone(),
            Self::Variant { member, .. } => format!("{member}({})", values.join(", ")),
            Self::Tuple(_) => format!("[{}]", values.join(", ")),
            Self::Open => "_".into(),
        }
    }
}

impl Resolver {
    pub(super) fn check_structured_match(&mut self, subject: usize, expression: &MatchExpression) {
        let rows = expression
            .arms
            .iter()
            .filter(|arm| arm.guard.is_none())
            .map(|arm| vec![Some(&arm.pattern)])
            .collect::<Vec<_>>();
        let mut budget = 4096;
        let message = match self.missing_payload_rows(&[subject], &rows, &mut budget) {
            Some(rows) if rows.is_empty() => return,
            Some(rows) => {
                let subject_name = self.display_static_type(subject);
                let witnesses: BTreeSet<_> = rows.into_iter().flatten().collect();
                let labels = witnesses.into_iter().map(|value| if value == "_" {
                    format!("`{subject_name}`")
                } else { format!("`{value}`") }).collect::<Vec<_>>().join(", ");
                format!("match is not exhaustive; missing {labels}")
            }
            None => "cannot prove match is exhaustive within the pattern analysis budget; add a catch-all arm".into(),
        };
        self.diagnostics.push(Diagnostic::error_with_code(
            expression.span,
            "non-exhaustive-match",
            message,
        ));
    }

    pub(super) fn pattern_covers_whole_subject(
        &mut self,
        pattern: &Pattern,
        subject: usize,
    ) -> bool {
        match &pattern.kind {
            PatternKind::Type { type_node, .. } => {
                let Some(target) = self.static_type_for_annotation(type_node) else {
                    return false;
                };
                if target == subject || matches!(self.types.get(target), Some(StaticType::Unknown))
                {
                    return true;
                }
                match (self.types.get(subject), self.types.get(target)) {
                    (Some(StaticType::TypeParameter { .. }), _) => self
                        .type_parameter_constraints
                        .get(&subject)
                        .is_some_and(|constraint| *constraint == target),
                    (_, Some(StaticType::TypeParameter { .. })) => false,
                    (
                        Some(StaticType::GenericClass { name, arguments }),
                        Some(StaticType::GenericClass {
                            name: target_name,
                            arguments: target_arguments,
                        }),
                    ) if name == target_name => arguments == target_arguments,
                    _ => {
                        self.static_types_compatible(target, subject)
                            && self.static_types_with_parameter_renaming_compatible(
                                target,
                                subject,
                                &HashMap::new(),
                                &mut HashSet::new(),
                            )
                    }
                }
            }
            PatternKind::Array(array) => match self.types.get(subject) {
                Some(StaticType::Array(_) | StaticType::ReadonlyArray(_)) => {
                    matches!(array.elements.as_slice(), [rest] if matches!(&rest.kind, PatternKind::Rest(inner) if pattern_is_irrefutable(inner)))
                }
                _ => false,
            },
            PatternKind::Or(alternatives) => alternatives
                .iter()
                .any(|p| self.pattern_covers_whole_subject(p, subject)),
            _ => pattern_is_irrefutable(pattern),
        }
    }

    pub(super) fn check_pattern_alternatives(
        &mut self,
        pattern: &Pattern,
        subject: usize,
        domain: &MatchDomain,
        covered: &HashSet<(String, String)>,
        arm_values: &mut HashSet<(String, String)>,
    ) {
        if let PatternKind::Or(alternatives) = &pattern.kind {
            for alternative in alternatives {
                self.check_pattern_alternatives(alternative, subject, domain, covered, arm_values);
            }
            return;
        }
        if self.impossible_tuple_length(pattern, subject) {
            self.diagnostics.push(Diagnostic::error_with_code(
                pattern.span,
                "unreachable-match-arm",
                "array pattern cannot match the length of the subject tuple",
            ));
            return;
        }

        let key = match &pattern.kind {
            PatternKind::Enum {
                name,
                member,
                payload: None,
            } => {
                let Some(owner) = self.canonical_enum_type_name(&entity_name_key(name)) else {
                    return;
                };
                let Some(value) = self.enums[&owner].constant_values.get(&member.name) else {
                    return;
                };
                (owner, value.clone())
            }
            PatternKind::Literal(literal) => {
                let MatchDomain::Enum { name, .. } = domain else {
                    return;
                };
                (name.clone(), pattern_literal_match_value(literal))
            }
            _ => return,
        };
        if covered.contains(&key) || !arm_values.insert(key) {
            self.diagnostics.push(Diagnostic::error_with_code(
                pattern.span,
                "duplicate-match-pattern",
                "constant enum value is already covered by an earlier pattern",
            ));
        }
    }

    fn impossible_tuple_length(&self, pattern: &Pattern, subject: usize) -> bool {
        if let PatternKind::Or(alts) = &pattern.kind {
            return alts
                .iter()
                .all(|alt| self.impossible_tuple_length(alt, subject));
        }
        if !matches!(pattern.kind, PatternKind::Array(_)) {
            return false;
        }
        match self.types.get(subject) {
            Some(StaticType::Tuple(fields) | StaticType::ReadonlyTuple(fields)) => {
                self.impossible_tuple_slice(pattern, fields)
            }
            Some(StaticType::Union(members)) => {
                !members.is_empty()
                    && members
                        .iter()
                        .all(|member| self.impossible_tuple_length(pattern, *member))
            }
            _ => false,
        }
    }

    fn impossible_tuple_slice(&self, pattern: &Pattern, fields: &[usize]) -> bool {
        if let PatternKind::Or(alternatives) = &pattern.kind {
            return alternatives
                .iter()
                .all(|alt| self.impossible_tuple_slice(alt, fields));
        }
        let PatternKind::Array(array) = &pattern.kind else {
            return false;
        };
        let (prefix, rest) = match array.elements.split_last() {
            Some((
                Pattern {
                    kind: PatternKind::Rest(inner),
                    ..
                },
                prefix,
            )) => (prefix, Some(inner)),
            _ => (array.elements.as_slice(), None),
        };
        let Some(suffix) = fields.get(prefix.len()..) else {
            return true;
        };
        prefix
            .iter()
            .zip(fields)
            .any(|(item, field)| self.impossible_tuple_length(item, *field))
            || rest.map_or_else(
                || !suffix.is_empty(),
                |rest| self.impossible_tuple_slice(rest, suffix),
            )
    }

    fn enum_field_types(&mut self, subject: usize, owner: &str, member: &str) -> Vec<usize> {
        let info = &self.enums[owner];
        let fields = info.payload_fields.get(member).cloned().unwrap_or_default();
        let substitutions = match self.types.get(subject) {
            Some(StaticType::GenericEnum { arguments, .. }) => info
                .type_parameter_names
                .iter()
                .cloned()
                .zip(arguments.iter().copied())
                .collect(),
            _ => HashMap::new(),
        };
        fields
            .iter()
            .map(|field| {
                self.static_type_for_annotation_inner(field, &substitutions, &mut HashSet::new())
                    .unwrap_or_else(|| self.intern_type(StaticType::Unknown))
            })
            .collect()
    }

    pub(super) fn missing_enum_payload_labels(
        &mut self,
        arms: &[MatchArm],
        subject: usize,
        owner: &str,
        member: &str,
    ) -> Option<Vec<String>> {
        let fields = self.enum_field_types(subject, owner, member);
        // A variant with no fields still requires an arm matching its tag.
        if fields.is_empty() {
            return None;
        }
        let shape = Shape::Variant {
            owner: owner.into(),
            member: member.into(),
            constant: None,
            fields,
        };
        let mut rows = Vec::new();
        for arm in arms.iter().filter(|arm| arm.guard.is_none()) {
            self.specialize_pattern(Some(&arm.pattern), subject, &shape, &[], &mut rows);
        }
        let mut budget = 4096;
        self.missing_payload_rows(shape.fields(), &rows, &mut budget)
            .map(|rows| rows.into_iter().map(|row| row.join(", ")).collect())
    }

    fn specialize_pattern<'p>(
        &mut self,
        pattern: Option<&'p Pattern>,
        subject: usize,
        shape: &Shape,
        tail: &[Option<&'p Pattern>],
        out: &mut Vec<Row<'p>>,
    ) {
        let mut fields = match pattern {
            None => vec![None; shape.fields().len()],
            Some(p) if self.pattern_covers_whole_subject(p, subject) => {
                vec![None; shape.fields().len()]
            }
            Some(p) => match (&p.kind, shape) {
                (PatternKind::Or(alternatives), _) => {
                    for alt in alternatives {
                        self.specialize_pattern(Some(alt), subject, shape, tail, out);
                    }
                    return;
                }
                (
                    PatternKind::Literal(literal),
                    Shape::Scalar(key)
                    | Shape::Variant {
                        constant: Some(key),
                        ..
                    },
                ) if pattern_literal_match_value(literal) == *key => Vec::new(),
                (
                    PatternKind::Enum {
                        name,
                        member,
                        payload,
                    },
                    Shape::Variant {
                        owner,
                        member: expected,
                        fields,
                        constant,
                    },
                ) if self
                    .canonical_enum_type_name(&entity_name_key(name))
                    .as_ref()
                    == Some(owner)
                    && (&member.name == expected
                        || constant.as_ref().is_some_and(|value| {
                            self.enums[owner].constant_values.get(&member.name) == Some(value)
                        })) =>
                {
                    let patterns = payload.as_deref().unwrap_or_default();
                    if patterns.len() != fields.len() {
                        return;
                    }
                    patterns.iter().map(Some).collect()
                }
                (PatternKind::Array(array), Shape::Tuple(fields)) => {
                    let mut patterns = array.elements.as_slice();
                    let rest = patterns.last().is_some_and(|last| matches!(&last.kind, PatternKind::Rest(inner) if pattern_is_irrefutable(inner)));
                    if rest {
                        patterns = &patterns[..patterns.len() - 1];
                    }
                    if patterns.len() > fields.len() || (!rest && patterns.len() != fields.len()) {
                        return;
                    }
                    let mut items: Vec<_> = patterns.iter().map(Some).collect();
                    items.resize(fields.len(), None);
                    items
                }
                _ => return,
            },
        };
        fields.extend_from_slice(tail);
        out.push(fields);
    }

    fn missing_payload_rows(
        &mut self,
        types: &[usize],
        rows: &[Row<'_>],
        budget: &mut usize,
    ) -> Option<Vec<Vec<String>>> {
        if rows
            .iter()
            .any(|row| row.iter().all(|p| p.is_none_or(pattern_is_irrefutable)))
        {
            return Some(Vec::new());
        }
        let Some((&subject, tail_types)) = types.split_first() else {
            return Some(vec![Vec::new()]);
        };
        *budget = budget.checked_sub(1)?;
        if let Some(StaticType::Union(members)) = self.types.get(subject).cloned() {
            let mut missing = Vec::new();
            for member in members {
                let mut columns = vec![member];
                columns.extend_from_slice(tail_types);
                missing.extend(self.missing_payload_rows(&columns, rows, budget)?);
            }
            return Some(missing);
        }
        let shapes = match self.types.get(subject).cloned() {
            Some(StaticType::Never) => Vec::new(),
            Some(StaticType::Boolean) => [true, false]
                .map(|v| Shape::Scalar(boolean_match_value(v)))
                .into(),
            Some(StaticType::Literal(literal)) => {
                vec![Shape::Scalar(static_literal_match_value(&literal))]
            }
            Some(StaticType::Null) => vec![Shape::Scalar("null".into())],
            Some(StaticType::Undefined) => vec![Shape::Scalar("undefined".into())],
            Some(
                StaticType::Enum(name)
                | StaticType::GenericEnum { name, .. }
                | StaticType::EnumMember {
                    enum_name: name, ..
                },
            ) if self.enums.contains_key(&name) => {
                let mut members: Vec<_> = self.enums[&name].members.iter().cloned().collect();
                members.sort();
                members
                    .into_iter()
                    .map(|member| Shape::Variant {
                        fields: self.enum_field_types(subject, &name, &member),
                        constant: self.enums[&name].constant_values.get(&member).cloned(),
                        owner: name.clone(),
                        member,
                    })
                    .collect()
            }
            Some(StaticType::Tuple(fields) | StaticType::ReadonlyTuple(fields)) => {
                vec![Shape::Tuple(fields)]
            }
            Some(StaticType::Array(element) | StaticType::ReadonlyArray(element)) => {
                // Exact lengths and one representative beyond the longest inspected prefix
                // cover all lengths distinguishable by these array patterns.
                let longest = rows
                    .iter()
                    .filter_map(|row| row[0])
                    .map(array_prefix_length)
                    .max()
                    .unwrap_or(0);
                if longest.saturating_add(2).saturating_mul(longest + 1) / 2 > *budget {
                    return None;
                }
                (0..=longest + 1)
                    .map(|length| Shape::Tuple(vec![element; length]))
                    .collect()
            }
            _ => vec![Shape::Open],
        };
        let mut missing = Vec::new();
        for shape in shapes {
            let mut next = Vec::new();
            for row in rows {
                self.specialize_pattern(row[0], subject, &shape, &row[1..], &mut next);
            }
            let n = shape.fields().len();
            // A wholly unmentioned constructor is already a witness. Its fields
            // need no expansion, which also terminates recursive enum domains.
            let witnesses = if next.is_empty() {
                vec![vec!["_".into(); n + tail_types.len()]]
            } else if next.iter().all(|row| {
                row[..n]
                    .iter()
                    .all(|p| p.is_none_or(pattern_is_irrefutable))
            }) {
                let next = next
                    .into_iter()
                    .map(|row| row[n..].to_vec())
                    .collect::<Vec<_>>();
                self.missing_payload_rows(tail_types, &next, budget)?
                    .into_iter()
                    .map(|row| {
                        let mut fields = vec!["_".into(); n];
                        fields.extend(row);
                        fields
                    })
                    .collect()
            } else {
                let mut columns = shape.fields().to_vec();
                columns.extend_from_slice(tail_types);
                self.missing_payload_rows(&columns, &next, budget)?
            };
            for witness in witnesses {
                let mut row = vec![shape.label(&witness[..n])];
                row.extend_from_slice(&witness[n..]);
                missing.push(row);
            }
        }
        Some(missing)
    }
}

fn array_prefix_length(pattern: &Pattern) -> usize {
    match &pattern.kind {
        PatternKind::Array(array) => array
            .elements
            .iter()
            .take_while(|element| !matches!(element.kind, PatternKind::Rest(_)))
            .count(),
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .map(array_prefix_length)
            .max()
            .unwrap_or_default(),
        _ => 0,
    }
}
