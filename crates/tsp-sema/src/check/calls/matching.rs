//! Argument preparation, candidate matching, and overload ranking.

use std::collections::{HashMap, HashSet};

use tsp_syntax::ast::{Argument, BlockStmt, Expr};

use super::super::TypeChecker;
use crate::symbol::SymbolId;
use crate::ty::arena::{Type, TypeId};
use crate::ty::lower::TypeEnv;

use super::{ArgInfo, Candidate, CandidateSelection, MatchOutcome, ParamRef, RejectReason};

/// Exact length of an array literal after flattening nested literal spreads.
/// Any expression whose length cannot be proven statically yields `None`.
pub(super) fn array_literal_length(expr: &Expr) -> Option<usize> {
    match &expr.kind {
        tsp_syntax::ast::ExprKind::Paren(inner) => array_literal_length(inner),
        tsp_syntax::ast::ExprKind::Array(elements) => {
            elements.iter().try_fold(0usize, |total, element| {
                let length = match element {
                    None => 1,
                    Some(element) if element.is_spread => array_literal_length(&element.expr)?,
                    Some(_) => 1,
                };
                Some(total + length)
            })
        }
        _ => None,
    }
}

impl<'a> TypeChecker<'a> {
    pub(super) fn preview_type(&mut self, expr: &Expr) -> TypeId {
        let mark = self.result.diagnostics.len();
        let ty = self.synth_expr(expr);
        self.result.diagnostics.truncate(mark);
        ty
    }

    pub(super) fn prepare_arguments(
        &mut self,
        args: &[Argument],
        trailing_closure: Option<&BlockStmt>,
        single: Option<&Candidate>,
        param_offset: usize,
    ) -> (Vec<ArgInfo>, Vec<bool>) {
        let mut infos = Vec::new();
        let mut checked = Vec::with_capacity(args.len());
        let positional = args.iter().all(|arg| !arg.is_spread);
        for (index, arg) in args.iter().enumerate() {
            let contextual = !arg.is_spread && super::context::needs_context(&arg.expr);
            let contextual_candidate =
                single.filter(|candidate| positional && candidate.generics.is_empty());
            let placed = contextual_candidate.and_then(|candidate| {
                let (position, param) = candidate
                    .params
                    .get(index + param_offset)
                    .map(|param| (index + param_offset, param))
                    .or_else(|| {
                        candidate
                            .params
                            .last()
                            .filter(|param| param.is_rest)
                            .map(|param| (candidate.params.len() - 1, param))
                    })?;
                let reference = if param.is_rest {
                    ParamRef::Rest(position)
                } else {
                    ParamRef::Fixed(position)
                };
                Some((candidate, position, reference))
            });
            let mut expected = placed.and_then(|(candidate, _, reference)| {
                self.argument_expected_type(
                    candidate,
                    Some(reference),
                    self.raw_param_type(candidate, reference),
                    &HashSet::new(),
                    &HashMap::new(),
                    &arg.expr,
                )
            });
            let throws_slot = placed.is_some_and(|(candidate, position, _)| {
                candidate.throws_params.contains(&position)
            });
            if throws_slot {
                // A parameter listed by `@Forward` accepts callbacks that
                // throw; their errors are forwarded to this call's caller.
                expected = expected.map(|ty| self.widen_callback_throws(ty));
            }
            let inject_slot = placed.is_some_and(|(candidate, position, _)| {
                candidate.inject_params.contains(&position)
            });
            let deferred = contextual && expected.is_none();
            let ty = if deferred {
                self.preview_type(&arg.expr)
            } else if inject_slot {
                self.check_expr_allowing_capabilities(&arg.expr, expected)
            } else {
                self.check_expr(&arg.expr, expected)
            };
            // An overload-set argument may need a projection once the
            // winning candidate supplies its callable parameter type.
            checked.push(
                !deferred
                    && (expected.is_some()
                        || arg.is_spread
                        || !matches!(self.arena().get(ty), Type::OverloadSet(_))),
            );
            if arg.is_spread {
                if let Type::Tuple { elements, .. } = self.arena().get(ty).clone() {
                    for element in elements {
                        let element_ty = if element.is_rest {
                            self.arena()
                                .array_element(element.ty)
                                .unwrap_or(TypeId::UNKNOWN)
                        } else {
                            element.ty
                        };
                        infos.push(ArgInfo {
                            ty: element_ty,
                            closure_span: None,
                            is_spread: false,
                            spread_arity: None,
                            is_trailing: false,
                            expr_index: Some(index),
                            from_tuple_spread: true,
                        });
                    }
                    continue;
                }
                if !self.is_spread_iterable(ty) {
                    if ty != TypeId::UNKNOWN && ty != TypeId::ERROR {
                        let display = self.display(ty);
                        self.error(
                            "E3057",
                            format!("type `{display}` is not iterable in a spread position"),
                            arg.span,
                        );
                    }
                    infos.push(ArgInfo {
                        ty: TypeId::ERROR,
                        closure_span: None,
                        is_spread: true,
                        spread_arity: array_literal_length(&arg.expr),
                        is_trailing: false,
                        expr_index: Some(index),
                        from_tuple_spread: false,
                    });
                } else {
                    infos.push(ArgInfo {
                        ty,
                        closure_span: None,
                        is_spread: true,
                        spread_arity: array_literal_length(&arg.expr),
                        is_trailing: false,
                        expr_index: Some(index),
                        from_tuple_spread: false,
                    });
                }
            } else {
                infos.push(ArgInfo {
                    ty,
                    closure_span: Some(arg.span),
                    is_spread: false,
                    spread_arity: None,
                    is_trailing: false,
                    expr_index: Some(index),
                    from_tuple_spread: false,
                });
            }
        }
        if trailing_closure.is_some() {
            infos.push(ArgInfo {
                ty: TypeId::UNKNOWN,
                closure_span: None,
                is_spread: false,
                spread_arity: None,
                is_trailing: true,
                expr_index: None,
                from_tuple_spread: false,
            });
        }
        (infos, checked)
    }

