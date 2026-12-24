//! Resolver support: match 值键、数值规范化、MatchDomain 和 match 覆盖收集。

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NumericKind {
    Int,
    Float,
    FixedInt,
    FixedFloat,
}

pub(super) fn fixed_width_numeric_kind(name: &str) -> Option<NumericKind> {
    let suffix = name
        .rsplit("::")
        .next()
        .unwrap_or(name)
        .rsplit('.')
        .next()
        .unwrap_or(name);
    match suffix {
        "Int8" | "Int16" | "Int32" | "UInt8" | "UInt16" | "UInt32" | "UInt64"
            if name.contains("::Int::") || name.contains("::Int.") || name.starts_with("Int.") =>
        {
            Some(NumericKind::FixedInt)
        }
        "Float32"
            if name.contains("::Float::")
                || name.contains("::Float.")
                || name.starts_with("Float.") =>
        {
            Some(NumericKind::FixedFloat)
        }
        _ => None,
    }
}

pub(super) fn normalized_number_literal(value: &str) -> String {
    canonical_int(value)
}

pub(super) fn canonical_int(value: &str) -> String {
    let normalized = value.replace('_', "");
    normalized
        .parse::<i64>()
        .ok()
        .map(|value| value.to_string())
        .unwrap_or(normalized)
}

pub(super) fn canonical_float(value: &str) -> String {
    let normalized = value.replace('_', "");
    crate::annotations::parse_float_literal(&normalized)
        .map(|value| format!("{value:?}"))
        .unwrap_or(normalized)
}

pub(super) fn number_match_value(value: &str) -> String {
    let (sign, digits) = value
        .strip_prefix('-')
        .map_or(("", value), |digits| ("-", digits));
    let normalized = crate::annotations::parse_number_literal(digits).map_or_else(
        || normalized_number_literal(value),
        |number| match number {
            0.0 => "0.0".to_owned(),
            f64::INFINITY => format!("{sign}Infinity"),
            _ => format!("{sign}{number:?}"),
        },
    );
    format!("number:{normalized}")
}

pub(super) fn string_match_value(value: &str) -> String {
    format!("string:{value:?}")
}

pub(super) fn float_match_value(value: &str) -> String {
    let normalized = crate::annotations::parse_float_literal(value)
        .map(|value| format!("{value:?}"))
        .unwrap_or_else(|| value.replace('_', ""));
    format!("float:{normalized}")
}

pub(super) fn boolean_match_value(value: bool) -> String {
    format!("bool:{value}")
}

pub(super) fn static_literal_match_value(literal: &StaticLiteral) -> String {
    match literal {
        StaticLiteral::Int(value) => {
            let normalized = crate::annotations::parse_int_literal(value)
                .map(|value| value.to_string())
                .unwrap_or_else(|| value.replace('_', ""));
            format!("int:{normalized}")
        }
        StaticLiteral::String(value) => string_match_value(value),
        StaticLiteral::Boolean(value) => boolean_match_value(*value),
        StaticLiteral::Float(value) => float_match_value(value),
    }
}

pub(super) fn pattern_literal_match_value(literal: &PatternLiteral) -> String {
    match literal {
        PatternLiteral::Int(value) => {
            let normalized = crate::annotations::parse_int_literal(value)
                .map(|value| value.to_string())
                .unwrap_or_else(|| value.replace('_', ""));
            format!("int:{normalized}")
        }
        PatternLiteral::String(value) => string_match_value(&value.value),
        PatternLiteral::Boolean(value) => boolean_match_value(*value),
        PatternLiteral::Float(value) => float_match_value(value),
        PatternLiteral::Null => "null".to_owned(),
        PatternLiteral::Undefined => "undefined".to_owned(),
    }
}

pub(super) fn match_value_key_covers(signature: &str, value: &str) -> bool {
    signature == "*"
        || signature == value
        || signature
            .strip_suffix('*')
            .is_some_and(|prefix| !prefix.is_empty() && value.starts_with(prefix))
}

