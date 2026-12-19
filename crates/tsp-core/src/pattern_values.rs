use crate::annotations::{
    apply_constant_binary, apply_constant_unary, parse_float_literal, parse_int_literal,
    ConstantValue,
};
use crate::ast::{EnumDeclaration, Expression, ExpressionKind};
use std::collections::HashMap;

pub(crate) fn matches_special_number(name: &str, value: f64) -> bool {
    match name {
        "NaN" => value.is_nan(),
        "Infinity" => value == f64::INFINITY,
        "-Infinity" => value == f64::NEG_INFINITY,
        _ => false,
    }
}

/// Known discriminants of a constant enum. An unknown initializer breaks the
/// auto-increment sequence until the next known numeric initializer.
pub(crate) fn enum_values(decl: &EnumDeclaration) -> HashMap<&str, ConstantValue> {
    let mut values = HashMap::new();
    if decl.category() != crate::ast::EnumCategory::Constant {
        return values;
    }
    // The resolver qualifies imported declarations as "module::Namespace.Enum".
    let owner = decl
        .name
        .name
        .rsplit([':', '.'])
        .next()
        .unwrap_or(&decl.name.name);
    let mut next_int: Option<i64> = Some(0);
    for member in &decl.members {
        let value = match &member.initializer {
            Some(expr) => enum_initializer(expr, owner, &values),
            None => next_int.map(ConstantValue::Int),
        };
        next_int = match &value {
            Some(ConstantValue::Int(number)) => number.checked_add(1),
            _ => None,
        };
        if let Some(
            value @ (ConstantValue::Int(_) | ConstantValue::Float(_) | ConstantValue::String(_)),
        ) = value
        {
            values.insert(member.name.name.as_str(), value);
        }
    }
    values
}

fn enum_initializer(
    expr: &Expression,
    owner: &str,
    values: &HashMap<&str, ConstantValue>,
) -> Option<ConstantValue> {
    match &expr.kind {
        ExpressionKind::IntLiteral(text) => parse_int_literal(text).map(ConstantValue::Int),
        ExpressionKind::FloatLiteral(text) => parse_float_literal(text).map(ConstantValue::Float),
        ExpressionKind::StringLiteral(text) => Some(ConstantValue::String(text.value.clone())),
        ExpressionKind::Member {
            object,
            property,
            optional: false,
        } if matches!(&object.kind, ExpressionKind::Identifier(name) if name.name == owner) => {
            values.get(property.name.as_str()).cloned()
        }
        ExpressionKind::Parenthesized(inner) => enum_initializer(inner, owner, values),
        ExpressionKind::Unary { operator, operand } => {
            let value = enum_initializer(operand, owner, values)?;
            apply_constant_unary(*operator, value, expr.span).ok()
        }
        ExpressionKind::Binary {
            operator,
            left,
            right,
        } => {
            let left = enum_initializer(left, owner, values)?;
            let right = enum_initializer(right, owner, values)?;
            apply_constant_binary(*operator, left, right, expr.span).ok()
        }
        _ => None,
    }
}

pub(crate) fn same_enum_member(decl: &EnumDeclaration, first: &str, second: &str) -> bool {
    if first == second {
        return true;
    }
    let values = enum_values(decl);
    match (values.get(first), values.get(second)) {
        (Some(ConstantValue::Int(a)), Some(ConstantValue::Int(b))) => a == b,
        (Some(ConstantValue::Float(a)), Some(ConstantValue::Float(b))) => {
            a == b || (a.is_nan() && b.is_nan())
        }
        (Some(ConstantValue::String(a)), Some(ConstantValue::String(b))) => a == b,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::StatementKind;

    #[test]
    fn numbers_bare_constants_from_zero_and_resumes_after_an_initializer() {
        for (source, expected) in [
            ("enum Fruit { Apple, Orange }", vec![0i64, 1]),
            ("enum Code { First, Second = 7, Next }", vec![0i64, 7, 8]),
        ] {
            let file = crate::parse(source).unwrap();
            let StatementKind::Enum(declaration) = &file.statements[0].kind else {
                panic!("expected enum")
            };
            let values = enum_values(declaration);
            for (member, number) in declaration.members.iter().zip(expected) {
                assert_eq!(
                    values[member.name.name.as_str()],
                    ConstantValue::Int(number)
                );
            }
        }
    }
}
