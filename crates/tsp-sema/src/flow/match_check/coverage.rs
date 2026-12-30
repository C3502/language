//! Scrutinee-domain and arm-coverage analysis for match expressions.
//!
//! Inputs are one [`MatchExpr`] together with inferred expression types from
//! the checker. The domain expands booleans into `true`/`false`, enums into
//! variants, and unions into members; unguarded arms peel covered units from
//! the remaining set and surface missing units or unreachable arms.

use tsp_diagnostics::DiagnosticBag;
use tsp_syntax::ast::{
    FloatConstant, Ident, Literal, LiteralKind, MatchExpr, Pattern, PatternKind,
};

use crate::symbol::SymbolId;
use crate::ty::lower::{parse_float, parse_int, unescape_string};
use crate::ty::{LiteralTypeValue, Type, TypeId};

use super::super::FlowContext;
use super::or_bindings::validate_or_bindings;

// ----------------------------------------------------------------------
// Match analysis
// ----------------------------------------------------------------------

/// One value or group of values in the scrutinee domain.
#[derive(Clone, Debug)]
struct Unit {
    ty: TypeId,
    bool_value: Option<bool>,
    variant: Option<SymbolId>,
    enum_symbol: Option<SymbolId>,
    label: Option<String>,
}

impl Unit {
    fn display(&self, context: &FlowContext<'_>) -> String {
        self.label
            .clone()
            .unwrap_or_else(|| context.display(self.ty))
    }

    fn same_value(&self, other: &Unit) -> bool {
        self.ty == other.ty
            && self.bool_value == other.bool_value
            && self.variant == other.variant
            && self.enum_symbol == other.enum_symbol
    }
}

pub(super) fn check_match(
    context: &FlowContext<'_>,
    match_expr: &MatchExpr,
    diagnostics: &mut DiagnosticBag,
) {
    for arm in &match_expr.arms {
        validate_or_bindings(context, &arm.pattern, diagnostics);
    }
    let Some(scrutinee_ty) = context.expr_type(&match_expr.scrutinee) else {
        return;
    };
    if matches!(scrutinee_ty, TypeId::ERROR | TypeId::UNKNOWN) {
        return;
    }
    let original = match units_for_type(context, scrutinee_ty, 0) {
        Some(units) if !units.is_empty() => units,
        Some(_) => return,
        None => {
            context.error(
                diagnostics,
                "E4004",
                "match exhaustiveness analysis exceeded the maximum type depth".to_string(),
                match_expr.scrutinee.span,
                "exhaustiveness could not be proven within the nesting limit",
            );
            return;
        }
    };
    let mut remaining = original.clone();
    let mut covered_all_before = false;

    for arm in &match_expr.arms {
        let already_covered = covered_all_before || remaining.is_empty();
        if already_covered {
            context.error(
                diagnostics,
                "E4002",
                "unreachable match arm: previous arms already cover every value".to_string(),
                arm.span,
                "this arm can never match",
            );
            continue;
        }
        if arm.guard.is_some() {
            // Guarded arms neither cover values nor make later arms unreachable.
            continue;
        }
        let matches_remaining = remaining
            .iter()
            .any(|unit| pattern_covers_unit(context, &arm.pattern, unit, 0));
        if !matches_remaining {
            let matches_original = original
                .iter()
                .any(|unit| pattern_covers_unit(context, &arm.pattern, unit, 0));
            if matches_original {
                context.error(
                    diagnostics,
                    "E4002",
                    "unreachable match arm: this pattern only matches values already covered"
                        .to_string(),
                    arm.span,
                    "duplicate or subsumed pattern",
                );
                continue;
            }
        }
        let before = remaining.len();
        remaining.retain(|unit| !pattern_covers_unit(context, &arm.pattern, unit, 0));
        if remaining.len() < before && remaining.is_empty() {
            covered_all_before = true;
        }
    }

    if !remaining.is_empty() {
        let mut missing: Vec<String> = remaining.iter().map(|unit| unit.display(context)).collect();
        missing.sort();
        missing.dedup();
        let list = missing.join(", ");
        context.error(
            diagnostics,
            "E4001",
            format!("match expression is not exhaustive: missing {list}"),
            match_expr.span,
            format!("missing {list}"),
        );
    }
}