    pub(super) fn is_spread_iterable(&self, ty: TypeId) -> bool {
        if matches!(ty, TypeId::UNKNOWN | TypeId::ERROR | TypeId::NEVER) {
            return true;
        }
        self.array_element_of(ty).is_some()
            || self.is_string_like(ty)
            || matches!(self.arena().get(ty), Type::Tuple { .. })
    }

    pub(super) fn arg_unify_type(
        &mut self,
        ty: TypeId,
        span: Option<tsp_diagnostics::Span>,
    ) -> TypeId {
        match span {
            Some(span) => self.attach_closure_row(ty, span),
            None => ty,
        }
    }

    pub(super) fn match_candidate(
        &mut self,
        candidate: &Candidate,
        infos: &[ArgInfo],
        explicit_type_args: &[TypeId],
        expected: Option<TypeId>,
    ) -> Result<MatchOutcome, RejectReason> {
        if explicit_type_args.len() > candidate.declared_generics {
            return Err(RejectReason::ExplicitArity);
        }
        let generic_symbols: HashSet<SymbolId> = candidate
            .generics
            .iter()
            .filter_map(|generic| generic.symbol)
            .collect();
        let mut subst = HashMap::new();
        for (index, argument) in explicit_type_args.iter().enumerate() {
            if let Some(symbol) = candidate
                .generics
                .get(index)
                .and_then(|generic| generic.symbol)
            {
                subst.insert(symbol, *argument);
            }
        }
        let declared_subst = subst.clone();
        if let Some(expected) = expected {
            let mut trial = subst.clone();
            if self.unify_inner(
                candidate.return_type,
                expected,
                &generic_symbols,
                &mut trial,
                0,
            ) {
                subst = trial;
            }
        }
        let expected_bound = subst != declared_subst;
        let mut outcome = match self.match_parameters(candidate, infos, &generic_symbols, subst) {
            Ok(outcome) => outcome,
            Err(RejectReason::NoMatch) if expected_bound => {
                // Contextual inference from the expected return type may bind
                // a generic that the parameters can only resolve differently
                // (for example `flatMap`'s `FlattenElement`). Retry with only
                // the explicit type arguments when that binding conflicts.
                self.match_parameters(candidate, infos, &generic_symbols, declared_subst)?
            }
            Err(reason) => return Err(reason),
        };
        if let Some(expected) = expected {
            let return_type = self.refine_return_type(candidate, &outcome.subst);
            let mut trial = outcome.subst.clone();
            if self.unify_inner(return_type, expected, &generic_symbols, &mut trial, 0) {
                outcome.subst = trial;
            }
        }
        Ok(outcome)
    }

