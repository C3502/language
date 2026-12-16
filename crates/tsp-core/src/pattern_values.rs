use crate::annotations::{
    apply_constant_binary, apply_constant_unary, parse_number_literal, ConstantValue,
};
use crate::ast::{EnumDeclaration, Expression, ExpressionKind};
use std::collections::HashMap;
use std::fmt::Write;

/// Canonical decimal spelling of a lexer-validated BigInt literal. The radix
/// conversion uses base 10^9 limbs so static matching has no machine-word limit.
pub(crate) fn canonical_bigint(text: &str) -> String {
    let text = text.replace('_', "");
    let digits = text.trim_start_matches('-').trim_end_matches('n');
    let (radix, digits) = match digits.as_bytes() {
        [b'0', b'x' | b'X', ..] => (16, &digits[2..]),
        [b'0', b'o' | b'O', ..] => (8, &digits[2..]),
        [b'0', b'b' | b'B', ..] => (2, &digits[2..]),
        _ => (10, digits),
    };
    let digits = digits.trim_start_matches('0');
    if digits.is_empty() {
        return "0n".into();
    }
    let mut result = String::from(if text.starts_with('-') { "-" } else { "" });
    if radix == 10 {
        result.push_str(digits);
    } else {
        const BASE: u64 = 1_000_000_000;
        let mut limbs = vec![0u64];
        for digit in digits.chars() {
            let Some(digit) = digit.to_digit(radix) else {
                return text;
            };
            let mut carry = u64::from(digit);
            for limb in &mut limbs {
                let product = *limb * u64::from(radix) + carry;
                *limb = product % BASE;
                carry = product / BASE;
            }
            if carry != 0 {
                limbs.push(carry);
            }
        }
        let mut limbs = limbs.into_iter().rev();
        result.push_str(&limbs.next().unwrap().to_string());
        for limb in limbs {
            write!(result, "{limb:09}").unwrap();
        }
    }
    result.push('n');
    result
}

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
    let mut next_number = Some(0.0);
    for member in &decl.members {
        let value = match &member.initializer {
            Some(expr) => enum_initializer(expr, owner, &values),
            None => next_number.map(ConstantValue::Number),
        };
        next_number = match &value {
            Some(ConstantValue::Number(number)) => Some(number + 1.0),
            _ => None,
        };
        if let Some(value @ (ConstantValue::Number(_) | ConstantValue::String(_))) = value {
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
        ExpressionKind::NumberLiteral(text) => {
            parse_number_literal(text).map(ConstantValue::Number)
        }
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
        (Some(ConstantValue::Number(a)), Some(ConstantValue::Number(b))) => {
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
            ("enum Fruit { Apple, Orange }", vec![0.0, 1.0]),
            (
                "enum Code { Number, String = 7, Next }",
                vec![0.0, 7.0, 8.0],
            ),
        ] {
            let file = crate::parse(source).unwrap();
            let StatementKind::Enum(declaration) = &file.statements[0].kind else {
                panic!("expected enum")
            };
            let values = enum_values(declaration);
            for (member, number) in declaration.members.iter().zip(expected) {
                assert_eq!(
                    values[member.name.name.as_str()],
                    ConstantValue::Number(number)
                );
            }
        }
    }
}