pub(super) fn open_scalar_match_key(static_type: &StaticType) -> Option<&'static str> {
    match static_type {
        StaticType::Int => Some("int:*"),
        StaticType::String => Some("string:*"),
        StaticType::Float => Some("float:*"),
        StaticType::Symbol => Some("symbol:*"),
        _ => None,
    }
}

pub(super) fn prelude_type_match_label(static_type: &StaticType) -> Option<&'static str> {
    match static_type {
        StaticType::Object => Some("Object"),
        StaticType::Int => Some("Int"),
        StaticType::String => Some("String"),
        StaticType::Boolean => Some("Boolean"),
        StaticType::Float => Some("Float"),
        StaticType::Symbol => Some("Symbol"),
        _ => None,
    }
}

pub(super) fn open_match_value(label: &str) -> String {
    match label {
        "Int" => "int:*".to_owned(),
        "String" => "string:*".to_owned(),
        "Float" => "float:*".to_owned(),
        "Boolean" => "bool:*".to_owned(),
        "null" => "null".to_owned(),
        "undefined" => "undefined".to_owned(),
        _ => format!("open:{label}"),
    }
}

pub(super) fn display_match_value(value: &str) -> String {
    match value {
        "*" => "_".to_owned(),
        "int:*" => "Int".to_owned(),
        "string:*" => "String".to_owned(),
        "float:*" => "Float".to_owned(),
        "symbol:*" => "Symbol".to_owned(),
        "bool:*" => "Boolean".to_owned(),
        _ => value
            .strip_prefix("int:")
            .or_else(|| value.strip_prefix("string:"))
            .or_else(|| value.strip_prefix("float:"))
            .or_else(|| value.strip_prefix("bool:"))
            .or_else(|| value.strip_prefix("open:"))
            .unwrap_or(value)
            .to_owned(),
    }
}

pub(super) fn tuple_length_changing_mutator(member: &str) -> bool {
    matches!(member, "push" | "pop" | "shift" | "unshift" | "splice")
}

pub(super) fn static_literal_from_type_literal(literal: &TypeLiteral) -> Option<StaticType> {
    Some(match literal {
        TypeLiteral::String(value) => {
            StaticType::Literal(StaticLiteral::String(value.value.clone()))
        }
        TypeLiteral::Int(value) => StaticType::Literal(StaticLiteral::Int(
            crate::annotations::parse_int_literal(value)
                .map(|value| value.to_string())
                .unwrap_or_else(|| value.replace('_', "")),
        )),
        TypeLiteral::Float(value) => StaticType::Literal(StaticLiteral::Float(
            crate::annotations::parse_float_literal(value)
                .map(|value| format!("{value:?}"))
                .unwrap_or_else(|| value.replace('_', "")),
        )),
        TypeLiteral::Boolean(value) => StaticType::Literal(StaticLiteral::Boolean(*value)),
        TypeLiteral::Null => StaticType::Null,
        TypeLiteral::Undefined => StaticType::Undefined,
    })
}

#[derive(Debug, Clone, Copy)]
pub(super) enum TypeEvaluationFlow {
    Value(usize),
    Return(usize),
    FallsThrough,
}

#[derive(Debug, Clone, Default)]
pub(super) struct MatchValueInfo {
    pub(super) values: Vec<usize>,
    pub(super) unknown: bool,
    pub(super) missing_span: Option<Span>,
}

#[derive(Debug, Clone)]
pub(super) enum MatchDomain {
    Boolean,
    Empty,
    Values(HashSet<String>),
    Types(HashSet<String>),
    Enum {
        name: String,
        members: HashSet<String>,
    },
    Tuple {
        elements: Vec<MatchDomain>,
    },
    Open {
        label: String,
    },
}

