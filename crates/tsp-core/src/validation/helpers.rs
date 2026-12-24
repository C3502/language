//! Validation: helpers.

use super::*;

pub(super) fn is_valid_assignment_target(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Identifier(_) => true,
        ExpressionKind::Member { .. } | ExpressionKind::Index { .. } => {
            is_valid_simple_assignment_target(expression)
        }
        ExpressionKind::Parenthesized(inner) => is_valid_simple_assignment_target(inner),
        ExpressionKind::ArrayLiteral(elements) => {
            let rest = elements
                .iter()
                .position(|element| matches!(element, ArrayElement::Spread(_)));
            if rest.is_some_and(|index| index + 1 != elements.len()) {
                return false;
            }
            elements.iter().all(|element| match element {
                ArrayElement::Expression(expression) => {
                    is_valid_array_assignment_element(expression)
                }
                ArrayElement::Spread(spread) => is_valid_assignment_target(&spread.argument),
                ArrayElement::Hole => true,
            })
        }
        _ => false,
    }
}

pub(super) fn is_valid_array_assignment_element(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Assignment {
            target,
            operator: AssignmentOperator::Assign,
            ..
        } => is_valid_assignment_target(target),
        _ => is_valid_assignment_target(expression),
    }
}

pub(super) fn is_valid_update_target(expression: &Expression) -> bool {
    is_valid_simple_assignment_target(expression)
}

pub(super) fn is_valid_simple_assignment_target(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Identifier(_) => true,
        ExpressionKind::Member {
            object, optional, ..
        }
        | ExpressionKind::Index {
            object, optional, ..
        } => !optional && !target_path_contains_optional_chain(object),
        ExpressionKind::Parenthesized(inner) => is_valid_simple_assignment_target(inner),
        _ => false,
    }
}

pub(super) fn target_path_contains_optional_chain(expression: &Expression) -> bool {
    match &expression.kind {
        ExpressionKind::Member {
            object, optional, ..
        }
        | ExpressionKind::Index {
            object, optional, ..
        } => *optional || target_path_contains_optional_chain(object),
        ExpressionKind::Call {
            callee, optional, ..
        } => *optional || target_path_contains_optional_chain(callee),
        ExpressionKind::New { callee, .. } => target_path_contains_optional_chain(callee),
        _ => false,
    }
}

pub(super) fn is_readonly_type_operand(type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Array(_) | TypeNodeKind::Tuple(_) => true,
        TypeNodeKind::Parenthesized(inner) => is_readonly_type_operand(inner),
        _ => false,
    }
}

pub(super) fn type_node_is_never(type_node: &TypeNode) -> bool {
    match &type_node.kind {
        TypeNodeKind::Named { name, arguments } => name.name == "never" && arguments.is_empty(),
        TypeNodeKind::Parenthesized(inner) => type_node_is_never(inner),
        _ => false,
    }
}

pub(super) fn is_type_computation_condition(condition: &TypeNode) -> bool {
    match &condition.kind {
        TypeNodeKind::Parenthesized(inner) => is_type_computation_condition(inner),
        TypeNodeKind::Literal(TypeLiteral::Boolean(_)) | TypeNodeKind::Comparison { .. } => true,
        _ => false,
    }
}