    fn match_parameters(
        &mut self,
        candidate: &Candidate,
        infos: &[ArgInfo],
        generic_symbols: &HashSet<SymbolId>,
        subst: HashMap<SymbolId, TypeId>,
    ) -> Result<MatchOutcome, RejectReason> {
        let mut outcome = MatchOutcome {
            subst,
            omitted: 0,
            uses_rest: false,
            adaptations: 0,
            arg_params: Vec::with_capacity(infos.len()),
            trailing_param: None,
        };
        let mut param_index = 0usize;
        for info in infos {
            if info.is_trailing {
                let Some((param_ref, next)) = self.place_trailing_closure(
                    candidate,
                    param_index,
                    generic_symbols,
                    &mut outcome,
                ) else {
                    return Err(RejectReason::NoMatch);
                };
                outcome.trailing_param = Some(param_ref);
                outcome.arg_params.push(Some(param_ref));
                param_index = next;
                continue;
            }
            if info.is_spread {
                if !self.place_spread_argument(
                    candidate,
                    info.ty,
                    info.spread_arity,
                    generic_symbols,
                    &mut outcome,
                    &mut param_index,
                ) {
                    return Err(RejectReason::NoMatch);
                }
                outcome.arg_params.push(None);
                continue;
            }
            let Some(param) = candidate.params.get(param_index).copied() else {
                return Err(RejectReason::NoMatch);
            };
            if param.is_rest {
                let raw = self.rest_element(param.ty);
                let arg_ty = self.arg_unify_type(info.ty, info.closure_span);
                let mut trial = outcome.subst.clone();
                if !self.unify_inner(raw, arg_ty, generic_symbols, &mut trial, 0) {
                    return Err(RejectReason::NoMatch);
                }
                outcome.subst = trial;
                outcome.uses_rest = true;
                outcome.arg_params.push(Some(ParamRef::Rest(param_index)));
                continue;
            }
            let arg_ty = self.arg_unify_type(info.ty, info.closure_span);
            let expected_ty = self.substitute_type(param.ty, &outcome.subst);
            if self.literal_adapts_to(arg_ty, expected_ty) {
                outcome.adaptations += 1;
            }
            let mut trial = outcome.subst.clone();
            if !self.unify_inner(param.ty, arg_ty, generic_symbols, &mut trial, 0) {
                return Err(RejectReason::NoMatch);
            }
            outcome.subst = trial;
            outcome.arg_params.push(Some(ParamRef::Fixed(param_index)));
            param_index += 1;
        }
        while let Some(param) = candidate.params.get(param_index).copied() {
            if param.is_rest {
                break;
            }
            if param.is_optional {
                outcome.omitted += 1;
                param_index += 1;
            } else {
                return Err(RejectReason::NoMatch);
            }
        }
        Ok(outcome)
    }

    pub(super) fn place_trailing_closure(
        &mut self,
        candidate: &Candidate,
        start: usize,
        generics: &HashSet<SymbolId>,
        outcome: &mut MatchOutcome,
    ) -> Option<(ParamRef, usize)> {
        let mut index = start;
        while let Some(param) = candidate.params.get(index).copied() {
            if param.is_rest {
                let raw = self.rest_element(param.ty);
                let substituted = self.substitute_type(raw, &outcome.subst);
                if self.is_trailing_closure_target(substituted, generics) {
                    outcome.uses_rest = true;
                    return Some((ParamRef::Rest(index), index + 1));
                }
                return None;
            }
            let substituted = self.substitute_type(param.ty, &outcome.subst);
            if self.is_trailing_closure_target(substituted, generics) {
                return Some((ParamRef::Fixed(index), index + 1));
            }
            if param.is_optional {
                outcome.omitted += 1;
                index += 1;
                continue;
            }
            return None;
        }
        None
    }