fn units_for_type(context: &FlowContext<'_>, ty: TypeId, depth: u32) -> Option<Vec<Unit>> {
    if depth > 16 {
        return None;
    }
    let arena = context.arena();
    match arena.get(ty) {
        Type::Never => Some(Vec::new()),
        Type::Union(members) => {
            let mut units = Vec::new();
            for &member in members {
                units.extend(units_for_type(context, member, depth + 1)?);
            }
            dedupe_units(&mut units);
            Some(units)
        }
        Type::Nominal { symbol, .. } => {
            let symbol = *symbol;
            if arena.well_known().is_boolean(symbol) {
                Some(vec![
                    Unit {
                        ty,
                        bool_value: Some(true),
                        variant: None,
                        enum_symbol: None,
                        label: Some("true".to_string()),
                    },
                    Unit {
                        ty,
                        bool_value: Some(false),
                        variant: None,
                        enum_symbol: None,
                        label: Some("false".to_string()),
                    },
                ])
            } else if let Some(info) = context.registry().enumeration(symbol) {
                let enum_name = context.symbols().symbol(symbol).name.clone();
                Some(
                    info.variants
                        .iter()
                        .map(|variant| Unit {
                            ty,
                            bool_value: None,
                            variant: Some(variant.symbol),
                            enum_symbol: Some(symbol),
                            label: Some(format!("{enum_name}.{}", variant.name)),
                        })
                        .collect(),
                )
            } else {
                Some(vec![simple_unit(ty)])
            }
        }
        Type::Literal(LiteralTypeValue::Bool(value)) => Some(vec![Unit {
            ty,
            bool_value: Some(*value),
            variant: None,
            enum_symbol: None,
            label: Some(value.to_string()),
        }]),
        _ => Some(vec![simple_unit(ty)]),
    }
}

fn simple_unit(ty: TypeId) -> Unit {
    Unit {
        ty,
        bool_value: None,
        variant: None,
        enum_symbol: None,
        label: None,
    }
}

fn dedupe_units(units: &mut Vec<Unit>) {
    let mut unique: Vec<Unit> = Vec::with_capacity(units.len());
    for unit in units.drain(..) {
        if !unique.iter().any(|existing| existing.same_value(&unit)) {
            unique.push(unit);
        }
    }
    *units = unique;
}

fn pattern_covers_unit(
    context: &FlowContext<'_>,
    pattern: &Pattern,
    unit: &Unit,
    depth: u32,
) -> bool {
    if depth > 32 {
        return false;
    }
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Ident { .. } => true,
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .any(|alternative| pattern_covers_unit(context, alternative, unit, depth + 1)),
        PatternKind::Type { name, .. } => type_pattern_covers(context, name, unit.ty),
        PatternKind::Literal(literal) => literal_covers_unit(context, literal, unit),
        PatternKind::FloatConstant(constant) => {
            float_constant_covers_unit(context, *constant, unit)
        }
        PatternKind::Enum { path, args } => {
            let Some(enum_symbol) = unit.enum_symbol else {
                return false;
            };
            let Some(info) = context.registry().enumeration(enum_symbol) else {
                return false;
            };
            let Some(unit_variant) = unit.variant else {
                return false;
            };
            let Some(variant_info) = info
                .variants
                .iter()
                .find(|variant| variant.symbol == unit_variant)
            else {
                return false;
            };
            let resolved = context
                .module_for_source(pattern.span.source)
                .and_then(|module| {
                    context
                        .analysis
                        .value_refs
                        .get(&(module, pattern.id))
                        .copied()
                });
            let last = path.parts.last().map(|part| part.name.as_str());
            let matches_variant = match resolved {
                Some(symbol) => symbol == variant_info.symbol,
                None => last == Some(variant_info.name.as_str()),
            };
            if !matches_variant {
                return false;
            }
            match (args, variant_info.payload.as_slice()) {
                (None, []) => true,
                (None, _) => false,
                (Some(args), payload) if args.len() == payload.len() => {
                    args.iter().zip(payload).all(|(arg, &payload_ty)| {
                        pattern_irrefutable(context, arg, payload_ty, depth + 1)
                    })
                }
                (Some(_), _) => false,
            }
        }
        PatternKind::Array { .. } => pattern_irrefutable(context, pattern, unit.ty, depth + 1),
    }
}

