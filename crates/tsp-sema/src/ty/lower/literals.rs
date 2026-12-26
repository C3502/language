//! Literal type lowering and numeric/string literal parsing.

use tsp_syntax::ast::LiteralType;

use super::TypeLowerer;
use crate::ty::arena::{LiteralTypeValue, Type, TypeId};

impl<'a> TypeLowerer<'a> {
    pub(super) fn lower_literal(&mut self, literal: &LiteralType) -> TypeId {
        match literal {
            LiteralType::Int {
                negative,
                raw,
                span,
            } => match parse_int(*negative, raw) {
                Some(v) => self
                    .world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::Int(v))),
                None => self.fail(
                    "E2103",
                    format!("invalid numeric literal type `{raw}`"),
                    *span,
                ),
            },
            LiteralType::Float {
                negative,
                raw,
                span,
            } => match parse_float(*negative, raw) {
                Some(v) => self
                    .world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::float(v))),
                None => self.fail(
                    "E2103",
                    format!("invalid numeric literal type `{raw}`"),
                    *span,
                ),
            },
            LiteralType::String { raw, .. } => {
                self.world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::String(
                        tsp_syntax::decode_string_literal(raw),
                    )))
            }
            LiteralType::Boolean { value, .. } => self
                .world
                .arena
                .intern(Type::Literal(LiteralTypeValue::Bool(*value))),
            LiteralType::Null(_) => TypeId::NULL,
            LiteralType::Undefined(_) => TypeId::UNDEFINED,
        }
    }
}
pub(crate) fn parse_int(negative: bool, raw: &str) -> Option<i64> {
    let cleaned: String = raw.chars().filter(|&c| c != '_').collect();
    let (negative, digits) = cleaned
        .strip_prefix('-')
        .map_or((negative, cleaned.as_str()), |rest| (true, rest));
    let digits = digits.to_ascii_lowercase();
    let (radix, digits) = if let Some(r) = digits.strip_prefix("0x") {
        (16, r)
    } else if let Some(r) = digits.strip_prefix("0b") {
        (2, r)
    } else if let Some(r) = digits.strip_prefix("0o") {
        (8, r)
    } else {
        (10, digits.as_str())
    };
    let magnitude = u128::from_str_radix(digits, radix).ok()?;
    if negative {
        if magnitude == i64::MAX as u128 + 1 {
            Some(i64::MIN)
        } else {
            (magnitude <= i64::MAX as u128).then(|| -(magnitude as i64))
        }
    } else {
        (magnitude <= i64::MAX as u128).then_some(magnitude as i64)
    }
}
pub(crate) fn parse_float(negative: bool, raw: &str) -> Option<f64> {
    let mut cleaned: String = raw.chars().filter(|&c| c != '_').collect();
    if negative && !cleaned.starts_with('-') {
        cleaned.insert(0, '-');
    }
    cleaned.parse().ok()
}