    pub(super) fn is_trailing_closure_target(
        &mut self,
        ty: TypeId,
        generics: &HashSet<SymbolId>,
    ) -> bool {
        if matches!(ty, TypeId::UNKNOWN | TypeId::ERROR | TypeId::NEVER) {
            return true;
        }
        match self.arena().get(ty).clone() {
            Type::TypeParam { symbol, .. } => {
                if generics.contains(&symbol) {
                    return true;
                }
                match self
                    .find_type_param_decl(symbol)
                    .and_then(|param| param.constraint)
                {
                    Some(constraint) => {
                        let scope = self
                            .world
                            .type_param_scopes
                            .get(&symbol)
                            .copied()
                            .unwrap_or(self.module_scope);
                        let env = TypeEnv::new(scope);
                        let lowered = self.lower_type_in(&constraint, &env);
                        self.is_trailing_closure_target(lowered, generics)
                    }
                    None => true,
                }
            }
            Type::Union(members) | Type::Intersection(members) => members
                .iter()
                .any(|member| self.is_trailing_closure_target(*member, generics)),
            _ => match self.callable_of_type(ty) {
                Some(callable) => {
                    !callable.is_async
                        && callable
                            .params
                            .iter()
                            .filter(|param| !param.is_optional && !param.is_rest)
                            .count()
                            == 0
                }
                None => false,
            },
        }
    }

    pub(super) fn place_spread_argument(
        &mut self,
        candidate: &Candidate,
        spread_ty: TypeId,
        spread_arity: Option<usize>,
        generics: &HashSet<SymbolId>,
        outcome: &mut MatchOutcome,
        param_index: &mut usize,
    ) -> bool {
        let element_ty = if matches!(spread_ty, TypeId::UNKNOWN | TypeId::ERROR) {
            TypeId::UNKNOWN
        } else if let Some(element) = self.array_element_of(spread_ty) {
            element
        } else if self.is_string_like(spread_ty) {
            self.string_type()
        } else {
            TypeId::UNKNOWN
        };
        if element_ty == TypeId::UNKNOWN || element_ty == TypeId::ERROR {
            if let Some(count) = spread_arity {
                for _ in 0..count {
                    let Some(param) = candidate.params.get(*param_index).copied() else {
                        return false;
                    };
                    if param.is_rest {
                        outcome.uses_rest = true;
                        *param_index += 1;
                        return true;
                    }
                    *param_index += 1;
                }
                return true;
            }
            while let Some(param) = candidate.params.get(*param_index).copied() {
                if param.is_rest {
                    outcome.uses_rest = true;
                    *param_index += 1;
                    break;
                }
                if param.is_optional {
                    outcome.omitted += 1;
                }
                *param_index += 1;
            }
            outcome.uses_rest = true;
            return true;
        }

        if let Some(count) = spread_arity {
            let mut consumed = 0usize;
            while consumed < count {
                let Some(param) = candidate.params.get(*param_index).copied() else {
                    return false;
                };
                if param.is_rest {
                    let raw = self.rest_element(param.ty);
                    let mut trial = outcome.subst.clone();
                    if !self.unify_inner(raw, element_ty, generics, &mut trial, 0) {
                        return false;
                    }
                    outcome.subst = trial;
                    outcome.uses_rest = true;
                    *param_index += 1;
                    return true;
                }
                let mut trial = outcome.subst.clone();
                if !self.unify_inner(param.ty, element_ty, generics, &mut trial, 0) {
                    return false;
                }
                outcome.subst = trial;
                let expected = self.substitute_type(param.ty, &outcome.subst);
                if self.literal_adapts_to(element_ty, expected) {
                    outcome.adaptations += 1;
                }
                *param_index += 1;
                consumed += 1;
            }
            return true;
        }

        let mut matched_any = false;
        while let Some(param) = candidate.params.get(*param_index).copied() {
            if param.is_rest {
                let raw = self.rest_element(param.ty);
                let mut trial = outcome.subst.clone();
                if !self.unify_inner(raw, element_ty, generics, &mut trial, 0) {
                    return false;
                }
                outcome.subst = trial;
                outcome.uses_rest = true;
                *param_index += 1;
                matched_any = true;
                break;
            }
            let mut trial = outcome.subst.clone();
            if !self.unify_inner(param.ty, element_ty, generics, &mut trial, 0) {
                // An array spread may occupy every remaining slot. Once one
                // element type fails to fit, later elements cannot skip that
                // slot and find a compatible rest parameter.
                return false;
            }
            outcome.subst = trial;
            let expected = self.substitute_type(param.ty, &outcome.subst);
            if self.literal_adapts_to(element_ty, expected) {
                outcome.adaptations += 1;
            }
            *param_index += 1;
            matched_any = true;
            if candidate.params.get(*param_index).is_none() {
                outcome.uses_rest = true;
                break;
            }
        }
        matched_any
    }

    // ------------------------------------------------------------------
    // Overload selection
    // ------------------------------------------------------------------