pub(super) fn merge_match_domains(left: MatchDomain, right: MatchDomain) -> Option<MatchDomain> {
    match (left, right) {
        (MatchDomain::Empty, next) | (next, MatchDomain::Empty) => Some(next),
        (MatchDomain::Boolean, MatchDomain::Boolean) => Some(MatchDomain::Boolean),
        (MatchDomain::Values(mut left), MatchDomain::Values(right)) => {
            left.extend(right);
            Some(MatchDomain::Values(left))
        }
        (MatchDomain::Types(mut left), MatchDomain::Types(right)) => {
            left.extend(right);
            Some(MatchDomain::Types(left))
        }
        (MatchDomain::Values(mut values), MatchDomain::Boolean)
        | (MatchDomain::Boolean, MatchDomain::Values(mut values)) => {
            values.insert(boolean_match_value(true));
            values.insert(boolean_match_value(false));
            Some(MatchDomain::Values(values))
        }
        (
            MatchDomain::Enum {
                name: left_name,
                members: mut left_members,
            },
            MatchDomain::Enum {
                name: right_name,
                members: right_members,
            },
        ) if left_name == right_name => {
            left_members.extend(right_members);
            Some(MatchDomain::Enum {
                name: left_name,
                members: left_members,
            })
        }
        _ => None,
    }
}

pub(super) fn collect_runtime_pattern_coverage(
    resolver: &mut Resolver,
    pattern: &Pattern,
    domain: &MatchDomain,
    covered: &mut HashSet<String>,
    catch_all: &mut bool,
    uncertain: &mut bool,
) {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Binding(_) => *catch_all = true,
        PatternKind::Literal(PatternLiteral::Boolean(value))
            if matches!(domain, MatchDomain::Boolean) =>
        {
            covered.insert(value.to_string());
        }
        PatternKind::Literal(literal) if matches!(domain, MatchDomain::Enum { .. }) => {
            let MatchDomain::Enum { name, .. } = domain else {
                unreachable!()
            };
            if let Some(info) = resolver.enums.get(name) {
                let key = pattern_literal_match_value(literal);
                covered.extend(
                    info.constant_values
                        .iter()
                        .filter(|(_, value)| **value == key)
                        .map(|(member, _)| member.clone()),
                );
            }
        }
        PatternKind::Literal(literal) if matches!(domain, MatchDomain::Values(_)) => {
            covered.insert(pattern_literal_match_value(literal));
        }
        PatternKind::FloatConstant(identifier)
            if matches!(domain, MatchDomain::Values(_))
                && matches!(identifier.name.as_str(), "NaN" | "Infinity" | "-Infinity") =>
        {
            covered.insert(number_match_value(&identifier.name));
        }
        PatternKind::Enum {
            name,
            member,
            payload,
        } => {
            let owner = resolver.canonical_enum_type_name(&entity_name_key(name));
            match domain {
                MatchDomain::Enum {
                    name: expected,
                    members,
                } if owner.as_ref() == Some(expected) && members.contains(&member.name) => {
                    if payload
                        .as_ref()
                        .is_none_or(|fields| fields.iter().all(pattern_is_irrefutable))
                    {
                        covered.insert(member.name.clone());
                        let values = &resolver.enums[expected].constant_values;
                        if let Some(key) = values.get(&member.name) {
                            covered.extend(
                                values
                                    .iter()
                                    .filter(|(_, value)| *value == key)
                                    .map(|(name, _)| name.clone()),
                            );
                        }
                    }
                }
                _ => *uncertain = true,
            }
        }
        PatternKind::Type { type_node, .. } => collect_runtime_type_pattern_coverage(
            resolver, type_node, domain, covered, catch_all, uncertain,
        ),
        PatternKind::Or(alternatives) => {
            for alternative in alternatives {
                collect_runtime_pattern_coverage(
                    resolver,
                    alternative,
                    domain,
                    covered,
                    catch_all,
                    uncertain,
                );
            }
        }
        PatternKind::Literal(_)
        | PatternKind::FloatConstant(_)
        | PatternKind::Hole
        | PatternKind::Rest(_) => *uncertain = true,
        PatternKind::Array(array) => {
            let MatchDomain::Tuple { elements, .. } = domain else {
                *uncertain = true;
                return;
            };
            if array.elements.len() != elements.len() {
                *uncertain = true;
                return;
            }
            if array.elements.iter().all(pattern_is_irrefutable) {
                *catch_all = true;
            } else {
                *uncertain = true;
            }
        }
    }
}

