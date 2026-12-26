//! Contextual argument previews for literal-shaped arguments.
//!
//! Candidate selection previews each argument in isolation, so an array
//! literal such as `[["a", 1], ["b", 2]]` has no tuple context and widens to
//! `Array<Array<String | Int>>`. When an isolated match fails, these helpers
//! re-preview arguments against a candidate's parameter types so nested tuple
//! literals (for example `Map` constructor entries) gain their contextual
//! type before matching is retried.

use std::collections::HashMap;

use tsp_syntax::ast::{Argument, Expr, ExprKind};

use super::super::TypeChecker;
use crate::symbol::SymbolId;
use crate::ty::arena::{Type, TypeId};

use super::{ArgInfo, Candidate};

impl<'a> TypeChecker<'a> {
    /// Re-previews non-spread arguments against each candidate parameter.
    /// Returns `None` when no argument changes its inferred type.
    pub(super) fn contextual_infos(
        &mut self,
        candidate: &Candidate,
        infos: &[ArgInfo],
        explicit_type_args: &[TypeId],
        args: &[Argument],
    ) -> Option<Vec<ArgInfo>> {
        if infos.is_empty() || infos.len() > candidate.params.len() {
            return None;
        }
        if infos
            .iter()
            .any(|info| info.is_spread || info.is_trailing || info.from_tuple_spread)
        {
            return None;
        }
        let mut subst: HashMap<SymbolId, TypeId> = HashMap::new();
        for (index, argument) in explicit_type_args.iter().enumerate() {
            if let Some(symbol) = candidate
                .generics
                .get(index)
                .and_then(|generic| generic.symbol)
            {
                subst.insert(symbol, *argument);
            }
        }
        let mut changed = false;
        let mut contextual = infos.to_vec();
        for (position, info) in contextual.iter_mut().enumerate() {
            let param = candidate.params.get(position)?;
            if param.is_rest {
                continue;
            }
            let Some(expr_index) = info.expr_index else {
                continue;
            };
            let Some(arg) = args.get(expr_index) else {
                continue;
            };
            if !needs_context(&arg.expr) {
                continue;
            }
            let expected = self.substitute_type(param.ty, &subst);
            let Some(expected) = self.contextual_literal_expected(expected) else {
                continue;
            };
            let ty = self.preview_type_with_expected(&arg.expr, expected);
            if ty != info.ty && ty != TypeId::ERROR && ty != TypeId::UNKNOWN {
                info.ty = ty;
                changed = true;
            }
        }
        changed.then_some(contextual)
    }

    /// Shapes a parameter type into an expected type that drives literal
    /// element inference: iterables of elements are previewed as arrays.
    pub(super) fn contextual_literal_expected(&mut self, ty: TypeId) -> Option<TypeId> {
        if ty == TypeId::ERROR || ty == TypeId::UNKNOWN {
            return None;
        }
        if let Type::Union(members) = self.arena().get(ty).clone() {
            let candidates: Vec<TypeId> = members
                .into_iter()
                .filter(|member| !matches!(self.arena().get(*member), Type::Null | Type::Undefined))
                .collect();
            if candidates.len() == 1 {
                return self.contextual_literal_expected(candidates[0]);
            }
            return candidates
                .iter()
                .find_map(|member| self.contextual_literal_expected(*member));
        }
        if self.arena().array_element(ty).is_some()
            || matches!(self.arena().get(ty), Type::Tuple { .. })
            || self.is_string_like(ty)
        {
            return Some(ty);
        }
        let protocol = self.protocols.iterable?;
        let element = self
            .find_protocol_implementation(ty, protocol)?
            .first()
            .copied()?;
        Some(self.arena_mut().array(element, false))
    }

    fn preview_type_with_expected(&mut self, expr: &Expr, expected: TypeId) -> TypeId {
        let mark = self.result.diagnostics.len();
        let ty = self.check_expr(expr, Some(expected));
        self.result.diagnostics.truncate(mark);
        ty
    }
}

/// Whether `expr` is an array literal (possibly parenthesized).
pub(super) fn is_array_literal_expr(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Array(_) => true,
        ExprKind::Paren(inner) => is_array_literal_expr(inner),
        _ => false,
    }
}

/// Expressions whose synthesized type can change with a parameter context.
/// Calls are synthesized once when selecting among overloads. The common
/// single concrete candidate supplies context directly, including to calls.
pub(super) fn needs_context(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Paren(inner) => needs_context(inner),
        ExprKind::Literal(lit) => matches!(
            lit.kind,
            tsp_syntax::ast::LiteralKind::Int(_) | tsp_syntax::ast::LiteralKind::Float(_)
        ),
        ExprKind::Array(_) | ExprKind::ArrowFunction(_) => true,
        ExprKind::Unary { operand, .. } => needs_context(operand),
        ExprKind::Binary { left, right, .. } => needs_context(left) || needs_context(right),
        ExprKind::Conditional {
            then_branch,
            else_branch,
            ..
        } => needs_context(then_branch) || needs_context(else_branch),
        ExprKind::Match(_) => true,
        _ => false,
    }
}
