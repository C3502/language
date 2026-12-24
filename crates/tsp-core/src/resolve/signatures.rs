//! Resolver support: callable 签名构造、参数计数和显示名称。

use super::*;

pub(super) fn required_callable_parameter_count(contract: &CallableContract) -> usize {
    contract
        .parameters
        .iter()
        .rposition(|parameter| !parameter.optional && !parameter.is_rest)
        .map_or(0, |last| last + 1)
}

pub(super) fn maximum_callable_parameter_count(contract: &CallableContract) -> Option<usize> {
    contract
        .parameters
        .last()
        .is_some_and(|parameter| parameter.is_rest)
        .then_some(usize::MAX)
        .map_or(Some(contract.parameters.len()), |_| None)
}

pub(super) fn callable_parameter_for_argument(
    parameters: &[ParameterContract],
    index: usize,
) -> Option<&ParameterContract> {
    parameters
        .get(index)
        .or_else(|| parameters.last().filter(|parameter| parameter.is_rest))
}

pub(super) fn rest_element_type_node(type_node: &TypeNode) -> Option<&TypeNode> {
    match &type_node.kind {
        TypeNodeKind::Array(inner) => Some(inner),
        TypeNodeKind::Named { name, arguments }
            if matches!(name.name.as_str(), "Array" | "ReadonlyArray") && arguments.len() == 1 =>
        {
            arguments.first()
        }
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            rest_element_type_node(inner)
        }
        _ => None,
    }
}

pub(super) fn sequence_index_literal(expression: &Expression) -> Option<Option<i128>> {
    match &expression.kind {
        ExpressionKind::IntLiteral(text) => Some(literal_number_index(text)),
        ExpressionKind::Unary {
            operator: UnaryOperator::Negate,
            operand,
        } => sequence_index_literal(operand).map(|integer| integer.and_then(i128::checked_neg)),
        ExpressionKind::Unary {
            operator: UnaryOperator::Positive,
            operand,
        } => sequence_index_literal(operand),
        ExpressionKind::Parenthesized(inner) => sequence_index_literal(inner),
        _ => None,
    }
}

pub(super) fn literal_number_index(value: &str) -> Option<i128> {
    let normalized = value.replace('_', "");
    for (prefix, radix) in [
        ("0x", 16),
        ("0X", 16),
        ("0o", 8),
        ("0O", 8),
        ("0b", 2),
        ("0B", 2),
    ] {
        if let Some(digits) = normalized.strip_prefix(prefix) {
            return i128::from_str_radix(digits, radix).ok();
        }
    }
    if let Ok(index) = normalized.parse::<i128>() {
        return Some(index);
    }
    let value = normalized.parse::<f64>().ok()?;
    if !value.is_finite()
        || value.fract() != 0.0
        || value < i128::MIN as f64
        || value > i128::MAX as f64
    {
        return None;
    }
    Some(value as i128)
}

pub(super) fn direct_identifier(expression: &Expression) -> Option<&Identifier> {
    match &expression.kind {
        ExpressionKind::Identifier(identifier) => Some(identifier),
        ExpressionKind::Parenthesized(inner) => direct_identifier(inner),
        _ => None,
    }
}

pub(super) fn comparison_literal(condition: &Expression) -> Option<(&str, StaticType, bool)> {
    fn literal(expression: &Expression) -> Option<StaticType> {
        match &expression.kind {
            ExpressionKind::IntLiteral(value) => Some(StaticType::Literal(StaticLiteral::Int(
                normalized_number_literal(value),
            ))),
            ExpressionKind::FloatLiteral(value) => Some(StaticType::Literal(StaticLiteral::Float(
                canonical_float(value),
            ))),
            ExpressionKind::StringLiteral(value) => Some(StaticType::Literal(
                StaticLiteral::String(value.value.clone()),
            )),
            ExpressionKind::BooleanLiteral(value) => {
                Some(StaticType::Literal(StaticLiteral::Boolean(*value)))
            }
            ExpressionKind::NullLiteral => Some(StaticType::Null),
            ExpressionKind::UndefinedLiteral => Some(StaticType::Undefined),
            ExpressionKind::Parenthesized(inner) => literal(inner),
            _ => None,
        }
    }
    let ExpressionKind::Binary {
        left,
        right,
        operator,
    } = &condition.kind
    else {
        return None;
    };
    let equal = match operator {
        BinaryOperator::Equal | BinaryOperator::StrictEqual => true,
        BinaryOperator::NotEqual | BinaryOperator::StrictNotEqual => false,
        _ => return None,
    };
    let (name, literal) = direct_identifier(left)
        .zip(literal(right))
        .or_else(|| direct_identifier(right).zip(literal(left)))?;
    Some((&name.name, literal, equal))
}