pub(super) fn structured_match_domain_size(domain: &MatchDomain) -> Option<usize> {
    match domain {
        MatchDomain::Boolean => Some(2),
        MatchDomain::Empty => Some(0),
        MatchDomain::Values(values) => Some(values.len()),
        MatchDomain::Types(members) => Some(members.len()),
        MatchDomain::Enum { members, .. } => Some(members.len()),
        MatchDomain::Tuple { elements, .. } => {
            elements.iter().try_fold(1usize, |total, element| {
                total.checked_mul(structured_match_domain_size(element)?)
            })
        }
        MatchDomain::Open { .. } => None,
    }
}

pub(super) fn collect_runtime_type_pattern_coverage(
    resolver: &mut Resolver,
    type_node: &TypeNode,
    domain: &MatchDomain,
    covered: &mut HashSet<String>,
    catch_all: &mut bool,
    uncertain: &mut bool,
) {
    if let MatchDomain::Values(values) = domain {
        if let Some(pattern_type) = resolver.static_type_for_annotation(type_node) {
            covered.extend(
                values
                    .iter()
                    .filter(|value| {
                        resolver.runtime_match_value_satisfies_type(value, pattern_type)
                    })
                    .cloned(),
            );
            return;
        }
    }
    if resolver.prelude_class_for_type_node(type_node) == Some("Boolean") {
        if matches!(domain, MatchDomain::Boolean) {
            *catch_all = true;
        } else {
            *uncertain = true;
        }
        return;
    }
    match &type_node.kind {
        TypeNodeKind::Wildcard => *catch_all = true,
        TypeNodeKind::Named { name, .. } => match domain {
            MatchDomain::Enum { name: expected, .. } if &name.name == expected => *catch_all = true,
            _ => *uncertain = true,
        },
        TypeNodeKind::Qualified { name, .. } => {
            let path = entity_name_key(name);
            match domain {
                MatchDomain::Enum {
                    name: expected,
                    members,
                } if path == *expected => *catch_all = true,
                MatchDomain::Enum {
                    name: expected,
                    members,
                } if members
                    .iter()
                    .any(|member| path == format!("{expected}.{member}")) =>
                {
                    let member = path.rsplit('.').next().unwrap_or(path.as_str());
                    covered.insert(member.to_owned());
                }
                _ => *uncertain = true,
            }
        }
        TypeNodeKind::Parenthesized(inner) => {
            collect_runtime_type_pattern_coverage(
                resolver, inner, domain, covered, catch_all, uncertain,
            );
        }
        _ => *uncertain = true,
    }
}

pub(super) fn collect_type_pattern_coverage(
    resolver: &Resolver,
    type_node: &TypeNode,
    domain: &MatchDomain,
    covered: &mut HashSet<String>,
    catch_all: &mut bool,
    uncertain: &mut bool,
) {
    if let MatchDomain::Types(members) = domain {
        if let Some(label) = resolver.prelude_class_for_type_node(type_node) {
            if members.contains(label) {
                covered.insert(label.to_owned());
            } else {
                *uncertain = true;
            }
            return;
        }
    }
    if resolver.prelude_class_for_type_node(type_node) == Some("Boolean") {
        if matches!(domain, MatchDomain::Boolean) {
            *catch_all = true;
        } else {
            *uncertain = true;
        }
        return;
    }
    match &type_node.kind {
        TypeNodeKind::Wildcard => *catch_all = true,
        TypeNodeKind::Infer { .. } => {
            if matches!(domain, MatchDomain::Open { .. }) {
                *uncertain = true;
            } else {
                *catch_all = true;
            }
        }
        TypeNodeKind::Literal(TypeLiteral::Boolean(value)) => {
            if matches!(domain, MatchDomain::Boolean) {
                covered.insert(value.to_string());
            } else {
                *uncertain = true;
            }
        }
        TypeNodeKind::Named { name, .. } => match domain {
            MatchDomain::Enum { name: expected, .. } if &name.name == expected => *catch_all = true,
            _ => *uncertain = true,
        },
        TypeNodeKind::Qualified { name, .. } => {
            let owner = name.segments.first().map(|segment| segment.name.as_str());
            let member = name.segments.last().map(|segment| segment.name.as_str());
            match (domain, owner, member) {
                (
                    MatchDomain::Enum {
                        name: expected,
                        members,
                    },
                    Some(owner),
                    Some(member),
                ) if owner == expected && members.contains(member) => {
                    covered.insert(member.to_owned());
                }
                _ => *uncertain = true,
            }
        }
        TypeNodeKind::Parenthesized(inner) => {
            collect_type_pattern_coverage(resolver, inner, domain, covered, catch_all, uncertain);
        }
        _ => *uncertain = true,
    }
}

