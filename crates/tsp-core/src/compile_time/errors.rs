//! Compile-time evaluation: 求值错误、可选链和调用参数辅助。

use super::*;
use evaluator::EvalError;

pub(crate) fn into_constant_error(error: EvalError) -> crate::annotations::ConstantEvaluationError {
    crate::annotations::ConstantEvaluationError::new_with_code(
        error.span,
        COMPILE_TIME_DIAGNOSTIC_CODE,
        error.message,
    )
}

// None means that a link short-circuited. A live link may itself produce undefined.
pub(crate) type ChainValue = Option<ConstantValue>;

pub(crate) fn chain_receiver(value: ChainValue, optional: bool) -> ChainValue {
    value.filter(|value| {
        !optional || !matches!(value, ConstantValue::Null | ConstantValue::Undefined)
    })
}

// Grouping ends propagation, but the grouped callee still needs to be evaluated.
pub(crate) fn callee_contains_optional_link(expression: &Expression) -> bool {
    match &strip_parenthesized(expression).kind {
        ExpressionKind::Member {
            object, optional, ..
        }
        | ExpressionKind::Index {
            object, optional, ..
        } => *optional || callee_contains_optional_link(object),
        ExpressionKind::Call {
            callee, optional, ..
        } => *optional || callee_contains_optional_link(callee),
        _ => false,
    }
}

pub(crate) fn evaluate_call_arguments<'e, E>(
    arguments: &'e [CallArgument],
    mut evaluate: impl FnMut(&'e Expression) -> Result<ConstantValue, E>,
    invalid_spread: impl Fn(Span) -> E,
) -> Result<Vec<ConstantValue>, E> {
    let mut values = Vec::with_capacity(arguments.len());
    for argument in arguments {
        match argument {
            CallArgument::Expression(expression) => values.push(evaluate(expression)?),
            CallArgument::Spread(spread) => {
                let ConstantValue::Array(items) = evaluate(&spread.argument)? else {
                    return Err(invalid_spread(spread.span));
                };
                values.extend(items.snapshot().iter().cloned());
            }
        }
    }
    Ok(values)
}

pub(super) fn namespace_callee(callee: &Expression) -> Option<(&Identifier, &str)> {
    let (object, name) = match &strip_parenthesized(callee).kind {
        ExpressionKind::Member {
            object, property, ..
        } => (object, property.name.as_str()),
        ExpressionKind::Index { object, index, .. } => {
            let ExpressionKind::StringLiteral(key) = &strip_parenthesized(index).kind else {
                return None;
            };
            (object, key.value.as_str())
        }
        _ => return None,
    };
    let ExpressionKind::Identifier(namespace) = &strip_parenthesized(object).kind else {
        return None;
    };
    Some((namespace, name))
}

pub(crate) fn strip_parenthesized(mut expression: &Expression) -> &Expression {
    while let ExpressionKind::Parenthesized(inner) = &expression.kind {
        expression = inner;
    }
    expression
}
