//! Compile-time evaluation: 求值辅助：模式绑定、数值解析、缓存键和 span。

use super::*;
use evaluator::EvalError;
use evaluator::{Evaluator, ScalarKey};
use model::{FunctionKey, VALUE_BUDGET};

pub(super) fn annotated_eval_error(
    error: crate::annotations::ConstantEvaluationError,
) -> EvalError {
    let message = error.message;
    EvalError::new(error.span, message)
}

pub(crate) fn match_tail_expression(statement: &Statement) -> Option<&Expression> {
    let StatementKind::Expression(expression) = &statement.kind else {
        return None;
    };
    (!expression.has_semicolon
        && !matches!(
            strip_parenthesized(&expression.expression).kind,
            ExpressionKind::Yield(_)
        ))
    .then_some(&expression.expression)
}

pub(crate) fn iteration_keys<T>(
    array: Option<&EvalArray<T>>,
    units: Option<impl Iterator<Item = u16>>,
) -> Option<impl Iterator<Item = String>> {
    let length = array.map(EvalArray::len).or_else(|| Some(units?.count()))?;
    Some((0..length).map(|index| index.to_string()))
}

pub(super) fn assignment_binary_operator(operator: AssignmentOperator) -> BinaryOperator {
    match operator {
        AssignmentOperator::Assign => BinaryOperator::Equal,
        AssignmentOperator::AddAssign => BinaryOperator::Add,
        AssignmentOperator::SubtractAssign => BinaryOperator::Subtract,
        AssignmentOperator::MultiplyAssign => BinaryOperator::Multiply,
        AssignmentOperator::DivideAssign => BinaryOperator::Divide,
        AssignmentOperator::RemainderAssign => BinaryOperator::Remainder,
        AssignmentOperator::ExponentAssign => BinaryOperator::Exponent,
        AssignmentOperator::LogicalAndAssign => BinaryOperator::LogicalAnd,
        AssignmentOperator::LogicalOrAssign => BinaryOperator::LogicalOr,
        AssignmentOperator::NullishAssign => BinaryOperator::NullishCoalescing,
        AssignmentOperator::BitwiseAndAssign => BinaryOperator::BitwiseAnd,
        AssignmentOperator::BitwiseOrAssign => BinaryOperator::BitwiseOr,
        AssignmentOperator::BitwiseXorAssign => BinaryOperator::BitwiseXor,
        AssignmentOperator::ShiftLeftAssign => BinaryOperator::ShiftLeft,
        AssignmentOperator::ShiftRightAssign => BinaryOperator::ShiftRight,
        AssignmentOperator::UnsignedShiftRightAssign => BinaryOperator::UnsignedShiftRight,
    }
}

pub(super) fn bind_pattern<'a>(
    pattern: &BindingPattern,
    value: ConstantValue,
    bindings: &mut HashMap<String, ConstantValue>,
    evaluator: &mut Option<&mut Evaluator<'a, '_>>,
) -> Result<(), EvalError> {
    match pattern {
        BindingPattern::Identifier(identifier) => {
            bindings.insert(identifier.name.clone(), value);
            Ok(())
        }
        BindingPattern::Array(array) => {
            let ConstantValue::Array(values) = value else {
                return Err(EvalError::new(
                    pattern.span(),
                    "compile-time array bindings require an array value",
                ));
            };
            for (index, element) in array.elements.iter().enumerate() {
                let element_value = values
                    .snapshot()
                    .get(index)
                    .cloned()
                    .unwrap_or(ConstantValue::Undefined);
                match element {
                    crate::ast::ArrayBindingElement::Binding {
                        pattern,
                        default_value,
                        ..
                    } => {
                        if matches!(element_value, ConstantValue::Undefined) {
                            if let (Some(default_value), Some(evaluator)) =
                                (default_value, evaluator.as_deref_mut())
                            {
                                let value = evaluator.evaluate_expression(default_value)?;
                                let mut nested = Some(evaluator);
                                bind_pattern(pattern, value, bindings, &mut nested)?;
                            } else if let Some(default_value) = default_value {
                                bind_pattern(
                                    pattern,
                                    ConstantValue::String(default_value.span.start.to_string()),
                                    bindings,
                                    &mut None,
                                )?;
                            } else {
                                bind_pattern(pattern, element_value, bindings, evaluator)?;
                            }
                        } else {
                            bind_pattern(pattern, element_value, bindings, evaluator)?;
                        }
                    }
                    crate::ast::ArrayBindingElement::Rest(rest) => {
                        let rest_value = ConstantValue::Array(
                            values
                                .snapshot()
                                .get(index..)
                                .unwrap_or_default()
                                .to_vec()
                                .into(),
                        );
                        bind_pattern(&rest.pattern, rest_value, bindings, evaluator)?;
                    }
                    crate::ast::ArrayBindingElement::Hole(_) => {}
                }
            }
            Ok(())
        }
    }
}