pub(super) fn heritage_direct_identifier(heritage: &ClassHeritage) -> Option<&Identifier> {
    match heritage {
        ClassHeritage::Type(type_node) => type_node_direct_identifier(type_node),
        ClassHeritage::Expression(expression) => direct_identifier(expression),
    }
}

pub(super) fn type_node_direct_identifier(type_node: &TypeNode) -> Option<&Identifier> {
    match &type_node.kind {
        TypeNodeKind::Named { name, .. } => Some(name),
        TypeNodeKind::Parenthesized(inner) => type_node_direct_identifier(inner),
        _ => None,
    }
}

pub(super) fn member_access_callee(expression: &Expression) -> Option<(&Expression, &str, Span)> {
    match &expression.kind {
        ExpressionKind::Member {
            object, property, ..
        } => Some((object, property.name.as_str(), property.span)),
        ExpressionKind::Index { object, index, .. } => {
            let ExpressionKind::StringLiteral(property) = &index.kind else {
                return None;
            };
            Some((object, property.value.as_str(), property.span))
        }
        ExpressionKind::Parenthesized(inner) => member_access_callee(inner),
        _ => None,
    }
}

pub(super) fn collect_catch_pattern_type_nodes(
    pattern: &Pattern,
    types: &mut Vec<TypeNode>,
) -> bool {
    match &pattern.kind {
        PatternKind::Binding(_) => true,
        PatternKind::Type { type_node, .. } => {
            types.push(type_node.clone());
            false
        }
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .any(|alternative| collect_catch_pattern_type_nodes(alternative, types)),
        _ => false,
    }
}

pub(super) fn join_namespace_path(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_owned()
    } else {
        format!("{parent}.{name}")
    }
}

pub(super) fn display_namespace_path(path: &str) -> String {
    if !path.contains('#') {
        return path.to_owned();
    }
    path.split('.')
        .map(|segment| {
            segment
                .split_once("#scope")
                .or_else(|| segment.split_once("#block"))
                .map_or(segment, |(name, _)| name)
        })
        .collect::<Vec<_>>()
        .join(".")
}

pub(super) fn binding_pattern_identifiers(pattern: &BindingPattern) -> Vec<&Identifier> {
    let mut identifiers = Vec::new();
    match pattern {
        BindingPattern::Identifier(identifier) => identifiers.push(identifier),
        BindingPattern::Array(array) => {
            for element in &array.elements {
                match element {
                    ArrayBindingElement::Binding { pattern, .. } => {
                        identifiers.extend(binding_pattern_identifiers(pattern));
                    }
                    ArrayBindingElement::Hole(_) => {}
                    ArrayBindingElement::Rest(rest) => {
                        identifiers.extend(binding_pattern_identifiers(&rest.pattern));
                    }
                }
            }
        }
    }
    identifiers
}

pub(super) fn bind_signature_type_parameter(
    parameter: &mut TypeParameter,
    parameters: &HashSet<String>,
    qualify: &impl Fn(&Identifier, &[Identifier]) -> Option<String>,
) {
    for type_node in parameter
        .constraint
        .iter_mut()
        .chain(&mut parameter.default)
    {
        bind_signature_type(type_node, parameters, qualify);
    }
}

