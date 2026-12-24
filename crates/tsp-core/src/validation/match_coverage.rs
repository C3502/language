//! Validation: match coverage.

use super::*;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MatchTypeCoverage {
    Int,
    String,
    Boolean,
    Float,
    Enum { name: String },
    EnumMember { owner: String, member: String },
    Other(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MatchEnumPayloadCoverage {
    Unspecified,
    Elements(Vec<MatchCoverage>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MatchArrayCoverage {
    pub(super) prefix: Vec<MatchCoverage>,
    pub(super) tail: MatchArrayTailCoverage,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MatchArrayTailCoverage {
    Empty,
    Any,
    Elements(Box<MatchCoverage>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MatchRestCoverage {
    Any,
    Elements(MatchCoverage),
    Array(MatchArrayCoverage),
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MatchCoverage {
    Any,
    Or(Vec<MatchCoverage>),
    Literal(String),
    Type(MatchTypeCoverage),
    OrType(MatchTypeCoverage),
    Enum {
        owner: String,
        member: String,
        payload: MatchEnumPayloadCoverage,
    },
    Array(MatchArrayCoverage),
    Unknown,
}

pub(super) fn pattern_coverage_alternatives(
    pattern: &Pattern,
    enums: &HashMap<String, MatchEnumDomain>,
) -> Vec<(Span, MatchCoverage)> {
    match &pattern.kind {
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .flat_map(|alternative| {
                pattern_coverage_alternatives(alternative, enums)
                    .into_iter()
                    .map(|(span, coverage)| (span, or_alternative_coverage(coverage)))
                    .collect::<Vec<_>>()
            })
            .collect(),
        _ => vec![(pattern.span, pattern_coverage(pattern, enums))],
    }
}

pub(super) fn or_alternative_coverage(coverage: MatchCoverage) -> MatchCoverage {
    match coverage {
        MatchCoverage::Type(type_coverage) => MatchCoverage::OrType(type_coverage),
        coverage => coverage,
    }
}

pub(super) fn pattern_coverage(
    pattern: &Pattern,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchCoverage {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) => MatchCoverage::Any,
        PatternKind::Hole => MatchCoverage::Unknown,
        PatternKind::Literal(literal) => MatchCoverage::Literal(pattern_literal_key(literal)),
        PatternKind::FloatConstant(identifier) => {
            MatchCoverage::Literal(format!("special:{}", identifier.name))
        }
        PatternKind::Type { type_node, .. } => runtime_type_pattern_coverage(type_node, enums),
        PatternKind::Or(alternatives) => MatchCoverage::Or(
            alternatives
                .iter()
                .map(|alternative| or_alternative_coverage(pattern_coverage(alternative, enums)))
                .collect(),
        ),
        PatternKind::Array(array) => array_pattern_coverage(array, enums),
        PatternKind::Enum {
            name,
            member,
            payload,
        } => {
            let payload = match payload {
                None => MatchEnumPayloadCoverage::Unspecified,
                Some(elements) if elements.is_empty() => MatchEnumPayloadCoverage::Unspecified,
                Some(elements) => MatchEnumPayloadCoverage::Elements(
                    elements
                        .iter()
                        .map(|element| pattern_coverage(element, enums))
                        .collect(),
                ),
            };
            MatchCoverage::Enum {
                owner: entity_name_key(name),
                member: member.name.clone(),
                payload,
            }
        }
        PatternKind::Rest(inner) => pattern_coverage(inner, enums),
    }
}

pub(super) fn array_pattern_coverage(
    array: &ArrayPattern,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchCoverage {
    let mut prefix = Vec::new();
    let mut tail = MatchArrayTailCoverage::Empty;
    for (index, element) in array.elements.iter().enumerate() {
        match &element.kind {
            PatternKind::Rest(inner) => {
                if index + 1 != array.elements.len()
                    || !matches!(tail, MatchArrayTailCoverage::Empty)
                {
                    return MatchCoverage::Unknown;
                }
                match rest_pattern_coverage(inner, enums) {
                    MatchRestCoverage::Any => tail = MatchArrayTailCoverage::Any,
                    MatchRestCoverage::Elements(coverage) => {
                        tail = array_tail_elements(coverage);
                    }
                    MatchRestCoverage::Array(coverage) => {
                        prefix.extend(coverage.prefix);
                        tail = coverage.tail;
                    }
                    MatchRestCoverage::Unknown => return MatchCoverage::Unknown,
                }
            }
            PatternKind::Hole => prefix.push(MatchCoverage::Any),
            _ => {
                let coverage = pattern_coverage(element, enums);
                if matches!(coverage, MatchCoverage::Unknown) {
                    return MatchCoverage::Unknown;
                }
                prefix.push(coverage);
            }
        }
    }
    MatchCoverage::Array(MatchArrayCoverage { prefix, tail })
}

pub(super) fn array_tail_elements(coverage: MatchCoverage) -> MatchArrayTailCoverage {
    if matches!(coverage, MatchCoverage::Any) {
        MatchArrayTailCoverage::Any
    } else {
        MatchArrayTailCoverage::Elements(Box::new(coverage))
    }
}

pub(super) fn rest_pattern_coverage(
    pattern: &Pattern,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchRestCoverage {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) | PatternKind::Hole => {
            MatchRestCoverage::Any
        }
        PatternKind::Or(alternatives) => {
            let mut coverages = Vec::with_capacity(alternatives.len());
            for alternative in alternatives {
                match rest_pattern_coverage(alternative, enums) {
                    MatchRestCoverage::Any => return MatchRestCoverage::Any,
                    MatchRestCoverage::Unknown => return MatchRestCoverage::Unknown,
                    coverage => coverages.push(coverage),
                }
            }
            if coverages.is_empty() {
                return MatchRestCoverage::Unknown;
            }
            let mut elements = Vec::with_capacity(coverages.len());
            let mut all_elements = true;
            for coverage in &coverages {
                if let MatchRestCoverage::Elements(element) = coverage {
                    elements.push(element.clone());
                } else {
                    all_elements = false;
                    break;
                }
            }
            if all_elements {
                MatchRestCoverage::Elements(MatchCoverage::Or(elements))
            } else if coverages.iter().all(|coverage| coverage == &coverages[0]) {
                coverages
                    .into_iter()
                    .next()
                    .unwrap_or(MatchRestCoverage::Unknown)
            } else {
                MatchRestCoverage::Unknown
            }
        }
        PatternKind::Type { type_node, .. } => rest_type_coverage(type_node, enums),
        PatternKind::Array(array) => match array_pattern_coverage(array, enums) {
            MatchCoverage::Array(coverage) => MatchRestCoverage::Array(coverage),
            _ => MatchRestCoverage::Unknown,
        },
        PatternKind::Literal(_) | PatternKind::FloatConstant(_) | PatternKind::Enum { .. } => {
            match pattern_coverage(pattern, enums) {
                MatchCoverage::Unknown => MatchRestCoverage::Unknown,
                coverage => MatchRestCoverage::Elements(coverage),
            }
        }
        PatternKind::Rest(_) => MatchRestCoverage::Unknown,
    }
}

pub(super) fn rest_type_coverage(
    type_node: &TypeNode,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchRestCoverage {
    match &type_node.kind {
        TypeNodeKind::Wildcard => MatchRestCoverage::Any,
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            rest_type_coverage(inner, enums)
        }
        TypeNodeKind::Array(element) => rest_array_element_coverage(element, enums),
        TypeNodeKind::Tuple(elements) => tuple_type_array_coverage(elements, enums)
            .map(MatchRestCoverage::Array)
            .unwrap_or(MatchRestCoverage::Unknown),
        TypeNodeKind::Named { name, arguments }
            if arguments.len() == 1 && matches!(name.name.as_str(), "Array" | "ReadonlyArray") =>
        {
            rest_array_element_coverage(&arguments[0], enums)
        }
        TypeNodeKind::Qualified { name, arguments }
            if arguments.len() == 1
                && matches!(
                    entity_name_key(name).rsplit('.').next(),
                    Some("Array" | "ReadonlyArray")
                ) =>
        {
            rest_array_element_coverage(&arguments[0], enums)
        }
        _ => deterministic_rest_elements(runtime_type_pattern_coverage(type_node, enums)),
    }
}

pub(super) fn rest_array_element_coverage(
    element: &TypeNode,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchRestCoverage {
    deterministic_rest_elements(runtime_type_pattern_coverage(element, enums))
}

pub(super) fn deterministic_rest_elements(coverage: MatchCoverage) -> MatchRestCoverage {
    match &coverage {
        MatchCoverage::Any => MatchRestCoverage::Any,
        MatchCoverage::Unknown
        | MatchCoverage::Or(_)
        | MatchCoverage::OrType(_)
        | MatchCoverage::Array(_)
        | MatchCoverage::Enum { .. }
        | MatchCoverage::Type(MatchTypeCoverage::Other(_)) => MatchRestCoverage::Unknown,
        MatchCoverage::Literal(_) | MatchCoverage::Type(_) => MatchRestCoverage::Elements(coverage),
    }
}

pub(super) fn tuple_type_array_coverage(
    elements: &[TypeNode],
    enums: &HashMap<String, MatchEnumDomain>,
) -> Option<MatchArrayCoverage> {
    let mut prefix = Vec::new();
    let mut tail = MatchArrayTailCoverage::Empty;
    for (index, element) in elements.iter().enumerate() {
        match &element.kind {
            TypeNodeKind::Rest(inner) => {
                if index + 1 != elements.len() || !matches!(tail, MatchArrayTailCoverage::Empty) {
                    return None;
                }
                let inner = tuple_element_type(inner)?;
                match rest_type_coverage(inner, enums) {
                    MatchRestCoverage::Any => tail = MatchArrayTailCoverage::Any,
                    MatchRestCoverage::Elements(coverage) => {
                        tail = array_tail_elements(coverage);
                    }
                    MatchRestCoverage::Array(coverage) => {
                        prefix.extend(coverage.prefix);
                        tail = coverage.tail;
                    }
                    MatchRestCoverage::Unknown => return None,
                }
            }
            TypeNodeKind::NamedTupleElement {
                optional: false,
                type_node,
                ..
            } => {
                let coverage = runtime_type_pattern_coverage(type_node, enums);
                if matches!(coverage, MatchCoverage::Unknown) {
                    return None;
                }
                prefix.push(coverage);
            }
            TypeNodeKind::NamedTupleElement { optional: true, .. } | TypeNodeKind::Optional(_) => {
                return None
            }
            _ => {
                let coverage = runtime_type_pattern_coverage(element, enums);
                if matches!(coverage, MatchCoverage::Unknown) {
                    return None;
                }
                prefix.push(coverage);
            }
        }
    }
    Some(MatchArrayCoverage { prefix, tail })
}

pub(super) fn tuple_element_type(type_node: &TypeNode) -> Option<&TypeNode> {
    match &type_node.kind {
        TypeNodeKind::NamedTupleElement {
            optional: false,
            type_node,
            ..
        } => Some(type_node),
        TypeNodeKind::NamedTupleElement { optional: true, .. } | TypeNodeKind::Optional(_) => None,
        _ => Some(type_node),
    }
}

pub(super) fn runtime_type_pattern_coverage(
    type_node: &TypeNode,
    enums: &HashMap<String, MatchEnumDomain>,
) -> MatchCoverage {
    match &type_node.kind {
        TypeNodeKind::Wildcard => MatchCoverage::Any,
        TypeNodeKind::Infer { constraint, .. } => match constraint {
            None => MatchCoverage::Unknown,
            Some(constraint) => MatchCoverage::Type(MatchTypeCoverage::Other(format!(
                "infer({})",
                type_key(constraint)
            ))),
        },
        TypeNodeKind::Literal(literal) => MatchCoverage::Literal(type_literal_match_key(literal)),
        TypeNodeKind::Named { name, arguments } if arguments.is_empty() => {
            match name.name.as_str() {
                "Int" => MatchCoverage::Type(MatchTypeCoverage::Int),
                "String" => MatchCoverage::Type(MatchTypeCoverage::String),
                "Boolean" => MatchCoverage::Type(MatchTypeCoverage::Boolean),
                "Float" => MatchCoverage::Type(MatchTypeCoverage::Float),
                _ if enums.contains_key(&name.name) => {
                    MatchCoverage::Type(MatchTypeCoverage::Enum {
                        name: name.name.clone(),
                    })
                }
                _ => MatchCoverage::Type(MatchTypeCoverage::Other(format!("type:{}", name.name))),
            }
        }
        TypeNodeKind::Qualified { name, arguments } if arguments.is_empty() => {
            let path = entity_name_key(name);
            if enums.contains_key(&path) {
                MatchCoverage::Type(MatchTypeCoverage::Enum { name: path })
            } else if let Some((owner, member)) = path.rsplit_once('.') {
                if enums.contains_key(owner) {
                    MatchCoverage::Type(MatchTypeCoverage::EnumMember {
                        owner: owner.to_owned(),
                        member: member.to_owned(),
                    })
                } else {
                    MatchCoverage::Type(MatchTypeCoverage::Other(format!("type:{path}")))
                }
            } else {
                MatchCoverage::Type(MatchTypeCoverage::Other(format!("type:{path}")))
            }
        }
        TypeNodeKind::Parenthesized(inner) => runtime_type_pattern_coverage(inner, enums),
        _ => MatchCoverage::Type(MatchTypeCoverage::Other(format!(
            "type:{}",
            type_key(type_node)
        ))),
    }
}

pub(super) fn type_literal_match_key(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::String(string) => format!("string:{}", string.value),
        TypeLiteral::Int(text) => format!("int:{}", canonical_int(text)),
        TypeLiteral::Float(text) => {
            format!("float:{}", canonical_float(text))
        }
        TypeLiteral::Boolean(value) => format!("boolean:{value}"),
        TypeLiteral::Null => "null".to_owned(),
        TypeLiteral::Undefined => "undefined".to_owned(),
    }
}

pub(super) fn collect_pattern_duplicate_keys(pattern: &Pattern, keys: &mut Vec<(String, Span)>) {
    match &pattern.kind {
        PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Binding(_)
        | PatternKind::Type { .. }
        | PatternKind::Array(_) => {}
        PatternKind::Literal(literal) => {
            keys.push((pattern_literal_key(literal), pattern.span));
        }
        PatternKind::FloatConstant(identifier) => {
            keys.push((format!("special:{}", identifier.name), pattern.span));
        }
        PatternKind::Enum {
            name,
            member,
            payload,
        } => {
            let prefix = format!("enum:{}.{}", entity_name_key(name), member.name);
            if let Some(payload) = payload.as_ref().filter(|payload| !payload.is_empty()) {
                for signature in pattern_duplicate_payload_signatures(payload) {
                    keys.push((format!("{prefix}({signature})"), pattern.span));
                }
            } else {
                keys.push((prefix, pattern.span));
            }
        }
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                collect_pattern_duplicate_keys(alternative, keys);
            }
        }
        PatternKind::Rest(inner) => collect_pattern_duplicate_keys(inner, keys),
    }
}

pub(super) fn pattern_duplicate_payload_signatures(patterns: &[Pattern]) -> Vec<String> {
    let mut signatures = vec![Vec::new()];
    for pattern in patterns {
        let options = pattern_duplicate_payload_keys(pattern);
        let mut next = Vec::new();
        for signature in &signatures {
            for option in &options {
                let mut signature = signature.clone();
                signature.push(option.clone());
                next.push(signature);
            }
        }
        signatures = next;
    }
    signatures
        .into_iter()
        .map(|signature| signature.join(","))
        .collect()
}

pub(super) fn pattern_duplicate_payload_keys(pattern: &Pattern) -> Vec<String> {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Hole | PatternKind::Binding(_) => {
            vec!["*".to_owned()]
        }
        PatternKind::Literal(literal) => vec![pattern_literal_key(literal)],
        PatternKind::FloatConstant(identifier) => {
            vec![format!("special:{}", identifier.name)]
        }
        PatternKind::Enum {
            name,
            member,
            payload,
        } => {
            let prefix = format!("enum:{}.{}", entity_name_key(name), member.name);
            if let Some(payload) = payload.as_ref().filter(|payload| !payload.is_empty()) {
                pattern_duplicate_payload_signatures(payload)
                    .into_iter()
                    .map(|signature| format!("{prefix}({signature})"))
                    .collect()
            } else {
                vec![prefix]
            }
        }
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .flat_map(pattern_duplicate_payload_keys)
            .collect(),
        PatternKind::Rest(inner) => pattern_duplicate_payload_keys(inner),
        PatternKind::Type { type_node, .. } => match &type_node.kind {
            TypeNodeKind::Wildcard => vec!["*".to_owned()],
            _ => vec![format!("type:{}", type_key(type_node))],
        },
        PatternKind::Array(_) => vec![format!("array:{}", pattern.span.start)],
    }
}

pub(super) fn coverage_covered_by_previous(
    previous: &[MatchCoverage],
    later: &MatchCoverage,
) -> bool {
    match later {
        MatchCoverage::Or(alternatives) => {
            !alternatives.is_empty()
                && alternatives
                    .iter()
                    .all(|alternative| coverage_covered_by_previous(previous, alternative))
        }
        MatchCoverage::Unknown => false,
        _ => previous
            .iter()
            .any(|earlier| coverage_covers(earlier, later)),
    }
}

pub(super) fn coverage_covers(earlier: &MatchCoverage, later: &MatchCoverage) -> bool {
    if matches!(earlier, MatchCoverage::Any) {
        return true;
    }
    if matches!(later, MatchCoverage::Unknown) {
        return false;
    }
    match (earlier, later) {
        (MatchCoverage::Or(alternatives), later) => alternatives
            .iter()
            .any(|alternative| coverage_covers(alternative, later)),
        (earlier, MatchCoverage::Or(alternatives)) => {
            !alternatives.is_empty()
                && alternatives
                    .iter()
                    .all(|alternative| coverage_covers(earlier, alternative))
        }
        (MatchCoverage::Literal(earlier), MatchCoverage::Literal(later)) => earlier == later,
        (
            MatchCoverage::Type(earlier) | MatchCoverage::OrType(earlier),
            MatchCoverage::Type(later) | MatchCoverage::OrType(later),
        ) => type_coverage_covers(earlier, later),
        (MatchCoverage::Type(earlier), MatchCoverage::Literal(later)) => {
            type_coverage_covers_literal(earlier, later)
        }
        (
            MatchCoverage::Enum {
                owner: earlier_owner,
                member: earlier_member,
                payload: earlier_payload,
            },
            MatchCoverage::Enum {
                owner: later_owner,
                member: later_member,
                payload: later_payload,
            },
        ) => {
            earlier_owner == later_owner
                && earlier_member == later_member
                && enum_payload_covers(earlier_payload, later_payload)
        }
        (
            MatchCoverage::Type(type_coverage),
            MatchCoverage::Enum {
                owner,
                member,
                payload: _,
            },
        ) => type_coverage_covers_enum(type_coverage, owner, member),
        (MatchCoverage::Array(earlier), MatchCoverage::Array(later)) => {
            array_coverage_covers(earlier, later)
        }
        _ => false,
    }
}

pub(super) fn type_coverage_covers(earlier: &MatchTypeCoverage, later: &MatchTypeCoverage) -> bool {
    match (earlier, later) {
        (MatchTypeCoverage::Int, MatchTypeCoverage::Int)
        | (MatchTypeCoverage::String, MatchTypeCoverage::String)
        | (MatchTypeCoverage::Boolean, MatchTypeCoverage::Boolean)
        | (MatchTypeCoverage::Float, MatchTypeCoverage::Float) => true,
        (MatchTypeCoverage::Enum { name: earlier }, MatchTypeCoverage::Enum { name: later }) => {
            earlier == later
        }
        (MatchTypeCoverage::Enum { name }, MatchTypeCoverage::EnumMember { owner, .. }) => {
            name == owner
        }
        (
            MatchTypeCoverage::EnumMember {
                owner: earlier_owner,
                member: earlier_member,
            },
            MatchTypeCoverage::EnumMember {
                owner: later_owner,
                member: later_member,
            },
        ) => earlier_owner == later_owner && earlier_member == later_member,
        (MatchTypeCoverage::Other(earlier), MatchTypeCoverage::Other(later)) => earlier == later,
        _ => false,
    }
}

pub(super) fn type_coverage_covers_literal(
    type_coverage: &MatchTypeCoverage,
    literal: &str,
) -> bool {
    match type_coverage {
        MatchTypeCoverage::Int => {
            literal.starts_with("int:")
                || matches!(
                    literal,
                    "special:NaN" | "special:Infinity" | "special:-Infinity"
                )
        }
        MatchTypeCoverage::String => literal.starts_with("string:"),
        MatchTypeCoverage::Boolean => literal.starts_with("boolean:"),
        MatchTypeCoverage::Float => literal.starts_with("float:"),
        MatchTypeCoverage::Enum { .. }
        | MatchTypeCoverage::EnumMember { .. }
        | MatchTypeCoverage::Other(_) => false,
    }
}

pub(super) fn type_coverage_covers_enum(
    type_coverage: &MatchTypeCoverage,
    owner: &str,
    member: &str,
) -> bool {
    match type_coverage {
        MatchTypeCoverage::Enum { name } => name == owner,
        MatchTypeCoverage::EnumMember {
            owner: type_owner,
            member: type_member,
        } => type_owner == owner && type_member == member,
        _ => false,
    }
}

pub(super) fn enum_payload_covers(
    earlier: &MatchEnumPayloadCoverage,
    later: &MatchEnumPayloadCoverage,
) -> bool {
    match (earlier, later) {
        (MatchEnumPayloadCoverage::Unspecified, _) => true,
        (MatchEnumPayloadCoverage::Elements(_), MatchEnumPayloadCoverage::Unspecified) => false,
        (
            MatchEnumPayloadCoverage::Elements(earlier),
            MatchEnumPayloadCoverage::Elements(later),
        ) => {
            earlier.len() == later.len()
                && earlier
                    .iter()
                    .zip(later)
                    .all(|(earlier, later)| coverage_covers(earlier, later))
        }
    }
}

pub(super) fn array_coverage_covers(
    earlier: &MatchArrayCoverage,
    later: &MatchArrayCoverage,
) -> bool {
    let earlier_min = earlier.prefix.len();
    let later_min = later.prefix.len();
    match &earlier.tail {
        MatchArrayTailCoverage::Empty => {
            if !matches!(&later.tail, MatchArrayTailCoverage::Empty) || later_min != earlier_min {
                return false;
            }
        }
        MatchArrayTailCoverage::Any | MatchArrayTailCoverage::Elements(_) => {
            if later_min < earlier_min {
                return false;
            }
        }
    }

    for (index, earlier_element) in earlier.prefix.iter().enumerate() {
        if index < later.prefix.len() {
            if !coverage_covers(earlier_element, &later.prefix[index]) {
                return false;
            }
        } else {
            match &later.tail {
                MatchArrayTailCoverage::Any => {
                    if !coverage_covers(earlier_element, &MatchCoverage::Any) {
                        return false;
                    }
                }
                MatchArrayTailCoverage::Elements(later_element) => {
                    if !coverage_covers(earlier_element, later_element) {
                        return false;
                    }
                }
                MatchArrayTailCoverage::Empty => return false,
            }
        }
    }

    let MatchArrayTailCoverage::Elements(earlier_element) = &earlier.tail else {
        return true;
    };
    for later_element in later.prefix.iter().skip(earlier_min) {
        if !coverage_covers(earlier_element, later_element) {
            return false;
        }
    }
    match &later.tail {
        MatchArrayTailCoverage::Empty => true,
        MatchArrayTailCoverage::Any => coverage_covers(earlier_element, &MatchCoverage::Any),
        MatchArrayTailCoverage::Elements(later_element) => {
            coverage_covers(earlier_element, later_element)
        }
    }
}

pub(super) fn pattern_literal_key(literal: &PatternLiteral) -> String {
    match literal {
        PatternLiteral::Int(text) => format!("int:{}", canonical_int(text)),
        PatternLiteral::Float(text) => {
            format!("float:{}", canonical_float(text))
        }
        PatternLiteral::String(string) => format!("string:{}", string.value),
        PatternLiteral::Boolean(value) => format!("boolean:{value}"),
        PatternLiteral::Null => "null".to_owned(),
        PatternLiteral::Undefined => "undefined".to_owned(),
    }
}

pub(super) fn collect_type_pattern_coverage(
    type_node: &TypeNode,
    keys: &mut Vec<(String, Span)>,
    catch_all: &mut bool,
) {
    match &type_node.kind {
        TypeNodeKind::Wildcard => *catch_all = true,
        TypeNodeKind::Infer {
            constraint: None, ..
        } => *catch_all = true,
        TypeNodeKind::Infer {
            constraint: Some(constraint),
            ..
        } => {
            keys.push((format!("infer:{}", type_key(constraint)), type_node.span));
        }
        TypeNodeKind::Literal(literal) => {
            keys.push((type_literal_key(literal), type_node.span));
        }
        TypeNodeKind::Named { name, arguments } if arguments.is_empty() => {
            keys.push((format!("type:{}", name.name), type_node.span));
        }
        TypeNodeKind::Qualified { name, arguments } if arguments.is_empty() => {
            keys.push((format!("type:{}", entity_name_key(name)), type_node.span));
        }
        TypeNodeKind::Parenthesized(inner) => {
            collect_type_pattern_coverage(inner, keys, catch_all);
        }
        _ => {}
    }
}

pub(super) fn type_literal_key(literal: &TypeLiteral) -> String {
    match literal {
        TypeLiteral::String(string) => format!("type:string:{}", string.value),
        TypeLiteral::Int(text) => format!("type:int:{}", canonical_int(text)),
        TypeLiteral::Float(text) => format!("type:float:{}", canonical_float(text)),
        TypeLiteral::Boolean(value) => format!("type:boolean:{value}"),
        TypeLiteral::Null => "type:null".to_owned(),
        TypeLiteral::Undefined => "type:undefined".to_owned(),
    }
}

pub(super) fn canonical_int(text: &str) -> String {
    let normalized = text.replace('_', "");
    match crate::annotations::parse_int_literal(&normalized) {
        Some(value) => value.to_string(),
        None => normalized,
    }
}

pub(super) fn canonical_float(text: &str) -> String {
    let normalized = text.replace('_', "");
    match crate::annotations::parse_float_literal(&normalized) {
        Some(value) if value.is_finite() => format!("{value:?}"),
        _ => normalized,
    }
}

pub(super) fn entity_name_key(name: &EntityName) -> String {
    name.segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MatchEnumLiteralKinds {
    pub(super) known: bool,
    pub(super) number: bool,
    pub(super) string: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MatchEnumDomain {
    pub(super) name: String,
    pub(super) literal_kinds: MatchEnumLiteralKinds,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum MatchSubjectDomain {
    Int,
    String,
    Boolean,
    Enum(MatchEnumDomain),
}

impl MatchSubjectDomain {
    pub(super) fn label(&self) -> &str {
        match self {
            Self::Int => "Int",
            Self::String => "String",
            Self::Boolean => "Boolean",
            Self::Enum(domain) => &domain.name,
        }
    }
}

pub(super) fn collect_match_enums(
    statements: &[Statement],
    prefix: &str,
    enums: &mut HashMap<String, MatchEnumDomain>,
) {
    for statement in statements {
        collect_match_enums_from_statement(statement, prefix, enums);
    }
}

pub(super) fn collect_match_enums_from_statement(
    statement: &Statement,
    prefix: &str,
    enums: &mut HashMap<String, MatchEnumDomain>,
) {
    let statement = match &statement.kind {
        StatementKind::Export(export) => match &export.kind {
            ExportKind::Declaration(declaration) | ExportKind::DefaultDeclaration(declaration) => {
                declaration.as_ref()
            }
            _ => statement,
        },
        _ => statement,
    };

    match &statement.kind {
        StatementKind::Enum(enum_declaration) => {
            let name = if prefix.is_empty() {
                enum_declaration.name.name.clone()
            } else {
                format!("{prefix}.{}", enum_declaration.name.name)
            };
            enums.insert(name.clone(), match_enum_domain(name, enum_declaration));
        }
        StatementKind::Namespace(namespace) => {
            let namespace_name = entity_name_key(&namespace.name);
            let nested_prefix = if prefix.is_empty() {
                namespace_name
            } else {
                format!("{prefix}.{namespace_name}")
            };
            collect_match_enums(&namespace.body, &nested_prefix, enums);
        }
        StatementKind::DeclareGlobal(declare_global) => {
            collect_match_enums(&declare_global.body, prefix, enums);
        }
        _ => {}
    }
}

pub(super) fn match_enum_domain(name: String, declaration: &EnumDeclaration) -> MatchEnumDomain {
    if declaration
        .members
        .iter()
        .any(|member| member.fields.is_some())
    {
        return MatchEnumDomain {
            name,
            literal_kinds: MatchEnumLiteralKinds {
                known: true,
                number: false,
                string: false,
            },
        };
    }

    let mut number = false;
    let mut string = false;
    for member in &declaration.members {
        match &member.initializer {
            None
            | Some(Expression {
                kind: ExpressionKind::IntLiteral(_),
                ..
            }) => number = true,
            Some(Expression {
                kind: ExpressionKind::StringLiteral(_),
                ..
            }) => string = true,
            Some(_) => {
                return MatchEnumDomain {
                    name,
                    literal_kinds: MatchEnumLiteralKinds {
                        known: false,
                        number: false,
                        string: false,
                    },
                };
            }
        }
    }

    MatchEnumDomain {
        name,
        literal_kinds: MatchEnumLiteralKinds {
            known: true,
            number,
            string,
        },
    }
}

pub(super) fn literal_intersects_domain(
    domain: &MatchSubjectDomain,
    literal: &PatternLiteral,
) -> bool {
    match domain {
        MatchSubjectDomain::Int => matches!(literal, PatternLiteral::Int(_)),
        MatchSubjectDomain::String => matches!(literal, PatternLiteral::String(_)),
        MatchSubjectDomain::Boolean => matches!(literal, PatternLiteral::Boolean(_)),
        MatchSubjectDomain::Enum(domain) if domain.literal_kinds.known => match literal {
            PatternLiteral::Int(_) => domain.literal_kinds.number,
            PatternLiteral::String(_) => domain.literal_kinds.string,
            PatternLiteral::Float(_)
            | PatternLiteral::Boolean(_)
            | PatternLiteral::Null
            | PatternLiteral::Undefined => false,
        },
        MatchSubjectDomain::Enum(_) => true,
    }
}
