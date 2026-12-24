//! Resolver support: resolver 通用辅助：模式绑定类型、导入绑定、运算符和签名策略。

use super::*;

pub(super) fn match_pattern_binding_types(
    resolver: &mut Resolver,
    pattern: &Pattern,
    subject_type: Option<usize>,
) -> HashMap<String, usize> {
    let mut types = HashMap::new();
    match &pattern.kind {
        PatternKind::Binding(identifier) => {
            if let Some(type_id) = subject_type {
                types.insert(identifier.name.clone(), type_id);
            }
        }
        PatternKind::Type {
            binding: Some(identifier),
            type_node,
        } => {
            let pattern_type = resolver.static_type_for_annotation(type_node);
            let binding_type = resolver
                .narrow_to_pattern_type(subject_type, pattern_type)
                .or(pattern_type);
            if let Some(type_id) = binding_type {
                types.insert(identifier.name.clone(), type_id);
            }
        }
        PatternKind::Or(alternatives)
        | PatternKind::Array(ArrayPattern {
            elements: alternatives,
            ..
        }) => {
            for alternative in alternatives {
                for (name, type_id) in
                    match_pattern_binding_types(resolver, alternative, subject_type)
                {
                    types.insert(name, type_id);
                }
            }
        }
        PatternKind::Enum {
            payload: Some(payload),
            ..
        } => {
            for element in payload {
                for (name, type_id) in match_pattern_binding_types(resolver, element, subject_type)
                {
                    types.insert(name, type_id);
                }
            }
        }
        PatternKind::Rest(inner) => {
            for (name, type_id) in match_pattern_binding_types(resolver, inner, subject_type) {
                types.insert(name, type_id);
            }
        }
        PatternKind::Wildcard
        | PatternKind::Hole
        | PatternKind::Literal(_)
        | PatternKind::FloatConstant(_)
        | PatternKind::Type { binding: None, .. }
        | PatternKind::Enum { payload: None, .. } => {}
    }
    types
}

pub(super) fn alternative_span(alternatives: &[Pattern]) -> Span {
    match alternatives {
        [first, .., last] => Span::new(first.span.start, last.span.end),
        [only] => only.span,
        [] => Span::new(0, 0),
    }
}

pub(super) fn import_bindings(import: &ImportDeclaration) -> Vec<&Identifier> {
    if import.is_type_only {
        return Vec::new();
    }

    let mut bindings = Vec::new();
    if let Some(default_import) = &import.default_import {
        bindings.push(default_import);
    }
    if let Some(namespace_import) = &import.namespace_import {
        bindings.push(namespace_import);
    }
    for specifier in &import.named_imports {
        if specifier.is_type_only {
            continue;
        }
        let local = specifier
            .local
            .as_ref()
            .or_else(|| specifier.imported.as_identifier())
            .expect("string import names require an explicit local binding");
        bindings.push(local);
    }
    bindings
}