pub(super) fn bind_signature_function_type(
    type_parameters: &mut [TypeParameter],
    arguments: &mut [TypeFunctionParameter],
    return_type: Option<&mut TypeNode>,
    parameters: &HashSet<String>,
    qualify: &impl Fn(&Identifier, &[Identifier]) -> Option<String>,
) {
    let mut scoped_parameters = parameters.clone();
    scoped_parameters.extend(
        type_parameters
            .iter()
            .map(|parameter| parameter.name.name.clone()),
    );
    for parameter in type_parameters {
        bind_signature_type_parameter(parameter, &scoped_parameters, qualify);
    }
    for argument in arguments {
        bind_signature_type(&mut argument.type_node, &scoped_parameters, qualify);
    }
    if let Some(return_type) = return_type {
        bind_signature_type(return_type, &scoped_parameters, qualify);
    }
}

pub(super) fn bind_signature_type(
    type_node: &mut TypeNode,
    parameters: &HashSet<String>,
    qualify: &impl Fn(&Identifier, &[Identifier]) -> Option<String>,
) {
    let bind = |type_node: &mut TypeNode| bind_signature_type(type_node, parameters, qualify);
    let resolve = |root: &Identifier, suffix: &[Identifier]| {
        if root.quote_origin.is_none() && parameters.contains(&root.name) {
            return None;
        }
        qualify(root, suffix)
    };
    match &mut type_node.kind {
        TypeNodeKind::Named { name, arguments } => {
            arguments.iter_mut().for_each(bind);
            if let Some(canonical) = resolve(name, &[]) {
                *name = Identifier::new(name.span, canonical);
            }
        }
        TypeNodeKind::Qualified { name, arguments } => {
            arguments.iter_mut().for_each(bind);
            if let Some((root, suffix)) = name.segments.split_first() {
                if let Some(canonical) = resolve(root, suffix) {
                    type_node.kind = TypeNodeKind::Named {
                        name: Identifier::new(name.span, canonical),
                        arguments: std::mem::take(arguments),
                    };
                }
            }
        }
        TypeNodeKind::Array(inner)
        | TypeNodeKind::Readonly(inner)
        | TypeNodeKind::Optional(inner)
        | TypeNodeKind::Rest(inner)
        | TypeNodeKind::NamedTupleElement {
            type_node: inner, ..
        }
        | TypeNodeKind::Parenthesized(inner) => bind(inner),
        TypeNodeKind::Tuple(items)
        | TypeNodeKind::Union(items)
        | TypeNodeKind::Intersection(items) => items.iter_mut().for_each(bind),
        TypeNodeKind::IndexedAccess {
            object_type,
            index_type,
        } => {
            bind(object_type);
            bind(index_type);
        }
        TypeNodeKind::Infer { constraint, .. } => {
            if let Some(constraint) = constraint {
                bind(constraint);
            }
        }
        TypeNodeKind::Function(function) => bind_signature_function_type(
            &mut function.type_parameters,
            &mut function.parameters,
            Some(&mut function.type_node),
            parameters,
            qualify,
        ),
        TypeNodeKind::Conditional {
            check_type,
            extends_type,
            true_type,
            false_type,
        } => {
            let mut true_parameters = parameters.clone();
            true_parameters.extend(inferred_type_names(extends_type));
            bind(check_type);
            bind(extends_type);
            bind_signature_type(true_type, &true_parameters, qualify);
            bind(false_type);
        }
        TypeNodeKind::Comparison { left, right, .. } => {
            bind(left);
            bind(right);
        }
        TypeNodeKind::Object(object) => {
            for member in &mut object.members {
                match &mut member.kind {
                    TypeMemberKind::Property(property) => bind(&mut property.type_node),
                    TypeMemberKind::Method(method)
                    | TypeMemberKind::Getter(method)
                    | TypeMemberKind::Setter(method) => bind_signature_function_type(
                        &mut method.type_parameters,
                        &mut method.parameters,
                        method.return_type.as_mut(),
                        parameters,
                        qualify,
                    ),
                    TypeMemberKind::IndexSignature(signature) => {
                        bind(&mut signature.parameter_type);
                        bind(&mut signature.type_node);
                    }
                    TypeMemberKind::CallSignature(function)
                    | TypeMemberKind::ConstructSignature(function) => bind_signature_function_type(
                        &mut function.type_parameters,
                        &mut function.parameters,
                        Some(&mut function.type_node),
                        parameters,
                        qualify,
                    ),
                }
            }
        }
        TypeNodeKind::Mapped(mapped) => {
            bind(&mut mapped.constraint);
            let mut mapped_parameters = parameters.clone();
            mapped_parameters.insert(mapped.type_parameter.name.clone());
            if let Some(name_type) = &mut mapped.name_type {
                bind_signature_type(name_type, &mapped_parameters, qualify);
            }
            bind_signature_type(&mut mapped.value_type, &mapped_parameters, qualify);
        }
        TypeNodeKind::TemplateLiteral(template) => template.types.iter_mut().for_each(bind),
        TypeNodeKind::Wildcard
        | TypeNodeKind::Literal(_)
        | TypeNodeKind::TypeQuery(_)
        | TypeNodeKind::Match(_) => {}
    }
}