    pub(super) fn select_candidate(
        &mut self,
        selection: CandidateSelection<'_>,
    ) -> Option<(Candidate, MatchOutcome)> {
        let CandidateSelection {
            candidates,
            infos,
            explicit_type_args,
            args,
            expected,
            span,
            label,
        } = selection;
        let max_declared = candidates
            .iter()
            .map(|candidate| candidate.declared_generics)
            .max()
            .unwrap_or(0);
        if explicit_type_args.len() > max_declared {
            let message = format!(
                "expected at most {max_declared} type argument(s), found {}",
                explicit_type_args.len()
            );
            self.error("E3054", message, span);
            return None;
        }
        let mut matched: Vec<(usize, MatchOutcome)> = Vec::new();
        for (index, candidate) in candidates.iter().enumerate() {
            let outcome = match self.match_candidate(candidate, infos, explicit_type_args, expected)
            {
                Ok(outcome) => Some(outcome),
                Err(RejectReason::NoMatch) => self
                    .contextual_infos(candidate, infos, explicit_type_args, args)
                    .and_then(|contextual| {
                        self.match_candidate(candidate, &contextual, explicit_type_args, expected)
                            .ok()
                    }),
                Err(RejectReason::ExplicitArity) => None,
            };
            if let Some(outcome) = outcome {
                matched.push((index, outcome));
            }
        }
        if matched.is_empty() {
            let message = if candidates.len() > 1 {
                format!("no overload of `{label}` matches these arguments")
            } else {
                format!("no matching call to `{label}`")
            };
            self.error("E3058", message, span);
            return None;
        }
        let best_rank = matched
            .iter()
            .map(|(candidate_index, outcome)| match_rank(&candidates[*candidate_index], outcome))
            .min()?;
        let tied: Vec<usize> = matched
            .iter()
            .enumerate()
            .filter(|(_, (candidate_index, outcome))| {
                match_rank(&candidates[*candidate_index], outcome) == best_rank
            })
            .map(|(position, _)| position)
            .collect();
        let winner = if tied.len() == 1 {
            tied[0]
        } else {
            let mut survivors = Vec::new();
            for &position in &tied {
                let mut dominates_all = true;
                for &other in &tied {
                    if other == position {
                        continue;
                    }
                    let (left_index, left) = &matched[position];
                    let (right_index, right) = &matched[other];
                    if !self.outcome_dominates(
                        &candidates[*left_index],
                        left,
                        &candidates[*right_index],
                        right,
                        infos,
                    ) {
                        dominates_all = false;
                        break;
                    }
                }
                if dominates_all {
                    survivors.push(position);
                }
            }
            if survivors.len() == 1 {
                survivors[0]
            } else {
                let message = format!("call to `{label}` is ambiguous between multiple overloads");
                self.error("E3053", message, span);
                return None;
            }
        };
        let (candidate_index, outcome) = &matched[winner];
        Some((candidates[*candidate_index].clone(), outcome.clone()))
    }

    pub(super) fn outcome_dominates(
        &mut self,
        left_candidate: &Candidate,
        left: &MatchOutcome,
        right_candidate: &Candidate,
        right: &MatchOutcome,
        infos: &[ArgInfo],
    ) -> bool {
        let mut strict = false;
        for position in 0..infos.len() {
            let Some(left_ref) = left.arg_params.get(position).copied().flatten() else {
                continue;
            };
            let Some(right_ref) = right.arg_params.get(position).copied().flatten() else {
                continue;
            };
            let left_raw = self.raw_param_type(left_candidate, left_ref);
            let right_raw = self.raw_param_type(right_candidate, right_ref);
            let left_ty = self.substitute_type(left_raw, &left.subst);
            let right_ty = self.substitute_type(right_raw, &right.subst);
            if self.is_equivalent(left_ty, right_ty) {
                continue;
            }
            if self.is_assignable(left_ty, right_ty) {
                strict = true;
            } else {
                return false;
            }
        }
        strict
    }
}

/// Ranks overloads: fewer declared type parameters beats more (so a concrete
/// overload beats a generic one), fewer omitted defaults beats more, fixed
/// parameters beat rest, and fewer literal adaptations beat more.
fn match_rank(candidate: &Candidate, outcome: &MatchOutcome) -> (usize, usize, u8, usize) {
    (
        candidate.declared_generics,
        outcome.omitted,
        u8::from(outcome.uses_rest),
        outcome.adaptations,
    )
}