pub(crate) fn inferred_type_names(type_node: &TypeNode) -> HashSet<String> {
    let mut names = HashSet::new();
    collect_inferred_type_names(type_node, &mut names);
    names
}

pub(super) fn type_node_contains_infer(type_node: &TypeNode) -> bool {
    !inferred_type_names(type_node).is_empty()
}

pub(super) fn merge_infer_bindings(
    bindings: &mut HashMap<String, usize>,
    incoming: HashMap<String, usize>,
) -> Option<()> {
    for (name, type_id) in incoming {
        if let Some(existing) = bindings.get(&name) {
            if *existing != type_id {
                return None;
            }
        } else {
            bindings.insert(name, type_id);
        }
    }
    Some(())
}

pub(super) fn match_pattern_binds_name(pattern: &Pattern, name: &str) -> bool {
    match &pattern.kind {
        PatternKind::Binding(identifier)
        | PatternKind::Type {
            binding: Some(identifier),
            ..
        } => identifier.name == name,
        PatternKind::Or(alternatives)
        | PatternKind::Array(ArrayPattern {
            elements: alternatives,
            ..
        }) => alternatives
            .iter()
            .any(|alternative| match_pattern_binds_name(alternative, name)),
        PatternKind::Enum { payload, .. } => payload.as_ref().is_some_and(|payload| {
            payload
                .iter()
                .any(|element| match_pattern_binds_name(element, name))
        }),
        PatternKind::Rest(inner) => match_pattern_binds_name(inner, name),
        PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::FloatConstant(_)
        | PatternKind::Type { binding: None, .. } => false,
    }
}

pub(super) fn match_pattern_binding_names(pattern: &Pattern) -> Vec<&str> {
    let mut names = Vec::new();
    collect_match_pattern_binding_names(pattern, &mut names);
    names
}

pub(super) fn collect_match_pattern_binding_names<'a>(
    pattern: &'a Pattern,
    names: &mut Vec<&'a str>,
) {
    match &pattern.kind {
        PatternKind::Binding(identifier)
        | PatternKind::Type {
            binding: Some(identifier),
            ..
        } => {
            if !names.contains(&identifier.name.as_str()) {
                names.push(identifier.name.as_str());
            }
        }
        PatternKind::Or(alternatives)
        | PatternKind::Array(ArrayPattern {
            elements: alternatives,
            ..
        }) => {
            for alternative in alternatives {
                collect_match_pattern_binding_names(alternative, names);
            }
        }
        PatternKind::Enum { payload, .. } => {
            if let Some(payload) = payload {
                for element in payload {
                    collect_match_pattern_binding_names(element, names);
                }
            }
        }
        PatternKind::Rest(inner) => collect_match_pattern_binding_names(inner, names),
        PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::FloatConstant(_)
        | PatternKind::Type { binding: None, .. } => {}
    }
}

