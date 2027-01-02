//! Tagged-template call checking.

use std::collections::HashSet;

use tsp_syntax::ast::{Expr, TemplateExpr, TemplatePart};

use super::super::TypeChecker;
use crate::symbol::SymbolId;
use crate::ty::arena::TypeId;

use super::{ArgInfo, CallCompletion, CalleeLookup, CalleeResolution, CandidateSelection};

impl<'a> TypeChecker<'a> {
    /// Checks a tagged template expression such as `` tag`a ${x}` ``.
    pub(crate) fn check_tagged_template(
        &mut self,
        expr: &Expr,
        tag: &Expr,
        template: &TemplateExpr,
        expected: Option<TypeId>,
    ) -> TypeId {
        let resolution = self.resolve_callee(tag, false, false);
        let CalleeResolution {
            lookup,
            is_super_constructor,
            label,
            ..
        } = resolution;

        let mut interpolations: Vec<&Expr> = Vec::new();
        let mut infos = vec![ArgInfo {
            ty: TypeId::UNKNOWN,
            closure_span: None,
            is_spread: false,
            spread_arity: None,
            is_trailing: false,
            expr_index: None,
            from_tuple_spread: false,
        }];
        for part in &template.parts {
            let TemplatePart::Interpolation(interpolation) = part else {
                continue;
            };
            let index = interpolations.len();
            interpolations.push(&interpolation.expr);
            let ty = self.preview_type(&interpolation.expr);
            infos.push(ArgInfo {
                ty,
                closure_span: Some(interpolation.expr.span),
                is_spread: interpolation.is_spread,
                spread_arity: interpolation
                    .is_spread
                    .then(|| super::matching::array_literal_length(&interpolation.expr))
                    .flatten(),
                is_trailing: false,
                expr_index: Some(index),
                from_tuple_spread: false,
            });
        }

        let candidates = match lookup {
            CalleeLookup::Unknown => {
                self.check_expressions_untyped(&interpolations);
                return TypeId::UNKNOWN;
            }
            CalleeLookup::Rejected => {
                self.check_expressions_untyped(&interpolations);
                return TypeId::ERROR;
            }
            CalleeLookup::NotCallable(ty) => {
                self.report_not_callable(ty, false, tag.span);
                self.check_expressions_untyped(&interpolations);
                return TypeId::ERROR;
            }
            CalleeLookup::Candidates(candidates) => vec![candidates],
            CalleeLookup::Union(groups) => groups,
        };
        let explicit = self.lower_type_arguments(&template.type_args);
        let mut returns = Vec::new();
        for group in &candidates {
            let Some((candidate, outcome)) = self.select_candidate(CandidateSelection {
                candidates: group,
                infos: &infos,
                explicit_type_args: &explicit,
                args: &[],
                expected,
                span: expr.span,
                label: &label,
            }) else {
                self.check_expressions_untyped(&interpolations);
                return TypeId::ERROR;
            };
            returns.push(self.check_selected_template(
                expr,
                &interpolations,
                &infos,
                candidate,
                outcome,
                is_super_constructor,
            ));
        }
        self.arena_mut().union(&returns)
    }

    fn check_selected_template(
        &mut self,
        expr: &Expr,
        interpolations: &[&Expr],
        infos: &[ArgInfo],
        candidate: super::Candidate,
        outcome: super::MatchOutcome,
        is_super_constructor: bool,
    ) -> TypeId {
        let generic_symbols: HashSet<SymbolId> = candidate
            .generics
            .iter()
            .filter_map(|generic| generic.symbol)
            .collect();
        let mut subst = outcome.subst.clone();
        let mut checked = vec![false; interpolations.len()];
        for (position, info) in infos.iter().enumerate().skip(1) {
            let Some(index) = info.expr_index else {
                continue;
            };
            if checked[index] {
                continue;
            }
            checked[index] = true;
            let interpolation = interpolations[index];
            if info.is_spread {
                self.check_expr(interpolation, None);
                continue;
            }
            let param_ref = outcome.arg_params.get(position).copied().flatten();
            let raw = param_ref.map(|reference| self.raw_param_type(&candidate, reference));
            let expected_ty = raw.and_then(|raw| {
                self.argument_expected_type(
                    &candidate,
                    param_ref,
                    raw,
                    &generic_symbols,
                    &subst,
                    interpolation,
                )
            });
            let checked_ty = self.check_expr(interpolation, expected_ty);
            if let Some(raw) = raw {
                let mut trial = subst.clone();
                if self.unify_inner(raw, checked_ty, &generic_symbols, &mut trial, 0) {
                    subst = trial;
                }
            }
        }
        for (index, interpolation) in interpolations.iter().enumerate() {
            if !checked[index] {
                self.check_expr(interpolation, None);
            }
        }

        self.complete_call(CallCompletion {
            expr: Some(expr),
            span: expr.span,
            candidate: &candidate,
            subst,
            optional_result: false,
            is_optional: false,
            is_super_constructor,
            extra_throws: TypeId::NEVER,
        })
    }
}