pub(super) fn callable_contract_signature(contract: &CallableContract) -> FunctionSignature {
    method_signature(
        &contract.type_parameters,
        &contract.parameters,
        alpha_normalized_type_node,
    )
}

pub(super) fn method_signature(
    type_parameters: &[TypeParameter],
    parameters: &[ParameterContract],
    mut normalize: impl FnMut(&TypeNode, &[String]) -> TypeNode,
) -> FunctionSignature {
    let type_parameter_names = type_parameters
        .iter()
        .map(|parameter| parameter.name.name.clone())
        .collect::<Vec<_>>();
    FunctionSignature {
        type_parameters: type_parameters
            .iter()
            .map(|parameter| alpha_normalized_type_parameter_key(parameter, &type_parameter_names))
            .collect(),
        parameters: parameters
            .iter()
            .map(|parameter| {
                let normalized_type = parameter
                    .type_node
                    .as_ref()
                    .map(|type_node| normalize(type_node, &type_parameter_names));
                ParameterSignature {
                    optional: parameter.optional,
                    is_rest: parameter.is_rest,
                    type_key: normalized_type.as_ref().map(type_key),
                    type_kind: normalized_type
                        .as_ref()
                        .map(parameter_type_kind)
                        .unwrap_or(ParameterTypeKind::Any),
                    type_node: parameter.type_node.clone(),
                }
            })
            .collect(),
    }
}

pub(super) fn merge_class_overloads(
    existing: &mut Vec<CallableContract>,
    declarations: Vec<CallableContract>,
) {
    // Expansions can give several overloads the same source span. Match each old
    // declaration at most once as the class is revisited with resolved types.
    let mut slots: HashMap<Span, Vec<usize>> = HashMap::new();
    for (index, previous) in existing.iter().enumerate().rev() {
        slots.entry(previous.span).or_default().push(index);
    }
    for declaration in declarations {
        if let Some(index) = slots.get_mut(&declaration.span).and_then(Vec::pop) {
            existing[index].parameters = declaration.parameters;
        } else {
            existing.push(declaration);
        }
    }
}

pub(super) fn parameter_infers_default(parameter: &Parameter) -> bool {
    parameter.type_node.is_none() && parameter.default_value.is_some()
}

pub(super) fn apply_default_parameter_types(
    contracts: &mut [CallableContract],
    inferred: &HashMap<Span, Vec<Option<TypeNode>>>,
) {
    for contract in contracts {
        if let Some(types) = inferred.get(&contract.span) {
            for (parameter, inferred) in contract.parameters.iter_mut().zip(types) {
                if let Some(inferred) = inferred {
                    parameter.type_node = Some(inferred.clone());
                }
            }
        }
    }
}

pub(super) fn update_callable_return_type(
    contracts: &mut [CallableContract],
    span: Span,
    inferred: usize,
) {
    for contract in contracts {
        if contract.span == span {
            contract.inferred_return_type = Some(inferred);
        }
    }
}