pub(super) fn collect_inferred_type_names(type_node: &TypeNode, names: &mut HashSet<String>) {
    match &type_node.kind {
        TypeNodeKind::Infer { name, .. } => {
            names.insert(name.name.clone());
        }
        TypeNodeKind::Named { arguments, .. } | TypeNodeKind::Qualified { arguments, .. } => {
            for argument in arguments {
                collect_inferred_type_names(argument, names);
            }
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::Parenthesized(inner) => collect_inferred_type_names(inner, names),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            collect_inferred_type_names(object_type, names);
            collect_inferred_type_names(index_type, names);
        }
        TypeNodeKind::Tuple(elements)
        | TypeNodeKind::Union(elements)
        | TypeNodeKind::Intersection(elements) => {
            for element in elements {
                collect_inferred_type_names(element, names);
            }
        }
        TypeNodeKind::NamedTupleElement { type_node, .. } => {
            collect_inferred_type_names(type_node, names);
        }
        TypeNodeKind::Function(function) => {
            for parameter in &function.parameters {
                collect_inferred_type_names(&parameter.type_node, names);
            }
            collect_inferred_type_names(&function.type_node, names);
        }
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => {
            collect_inferred_type_names(check_type, names);
            collect_inferred_type_names(extends_type, names);
            collect_inferred_type_names(true_type, names);
            collect_inferred_type_names(false_type, names);
        }
        TypeNodeKind::Comparison { left, right, .. } => {
            collect_inferred_type_names(left, names);
            collect_inferred_type_names(right, names);
        }
        TypeNodeKind::Object(object) => {
            for member in &object.members {
                match &member.kind {
                    TypeMemberKind::Property(property) => {
                        collect_inferred_type_names(&property.type_node, names);
                    }
                    TypeMemberKind::Method(method)
                    | TypeMemberKind::Getter(method)
                    | TypeMemberKind::Setter(method) => {
                        for parameter in &method.parameters {
                            collect_inferred_type_names(&parameter.type_node, names);
                        }
                        if let Some(return_type) = &method.return_type {
                            collect_inferred_type_names(return_type, names);
                        }
                    }
                    TypeMemberKind::CallSignature(signature)
                    | TypeMemberKind::ConstructSignature(signature) => {
                        for parameter in &signature.parameters {
                            collect_inferred_type_names(&parameter.type_node, names);
                        }
                        collect_inferred_type_names(&signature.type_node, names);
                    }
                    TypeMemberKind::IndexSignature(signature) => {
                        collect_inferred_type_names(&signature.parameter_type, names);
                        collect_inferred_type_names(&signature.type_node, names);
                    }
                }
            }
        }
        TypeNodeKind::Mapped(mapped) => {
            collect_inferred_type_names(&mapped.constraint, names);
            if let Some(name_type) = &mapped.name_type {
                collect_inferred_type_names(name_type, names);
            }
            collect_inferred_type_names(&mapped.value_type, names);
        }
        TypeNodeKind::TemplateLiteral(template) => {
            for type_node in &template.types {
                collect_inferred_type_names(type_node, names);
            }
        }
        TypeNodeKind::Match(match_expression) => {
            collect_inferred_type_names(&match_expression.subject, names);
            for arm in &match_expression.arms {
                collect_inferred_type_names(&arm.pattern, names);
                if let Some(guard) = &arm.guard {
                    collect_inferred_type_names(guard, names);
                }
                match &arm.body {
                    TypeMatchArmBody::Type(type_node) => {
                        collect_inferred_type_names(type_node, names);
                    }
                    TypeMatchArmBody::Block(block) => {
                        for statement in &block.statements {
                            let type_node = match statement {
                                TypeMatchBlockStatement::Yield { type_node, .. }
                                | TypeMatchBlockStatement::Return { type_node, .. }
                                | TypeMatchBlockStatement::Expression { type_node, .. } => {
                                    type_node
                                }
                            };
                            collect_inferred_type_names(type_node, names);
                        }
                    }
                }
            }
        }
        TypeNodeKind::Wildcard | TypeNodeKind::Literal(_) | TypeNodeKind::TypeQuery(_) => {}
    }
}