pub(super) fn import_type_bindings(import: &ImportDeclaration) -> Vec<&Identifier> {
    let mut bindings = Vec::new();
    if let Some(default_import) = &import.default_import {
        bindings.push(default_import);
    }
    if let Some(namespace_import) = &import.namespace_import {
        bindings.push(namespace_import);
    }
    for specifier in &import.named_imports {
        let local = specifier
            .local
            .as_ref()
            .or_else(|| specifier.imported.as_identifier())
            .expect("string import names require an explicit local binding");
        bindings.push(local);
    }
    bindings
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum BlockFlow {
    Returns,
    FallsThrough,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OperatorTypeResolution {
    Known(usize),
    Unsupported,
    Unknown,
}

pub(super) struct StaticCallArgument<'a> {
    pub(super) ty: Option<usize>,
    pub(super) expression: Option<&'a Expression>,
}

pub(super) enum StaticCallFailure {
    ArgumentCount,
    TypeArgumentCount,
    Inference(CallInferenceFailure),
    Ambiguous,
}

pub(super) struct OverloadSpecificity {
    pub(super) parameter_types: Vec<Option<usize>>,
    pub(super) has_rest: bool,
    pub(super) optional: usize,
    pub(super) generics: usize,
}

impl OverloadSpecificity {
    pub(super) fn new(
        generics: usize,
        parameters: impl Iterator<Item = (Option<usize>, bool, bool)>,
    ) -> Self {
        let mut parameter_types = Vec::new();
        let mut optional = 0;
        let mut has_rest = false;
        for (ty, is_optional, is_rest) in parameters {
            parameter_types.push(ty);
            optional += usize::from(is_optional);
            has_rest |= is_rest;
        }
        Self {
            parameter_types,
            optional,
            has_rest,
            generics,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) enum CallInferenceFailure {
    Conflict {
        parameter: String,
        first: usize,
        second: usize,
    },
    Constraint {
        parameter: String,
        argument: usize,
        constraint: usize,
    },
    Argument {
        index: usize,
        expected: usize,
        actual: usize,
    },
    Unresolved {
        parameter: String,
    },
}

pub(super) fn binary_operator_protocol(
    operator: BinaryOperator,
) -> Option<(&'static str, &'static str)> {
    let protocol = crate::operator::binary_protocol(operator)?;
    Some((protocol.name(), protocol.method_name()))
}

pub(super) fn compound_assignment_binary_operator(
    operator: AssignmentOperator,
) -> Option<BinaryOperator> {
    Some(match operator {
        AssignmentOperator::Assign
        | AssignmentOperator::LogicalAndAssign
        | AssignmentOperator::LogicalOrAssign
        | AssignmentOperator::NullishAssign => return None,
        AssignmentOperator::AddAssign => BinaryOperator::Add,
        AssignmentOperator::SubtractAssign => BinaryOperator::Subtract,
        AssignmentOperator::MultiplyAssign => BinaryOperator::Multiply,
        AssignmentOperator::DivideAssign => BinaryOperator::Divide,
        AssignmentOperator::RemainderAssign => BinaryOperator::Remainder,
        AssignmentOperator::ExponentAssign => BinaryOperator::Exponent,
        AssignmentOperator::BitwiseAndAssign => BinaryOperator::BitwiseAnd,
        AssignmentOperator::BitwiseOrAssign => BinaryOperator::BitwiseOr,
        AssignmentOperator::BitwiseXorAssign => BinaryOperator::BitwiseXor,
        AssignmentOperator::ShiftLeftAssign => BinaryOperator::ShiftLeft,
        AssignmentOperator::ShiftRightAssign => BinaryOperator::ShiftRight,
        AssignmentOperator::UnsignedShiftRightAssign => BinaryOperator::UnsignedShiftRight,
    })
}

pub(super) fn unary_operator_protocol(operator: UnaryOperator) -> (&'static str, &'static str) {
    let protocol = crate::operator::unary_protocol(operator);
    (protocol.name(), protocol.method_name())
}

pub(super) fn function_type_signature(type_node: &TypeNode) -> Option<&TypeFunction> {
    match &type_node.kind {
        TypeNodeKind::Function(function) if !function.is_construct => Some(function),
        TypeNodeKind::Parenthesized(inner) => function_type_signature(inner),
        _ => None,
    }
}

pub(super) fn expression_boolean_literal(expression: &Expression) -> Option<bool> {
    match &expression.kind {
        ExpressionKind::BooleanLiteral(value) => Some(*value),
        ExpressionKind::Parenthesized(inner) => expression_boolean_literal(inner),
        _ => None,
    }
}

pub(super) fn is_reference_type(static_type: &StaticType) -> bool {
    matches!(
        static_type,
        StaticType::Object
            | StaticType::Namespace(_)
            | StaticType::Function { .. }
            | StaticType::Tuple(_)
            | StaticType::ReadonlyTuple(_)
            | StaticType::Array(_)
            | StaticType::ReadonlyArray(_)
            | StaticType::Promise { .. }
            | StaticType::Class(_)
            | StaticType::GenericClass { .. }
            | StaticType::Interface(_)
            | StaticType::GenericInterface { .. }
    )
}

pub(super) fn static_function_minimum_arity(signature: &StaticFunctionSignature) -> usize {
    signature
        .parameters
        .iter()
        .rposition(|parameter| !parameter.optional && !parameter.is_rest)
        .map_or(0, |last| last + 1)
}

pub(super) fn static_function_maximum_arity(signature: &StaticFunctionSignature) -> Option<usize> {
    if signature
        .parameters
        .last()
        .is_some_and(|parameter| parameter.is_rest)
    {
        None
    } else {
        Some(signature.parameters.len())
    }
}

pub(super) fn is_standard_class(name: &str) -> bool {
    stdlib::is_constructor(name)
}

pub(super) fn proof_type_variable_name(type_node: &TypeNode) -> Option<String> {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } if arguments.is_empty() => Some(name.name.clone()),
        TypeNodeKind::Parenthesized(inner) => proof_type_variable_name(inner),
        _ => None,
    }
}

pub(super) fn type_parameter_arity(type_parameters: &[TypeParameter]) -> TypeArity {
    let required = type_parameters
        .iter()
        .position(|parameter| parameter.default.is_some())
        .unwrap_or(type_parameters.len());
    TypeArity {
        required,
        total: type_parameters.len(),
    }
}

pub(super) fn standard_contract_type_parameters(
    contract: stdlib::StdTypeContract,
) -> Vec<TypeParameter> {
    contract
        .type_parameters
        .iter()
        .filter_map(|declaration| {
            let (declaration, default) = declaration
                .split_once('=')
                .map_or((*declaration, None), |(left, right)| {
                    (left.trim(), Some(right.trim()))
                });
            let (name, constraint) = declaration
                .split_once(" extends ")
                .map_or((declaration.trim(), None), |(left, right)| {
                    (left.trim(), Some(right.trim()))
                });
            if name.is_empty() {
                return None;
            }
            Some(TypeParameter {
                span: Span::empty(0),
                name: Identifier::new(Span::empty(0), name),
                constraint: constraint.and_then(std_type_node),
                default: default.and_then(std_type_node),
            })
        })
        .collect()
}

pub(super) fn standard_member_parameter_type_node(parameter: &str) -> Option<TypeNode> {
    let (_, type_node) = parameter.split_once(':')?;
    let type_node = type_node.trim();
    std_type_node(type_node.strip_prefix("...").unwrap_or(type_node))
}

pub(super) fn pattern_is_irrefutable(pattern: &Pattern) -> bool {
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Hole | PatternKind::Binding(_) => true,
        PatternKind::Rest(inner) => pattern_is_irrefutable(inner),
        PatternKind::Or(alternatives) => alternatives.iter().any(pattern_is_irrefutable),
        _ => false,
    }
}