pub(super) fn parameter_type_kind(type_node: &TypeNode) -> ParameterTypeKind {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => match name.name.as_str() {
            "Int" if arguments.is_empty() => ParameterTypeKind::Int,
            "String" if arguments.is_empty() => ParameterTypeKind::String,
            "Boolean" if arguments.is_empty() => ParameterTypeKind::Boolean,
            "Float" if arguments.is_empty() => ParameterTypeKind::Float,
            "Symbol" if arguments.is_empty() => ParameterTypeKind::Symbol,
            "Array" if arguments.len() == 1 => {
                ParameterTypeKind::Array(Box::new(parameter_type_kind(&arguments[0])))
            }
            "ReadonlyArray" if arguments.len() == 1 => {
                ParameterTypeKind::ReadonlyArray(Box::new(parameter_type_kind(&arguments[0])))
            }
            "Promise" if !arguments.is_empty() => ParameterTypeKind::Promise {
                value: Box::new(parameter_type_kind(&arguments[0])),
                error: arguments
                    .get(1)
                    .map(parameter_type_kind)
                    .map(Box::new)
                    .unwrap_or_else(|| Box::new(ParameterTypeKind::Named("never".to_owned()))),
            },
            "Intersection" if arguments.len() >= 2 => {
                ParameterTypeKind::Intersection(arguments.iter().map(parameter_type_kind).collect())
            }
            "unknown" | "Object" => ParameterTypeKind::Any,
            _ => ParameterTypeKind::Named(name.name.clone()),
        },
        TypeNodeKind::Tuple(elements) => {
            ParameterTypeKind::Tuple(elements.iter().map(parameter_type_kind).collect::<Vec<_>>())
        }
        TypeNodeKind::Intersection(members) => {
            ParameterTypeKind::Intersection(members.iter().map(parameter_type_kind).collect())
        }
        TypeNodeKind::Array(inner) => {
            ParameterTypeKind::Array(Box::new(parameter_type_kind(inner)))
        }
        TypeNodeKind::Parenthesized(inner) | TypeNodeKind::Readonly(inner) => {
            parameter_type_kind(inner)
        }
        _ => ParameterTypeKind::Any,
    }
}

pub(super) fn required_parameter_count(signature: &FunctionSignature) -> usize {
    signature
        .parameters
        .iter()
        .rposition(|parameter| !parameter.is_rest && !parameter.optional)
        .map_or(0, |last| last + 1)
}

pub(super) fn maximum_parameter_count(signature: &FunctionSignature) -> Option<usize> {
    signature
        .parameters
        .iter()
        .any(|parameter| parameter.is_rest)
        .then_some(())
        .map_or(Some(signature.parameters.len()), |_| None)
}

pub(super) fn signature_accepts_argument_count(
    signature: &FunctionSignature,
    count: usize,
) -> bool {
    let minimum = required_parameter_count(signature);
    let maximum = maximum_parameter_count(signature);
    count >= minimum && maximum.is_none_or(|maximum| count <= maximum)
}

pub(super) fn parameter_access(parameter: &Parameter) -> MemberAccess {
    if parameter
        .modifiers
        .iter()
        .any(|modifier| matches!(modifier, ParameterModifier::Private))
    {
        MemberAccess::Private
    } else if parameter
        .modifiers
        .iter()
        .any(|modifier| matches!(modifier, ParameterModifier::Protected))
    {
        MemberAccess::Protected
    } else {
        MemberAccess::Public
    }
}

pub(super) fn display_member_name(class_name: &str, member_name: &str) -> String {
    if class_name.is_empty() {
        member_name.to_owned()
    } else {
        format!("{}.{}", class_name, member_name)
    }
}

pub(super) fn type_match_arm_key(arm: &TypeMatchArm) -> String {
    format!(
        "{}:{}:{}",
        type_key(&arm.pattern),
        arm.guard.as_ref().map(type_key).unwrap_or_default(),
        match &arm.body {
            TypeMatchArmBody::Type(type_node) => type_key(type_node),
            TypeMatchArmBody::Block(block) => block
                .statements
                .iter()
                .map(|statement| match statement {
                    TypeMatchBlockStatement::Yield { type_node, .. } => {
                        format!("yield({})", type_key(type_node))
                    }
                    TypeMatchBlockStatement::Return { type_node, .. } => {
                        format!("return({})", type_key(type_node))
                    }
                    TypeMatchBlockStatement::Expression {
                        type_node,
                        has_semicolon,
                        ..
                    } => format!("expression({},{has_semicolon})", type_key(type_node)),
                })
                .collect::<Vec<_>>()
                .join(","),
        }
    )
}