fn type_pattern_covers(context: &FlowContext<'_>, name: &Ident, ty: TypeId) -> bool {
    if matches!(ty, TypeId::ERROR | TypeId::UNKNOWN) {
        return false;
    }
    let Some(pattern_ty) = context
        .symbol_at_span(name.span)
        .and_then(|symbol| context.binding_type(symbol))
    else {
        return false;
    };
    if matches!(pattern_ty, TypeId::ERROR | TypeId::UNKNOWN) {
        return false;
    }
    context.is_assignable(ty, pattern_ty)
}

fn pattern_irrefutable(
    context: &FlowContext<'_>,
    pattern: &Pattern,
    ty: TypeId,
    depth: u32,
) -> bool {
    if depth > 32 {
        return false;
    }
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Ident { .. } => true,
        PatternKind::Type { name, .. } => type_pattern_covers(context, name, ty),
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .any(|alternative| pattern_irrefutable(context, alternative, ty, depth + 1)),
        PatternKind::Array { elements, rest } => {
            array_pattern_irrefutable(context, elements, rest.as_deref(), ty, depth + 1)
        }
        PatternKind::Literal(_) | PatternKind::FloatConstant(_) | PatternKind::Enum { .. } => false,
    }
}

fn array_pattern_irrefutable(
    context: &FlowContext<'_>,
    elements: &[Option<Pattern>],
    rest: Option<&Pattern>,
    ty: TypeId,
    depth: u32,
) -> bool {
    if depth > 32 {
        return false;
    }
    match context.arena().get(ty) {
        Type::Tuple {
            elements: tuple_elements,
            ..
        } => {
            let fixed_end = tuple_elements
                .iter()
                .position(|element| element.is_rest)
                .unwrap_or(tuple_elements.len());
            let fixed = &tuple_elements[..fixed_end];
            let variadic = tuple_elements
                .get(fixed_end)
                .filter(|element| element.is_rest);

            if elements.len() > fixed.len() {
                return false;
            }
            if !elements_match_slice(context, elements, &fixed[..elements.len()], depth + 1) {
                return false;
            }

            match (rest, variadic) {
                (None, None) => elements.len() == fixed.len(),
                (None, Some(_)) => false,
                (Some(rest), Some(variadic)) if elements.len() == fixed.len() => {
                    pattern_irrefutable_slice_tail(context, rest, variadic.ty, depth + 1)
                }
                (Some(rest), Some(_)) => pattern_irrefutable_unknown_type(rest, depth + 1),
                (Some(rest), None) => {
                    tuple_slice_irrefutable(context, rest, &fixed[elements.len()..], depth + 1)
                }
            }
        }
        Type::Nominal { symbol, args }
            if (context.arena().well_known().is_array(*symbol)
                || context.arena().well_known().is_readonly_array(*symbol))
                && args.len() == 1 =>
        {
            // Array<T>/ReadonlyArray<T> may have any length. Only a pure
            // `[...rest]` pattern can cover every empty and non-empty array.
            if !elements.is_empty() {
                return false;
            }
            rest.is_some_and(|rest| pattern_irrefutable(context, rest, ty, depth + 1))
        }
        _ => false,
    }
}

fn elements_match_slice(
    context: &FlowContext<'_>,
    elements: &[Option<Pattern>],
    tuple_elements: &[crate::ty::TupleElementType],
    depth: u32,
) -> bool {
    elements
        .iter()
        .zip(tuple_elements)
        .all(|(element, tuple_element)| {
            element.as_ref().is_none_or(|pattern| {
                pattern_irrefutable(context, pattern, tuple_element.ty, depth + 1)
            })
        })
}