pub(super) fn match_expression_is_simple_read(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Identifier(_)
        | ExpressionKind::IntLiteral(_)
        | ExpressionKind::FloatLiteral(_)
        | ExpressionKind::StringLiteral(_)
        | ExpressionKind::BooleanLiteral(_)
        | ExpressionKind::NullLiteral
        | ExpressionKind::UndefinedLiteral => true,
        ExpressionKind::Parenthesized(inner) => match_expression_is_simple_read(inner),
        _ => false,
    }
}

pub(super) fn match_arm_is_simple_read(body: &MatchArmBody) -> bool {
    match body {
        MatchArmBody::Expression(expression) => match_expression_is_simple_read(expression),
        MatchArmBody::Block(block) => {
            for statement in &block.statements {
                match &statement.kind {
                    StatementKind::Expression(expression)
                        if !match_expression_is_simple_read(&expression.expression) =>
                    {
                        return false;
                    }
                    StatementKind::Return(return_statement) => {
                        return return_statement
                            .argument
                            .as_ref()
                            .is_none_or(match_expression_is_simple_read);
                    }
                    StatementKind::Variable(variable)
                        if variable.declarations.iter().any(|declaration| {
                            !matches!(declaration.pattern, BindingPattern::Identifier(_))
                                || declaration.initializer.as_ref().is_some_and(|initializer| {
                                    !match_expression_is_simple_read(initializer)
                                })
                        }) =>
                    {
                        return false;
                    }
                    StatementKind::Expression(_)
                    | StatementKind::Variable(_)
                    | StatementKind::Empty => {}
                    _ => return false,
                }
            }
            true
        }
    }
}