pub(super) fn parse_number(text: &str, span: Span) -> Result<ConstantValue, EvalError> {
    crate::annotations::parse_int_literal(text)
        .map(ConstantValue::Int)
        .ok_or_else(|| EvalError::new(span, "compile-time integer literal is invalid"))
}

pub(super) fn parse_bigint(text: &str, span: Span) -> Result<ConstantValue, EvalError> {
    crate::annotations::parse_float_literal(text)
        .filter(|value| value.is_finite())
        .map(ConstantValue::Float)
        .ok_or_else(|| EvalError::new(span, "compile-time float literal is not finite"))
}

pub(super) fn type_node_name(node: &TypeNode) -> String {
    match &node.kind {
        TypeNodeKind::Named { name, .. } => name.name.clone(),
        TypeNodeKind::Qualified { name, .. } => name
            .segments
            .iter()
            .map(|segment| segment.name.as_str())
            .collect::<Vec<_>>()
            .join("."),
        _ => String::new(),
    }
}

pub(super) fn value_size(value: &ConstantValue) -> usize {
    pub(super) fn shallow_size(value: &ConstantValue) -> usize {
        match value {
            ConstantValue::String(text) => 1 + text.len(),
            ConstantValue::UnpairedString(text) => 1 + std::mem::size_of_val(text.units()),
            ConstantValue::Float(value) => 1 + std::mem::size_of_val(value),
            _ => 1,
        }
    }

    let (first, owner) = match value {
        ConstantValue::Array(array) => (array.snapshot(), Some(array.id())),
        ConstantValue::Annotation { arguments, .. } => (arguments.as_slice().into(), None),
        value => return shallow_size(value),
    };
    let mut size = 1;
    let mut active = HashSet::new();
    active.extend(owner);
    let mut stack = vec![(first, 0, owner)];
    while let Some((values, index, owner)) = stack.last_mut() {
        let Some(value) = values.get(*index) else {
            if let Some(owner) = owner {
                active.remove(owner);
            }
            stack.pop();
            continue;
        };
        *index += 1;
        size += shallow_size(value);
        match value {
            ConstantValue::Array(array) if active.insert(array.id()) => {
                let children = (array.snapshot(), 0, Some(array.id()));
                stack.push(children);
            }
            ConstantValue::Annotation { arguments, .. } => {
                let children = (arguments.as_slice().into(), 0, None);
                stack.push(children);
            }
            _ => {}
        }
        if size > VALUE_BUDGET {
            break;
        }
    }
    size
}

pub(super) fn scalar_key(value: &ConstantValue) -> Option<ScalarKey> {
    Some(match value {
        ConstantValue::Int(n) => ScalarKey::Int(*n),
        ConstantValue::String(s) => ScalarKey::String(s.clone()),
        ConstantValue::UnpairedString(s) => ScalarKey::UnpairedString(s.clone()),
        ConstantValue::Float(n) => ScalarKey::Float(n.to_bits()),
        ConstantValue::Boolean(b) => ScalarKey::Boolean(*b),
        ConstantValue::Null => ScalarKey::Null,
        ConstantValue::Undefined => ScalarKey::Undefined,
        ConstantValue::Enum { name, member } => ScalarKey::Enum(name.clone(), member.clone()),
        ConstantValue::Array(_) | ConstantValue::Annotation { .. } => return None,
    })
}

pub(super) fn function_key_name(key: &FunctionKey) -> &str {
    match key {
        FunctionKey::Local { name, .. } => name,
        FunctionKey::Namespace { local, .. } => local,
        FunctionKey::Module { local, .. } => local,
    }
}

pub(super) fn arm_pattern_span(pattern: &PatternKind) -> Span {
    match pattern {
        PatternKind::Binding(identifier) => identifier.span,
        PatternKind::Literal(literal) => match literal {
            PatternLiteral::String(literal) => literal.span,
            _ => Span::empty(0),
        },
        PatternKind::FloatConstant(identifier) => identifier.span,
        PatternKind::Type { binding, .. } => binding
            .as_ref()
            .map_or(Span::empty(0), |identifier| identifier.span),
        PatternKind::Or(patterns) => patterns
            .first()
            .map_or(Span::empty(0), |pattern| arm_pattern_span(&pattern.kind)),
        PatternKind::Array(pattern) => pattern.span,
        PatternKind::Enum { name, .. } => name.span,
        PatternKind::Rest(pattern) => arm_pattern_span(&pattern.kind),
        PatternKind::Wildcard | PatternKind::Hole => Span::empty(0),
    }
}