fn tuple_slice_irrefutable(
    context: &FlowContext<'_>,
    pattern: &Pattern,
    slice: &[crate::ty::TupleElementType],
    depth: u32,
) -> bool {
    if depth > 32 {
        return false;
    }
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Ident { .. } => true,
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .any(|alternative| tuple_slice_irrefutable(context, alternative, slice, depth + 1)),
        PatternKind::Array { elements, rest } => {
            if elements.len() > slice.len() {
                return false;
            }
            if !elements_match_slice(context, elements, &slice[..elements.len()], depth + 1) {
                return false;
            }
            match rest.as_deref() {
                None => elements.len() == slice.len(),
                Some(rest) => {
                    tuple_slice_irrefutable(context, rest, &slice[elements.len()..], depth + 1)
                }
            }
        }
        PatternKind::Type { name, .. } => {
            // A tuple slice type is not a materialized arena type. Only a
            // single exact element can be checked directly; composite tails
            // remain conservatively non-irrefutable for type patterns.
            slice.len() == 1 && type_pattern_covers(context, name, slice[0].ty)
        }
        PatternKind::Literal(_) | PatternKind::FloatConstant(_) | PatternKind::Enum { .. } => false,
    }
}

fn pattern_irrefutable_slice_tail(
    context: &FlowContext<'_>,
    pattern: &Pattern,
    variadic_ty: TypeId,
    depth: u32,
) -> bool {
    if matches!(
        pattern.kind,
        PatternKind::Wildcard | PatternKind::Ident { .. }
    ) {
        return true;
    }
    if context.arena().array_element(variadic_ty).is_some() {
        pattern_irrefutable(context, pattern, variadic_ty, depth + 1)
    } else {
        pattern_irrefutable_unknown_type(pattern, depth + 1)
    }
}

fn pattern_irrefutable_unknown_type(pattern: &Pattern, depth: u32) -> bool {
    if depth > 32 {
        return false;
    }
    match &pattern.kind {
        PatternKind::Wildcard | PatternKind::Ident { .. } => true,
        PatternKind::Or(alternatives) => alternatives
            .iter()
            .any(|alternative| pattern_irrefutable_unknown_type(alternative, depth + 1)),
        _ => false,
    }
}

fn literal_covers_unit(context: &FlowContext<'_>, literal: &Literal, unit: &Unit) -> bool {
    let arena = context.arena();
    match &literal.kind {
        LiteralKind::Boolean(value) => unit.bool_value == Some(*value),
        LiteralKind::Null => {
            unit.variant.is_none()
                && unit.bool_value.is_none()
                && matches!(arena.get(unit.ty), Type::Null)
        }
        LiteralKind::Undefined => {
            unit.variant.is_none()
                && unit.bool_value.is_none()
                && matches!(arena.get(unit.ty), Type::Undefined)
        }
        LiteralKind::Int(raw) => {
            let Some(parsed) = parse_int(false, raw) else {
                return false;
            };
            let value = LiteralTypeValue::Int(parsed);
            matches_literal_type(arena.get(unit.ty), &value)
        }
        LiteralKind::Float(raw) => {
            let Some(parsed) = parse_float(false, raw) else {
                return false;
            };
            let value = LiteralTypeValue::float(parsed);
            matches_literal_type(arena.get(unit.ty), &value)
        }
        LiteralKind::String(raw) => {
            let value = LiteralTypeValue::String(unescape_string(raw));
            matches_literal_type(arena.get(unit.ty), &value)
        }
        LiteralKind::RegExp { .. } => false,
    }
}

fn matches_literal_type(ty: &Type, value: &LiteralTypeValue) -> bool {
    matches!(ty, Type::Literal(existing) if existing == value)
}

fn float_constant_covers_unit(
    context: &FlowContext<'_>,
    constant: FloatConstant,
    unit: &Unit,
) -> bool {
    let Type::Literal(LiteralTypeValue::FloatBits(bits)) = context.arena().get(unit.ty) else {
        return false;
    };
    let value = f64::from_bits(*bits);
    match constant {
        FloatConstant::NaN => value.is_nan(),
        FloatConstant::Infinity => value == f64::INFINITY,
        FloatConstant::NegInfinity => value == f64::NEG_INFINITY,
    }
}
