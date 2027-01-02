//! Parameter and generic signature lowering, completion, and substitution.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    BindingPattern, Expr, ExprKind, LiteralKind, Parameter, TypeNode, TypeParameter,
};

use super::super::TypeChecker;
use crate::symbol::SymbolId;
use crate::ty::arena::{CallableParam, Type, TypeId};
use crate::ty::lower::TypeEnv;

use super::context::is_array_literal_expr;
use super::{CallCompletion, Candidate, GenericSpec, ParamRef, ParamSpec};

/// Rebuilds callable parameter metadata from checker parameter slots. The
/// parameter names are needed while lowering `@Forward` annotations.
pub(super) fn callable_params_from_specs(
    params: &[Parameter],
    specs: &[ParamSpec],
) -> Vec<CallableParam> {
    params
        .iter()
        .zip(specs)
        .map(|(param, spec)| CallableParam {
            name: match &param.pattern {
                BindingPattern::Ident { name, .. } => name.name.clone(),
                BindingPattern::Array { .. } => String::new(),
            },
            ty: spec.ty,
            is_optional: spec.is_optional,
            is_rest: spec.is_rest,
        })
        .collect()
}

impl<'a> TypeChecker<'a> {
    pub(super) fn parameter_specs(
        &mut self,
        params: &[Parameter],
        env: &TypeEnv,
        this_type: Option<TypeId>,
    ) -> Vec<ParamSpec> {
        let mut specs = Vec::with_capacity(params.len());
        for param in params {
            let base = match &param.ty {
                Some(ty) => self.lower_type_in(ty, env),
                None => TypeId::UNKNOWN,
            };
            let mut ty = match this_type {
                Some(receiver) => self.replace_this(base, receiver),
                None => base,
            };
            if param.is_rest {
                specs.push(ParamSpec {
                    ty,
                    is_optional: false,
                    is_rest: true,
                });
                continue;
            }
            if param.is_optional {
                ty = self.arena_mut().optional(ty);
            }
            specs.push(ParamSpec {
                ty,
                is_optional: param.is_optional || param.default.is_some(),
                is_rest: false,
            });
        }
        specs
    }

    pub(super) fn lower_return_type(
        &mut self,
        ty: Option<&TypeNode>,
        is_async: bool,
        env: &TypeEnv,
        this_type: Option<TypeId>,
    ) -> TypeId {
        let mut return_type = match ty {
            Some(node) => self.lower_type_in(node, env),
            None => TypeId::UNKNOWN,
        };
        if let Some(receiver) = this_type {
            return_type = self.replace_this(return_type, receiver);
        }
        if is_async && !self.is_promise_type(return_type) {
            return_type = self.wrap_promise(return_type);
        }
        return_type
    }

    pub(super) fn lower_generics(
        &mut self,
        params: &[TypeParameter],
        env: &TypeEnv,
    ) -> Vec<GenericSpec> {
        let mut specs = Vec::with_capacity(params.len());
        for param in params {
            let symbol = self.world.span_symbols.get(&param.name.span).copied();
            let constraint = param
                .constraint
                .as_ref()
                .map(|ty| self.lower_type_in(ty, env));
            let default = param.default.as_ref().map(|ty| self.lower_type_in(ty, env));
            specs.push(GenericSpec {
                symbol,
                constraint,
                default,
                is_effect_row: param.is_effect_row,
            });
        }
        self.record_generic_infos(&specs);
        specs
    }

    /// Records a body's generic bounds without exposing its candidate-facing
    /// `GenericSpec` representation to sibling checker modules.
    pub(in crate::check) fn record_generic_bounds(
        &mut self,
        params: &[TypeParameter],
        env: &TypeEnv,
    ) {
        let _ = self.lower_generics(params, env);
    }

    pub(super) fn generic_specs_from_symbols(&mut self, symbols: &[SymbolId]) -> Vec<GenericSpec> {
        let mut specs = Vec::with_capacity(symbols.len());
        for symbol in symbols {
            let mut spec = GenericSpec {
                symbol: Some(*symbol),
                constraint: None,
                default: None,
                is_effect_row: false,
            };
            if let Some(param) = self.find_type_param_decl(*symbol) {
                spec.is_effect_row = param.is_effect_row;
                let scope = self
                    .world
                    .type_param_scopes
                    .get(symbol)
                    .copied()
                    .unwrap_or(self.module_scope);
                let env = TypeEnv::new(scope);
                spec.constraint = param
                    .constraint
                    .as_ref()
                    .map(|ty| self.lower_type_in(ty, &env));
                spec.default = param
                    .default
                    .as_ref()
                    .map(|ty| self.lower_type_in(ty, &env));
            }
            specs.push(spec);
        }
        self.record_generic_infos(&specs);
        specs
    }

    fn record_generic_infos(&mut self, specs: &[GenericSpec]) {
        for spec in specs {
            let Some(symbol) = spec.symbol else {
                continue;
            };
            let name = self.analysis.symbols.symbol(symbol).name.clone();
            self.world.type_param_infos.insert(
                symbol,
                crate::ty::TypeParamInfo {
                    is_effect_row: spec.is_effect_row,
                    ..crate::ty::TypeParamInfo::new(
                        symbol,
                        &name,
                        spec.constraint,
                        spec.default,
                        spec.default.is_some(),
                    )
                },
            );
        }
    }

    pub(super) fn find_type_param_decl(&self, symbol: SymbolId) -> Option<TypeParameter> {
        self.type_param_decls.get(&symbol).cloned()
    }

    pub(super) fn lower_type_arguments(&mut self, type_args: &[TypeNode]) -> Vec<TypeId> {
        let mut lowered = Vec::with_capacity(type_args.len());
        for ty in type_args {
            lowered.push(self.lower_type(ty));
        }
        lowered
    }

    /// Lowers explicit data type arguments followed by explicit `with`
    /// effect-row arguments, matching the declaration's generic parameter
    /// order (data parameters first, then effect-row parameters).
    pub(super) fn lower_call_type_arguments(
        &mut self,
        type_args: &[TypeNode],
        effect_args: &[TypeNode],
        candidates: &[Vec<Candidate>],
        span: tsp_diagnostics::Span,
    ) -> Vec<TypeId> {
        let mut lowered = self.lower_type_arguments(type_args);
        let effect_count = candidates
            .iter()
            .flat_map(|group| group.iter())
            .map(|candidate| {
                candidate
                    .generics
                    .iter()
                    .filter(|generic| generic.is_effect_row)
                    .count()
            })
            .max()
            .unwrap_or(0);
        if effect_count == 0 {
            if !effect_args.is_empty() {
                self.error(
                    "E2102",
                    "this callable does not accept `with` effect-row arguments",
                    span,
                );
            }
            return lowered;
        }
        // With no explicit `with` clause, leave effect-row parameters open so
        // generic inference can bind them from callbacks/arguments. Unbound
        // rows are defaulted to the empty row in `finalize_generics`.
        if effect_args.is_empty() {
            return lowered;
        }
        if effect_count == 1 {
            let env = self.current_env_cloned();
            let row = self.lower_effect_row_nodes(effect_args, &env);
            lowered.push(row);
        } else {
            for node in effect_args.iter().take(effect_count) {
                let env = self.current_env_cloned();
                let row = self.lower_effect_row_nodes(std::slice::from_ref(node), &env);
                lowered.push(row);
            }
        }
        lowered
    }

    pub(super) fn lower_effect_row_nodes(&mut self, nodes: &[TypeNode], env: &TypeEnv) -> TypeId {
        let mut lowerer = crate::ty::lower::TypeLowerer::new(self.analysis, self.world);
        let row = lowerer.lower_effect_row_items(nodes, env);
        self.world.arena.effect_row(row)
    }

    /// Resolves a candidate's declared return type once generic arguments are
    /// known. Method candidates retain their return annotation AST so type
    /// computations over method type parameters (for example
    /// `Array.FlattenElement<U>`) are evaluated against the inferred arguments
    /// instead of the unresolved parameters.
    pub(super) fn refine_return_type(
        &mut self,
        candidate: &Candidate,
        subst: &HashMap<SymbolId, TypeId>,
    ) -> TypeId {
        let Some(template) = &candidate.return_template else {
            return self.substitute_type(candidate.return_type, subst);
        };
        let mut env = TypeEnv::new(template.scope);
        env.subst = template.subst.clone();
        for (symbol, ty) in subst {
            env.subst.insert(*symbol, *ty);
        }
        self.lower_return_type(
            template.node.as_ref(),
            template.is_async,
            &env,
            template.receiver,
        )
    }

    pub(super) fn complete_call(&mut self, completion: CallCompletion<'_>) -> TypeId {
        let CallCompletion {
            expr,
            span,
            candidate,
            mut subst,
            optional_result,
            is_optional,
            is_super_constructor,
            extra_throws,
        } = completion;
        self.finalize_generics(candidate, &mut subst, span);
        // A call whose effect row still mentions row variables (for example
        // `this.fn()` inside a generic class method) is only legal when the
        // enclosing callable declares those rows with `with E`.
        let mut required_rows = Vec::new();
        for var in &candidate.with_row_vars {
            match subst.get(var).copied() {
                Some(ty) => match self.world.arena.get(ty) {
                    Type::EffectRow(row) => {
                        required_rows.extend(row.row_vars.iter().copied());
                    }
                    Type::TypeParam { symbol, .. }
                        if self
                            .world
                            .type_param_info(*symbol)
                            .is_some_and(|info| info.is_effect_row) =>
                    {
                        required_rows.push(*symbol);
                    }
                    _ => {}
                },
                None => required_rows.push(*var),
            }
        }
        required_rows.sort_unstable();
        required_rows.dedup();
        for var in required_rows {
            if self.current_row_vars.contains(&var) {
                continue;
            }
            let name = self.analysis.symbols.symbol(var).name.clone();
            self.error(
                "E4076",
                format!(
                    "call requires effect-row variable `{name}`, but the enclosing callable does not declare `with {name}`"
                ),
                span,
            );
        }
        let mut return_type = self.refine_return_type(candidate, &subst);
        if is_super_constructor {
            return_type = TypeId::VOID;
        }
        if is_optional || optional_result {
            return_type = self.arena_mut().optional(return_type);
        }
        if let Some(expr) = expr {
            let declared = self.substitute_type(candidate.throws, &subst);
            let declared = crate::ty::lower::realize_row_throws(
                self.arena_mut(),
                declared,
                &candidate.with_row_vars,
                &subst,
            );
            let throws = self.arena_mut().union(&[declared, extra_throws]);
            // An `async` callable or one declaring an effect row over a
            // `Promise` return folds the row's errors into the rejection type
            // instead of the synchronous throws channel.
            let folded = if candidate.defer_row_errors {
                crate::ty::lower::fold_row_throws_into_promise(
                    self.arena_mut(),
                    return_type,
                    throws,
                )
            } else {
                None
            };
            if let Some(folded) = folded {
                return_type = folded;
            } else if throws != TypeId::NEVER {
                self.result
                    .call_throws
                    .insert((self.module, expr.id), throws);
            }
            self.record_call(expr, candidate.kind.clone().into_resolved());
            let mut call_subst = candidate.owner_subst.clone();
            call_subst.extend(subst.iter().map(|(symbol, ty)| (*symbol, *ty)));
            self.record_call_signature(expr, candidate, &call_subst, return_type);
            self.result
                .call_substitutions
                .insert((self.module, expr.id), call_subst);
            if let super::CallKind::Method(key) = &candidate.kind {
                self.result
                    .resolved_methods
                    .insert((self.module, expr.id), key.clone());
            }
        }
        return_type
    }

    /// Records the instantiated signature of a generic or overloaded call so
    /// editor hovers can show concrete parameter and return types for the
    /// selected overload. Calls whose selected signature carries neither type
    /// parameters nor effect-row variables already hover through their
    /// declared or receiver-specialized callable type, so they are skipped to
    /// keep checking overhead bounded.
    fn record_call_signature(
        &mut self,
        expr: &Expr,
        candidate: &Candidate,
        call_subst: &HashMap<SymbolId, TypeId>,
        return_type: TypeId,
    ) {
        let ExprKind::Call { callee, .. } = &expr.kind else {
            return;
        };
        let (template, overloaded) = match &candidate.kind {
            super::CallKind::Function {
                symbol,
                overload_index,
            } => {
                let recorded = self
                    .result
                    .expr_types
                    .get(&(self.module, callee.id))
                    .copied();
                let ty = match recorded {
                    Some(ty) => ty,
                    None => self.function_value_type(*symbol),
                };
                let overloaded = self.analysis.symbols.symbol(*symbol).overloads.len() > 1
                    || matches!(self.arena().get(ty), Type::OverloadSet(_));
                (
                    callable_at_overload(self.arena(), ty, *overload_index),
                    overloaded,
                )
            }
            super::CallKind::Method(key) => {
                let receiver = match &callee.kind {
                    ExprKind::Member { object, .. } => self
                        .result
                        .expr_types
                        .get(&(self.module, object.id))
                        .copied(),
                    _ => None,
                };
                let overloaded = self
                    .world
                    .registry
                    .member(key.owner, &key.name)
                    .is_some_and(|member| {
                        member
                            .overloads
                            .iter()
                            .filter(|sig| sig.is_static == key.is_static)
                            .count()
                            > 1
                    });
                let Some(sig) = self
                    .world
                    .registry
                    .member(key.owner, &key.name)
                    .and_then(|member| {
                        member
                            .overloads
                            .iter()
                            .filter(|sig| sig.is_static == key.is_static)
                            .nth(key.overload_index)
                    })
                    .map(|sig| sig.ty)
                else {
                    return;
                };
                let sig = match receiver {
                    Some(receiver) => self.replace_this(sig, receiver),
                    None => sig,
                };
                (callable_at_overload(self.arena(), sig, 0), overloaded)
            }
            super::CallKind::OverloadValue(index) => {
                let Some(ty) = self
                    .result
                    .expr_types
                    .get(&(self.module, callee.id))
                    .copied()
                else {
                    return;
                };
                (
                    callable_at_overload(self.arena(), ty, *index),
                    matches!(self.arena().get(ty), Type::OverloadSet(_)) || *index > 0,
                )
            }
            super::CallKind::Callable => {
                let Some(ty) = self
                    .result
                    .expr_types
                    .get(&(self.module, callee.id))
                    .copied()
                else {
                    return;
                };
                (
                    callable_at_overload(self.arena(), ty, 0),
                    matches!(self.arena().get(ty), Type::OverloadSet(_)),
                )
            }
            super::CallKind::Constructor { .. } | super::CallKind::ConstructValue(_) => {
                (None, false)
            }
        };
        let Some(template) = template else {
            return;
        };
        if !overloaded && template.type_params.is_empty() && template.with_row_vars.is_empty() {
            return;
        }
        let mut instantiated =
            crate::ty::lower::substitute_callable(self.arena_mut(), &template, call_subst);
        instantiated.return_type = return_type;
        let ty = self.arena_mut().intern(Type::Callable(instantiated));
        self.result
            .call_signatures
            .insert((self.module, expr.id), ty);
    }

    pub(super) fn finalize_generics(
        &mut self,
        candidate: &Candidate,
        subst: &mut HashMap<SymbolId, TypeId>,
        span: Span,
    ) {
        for generic in &candidate.generics {
            let Some(symbol) = generic.symbol else {
                continue;
            };
            let needs_value = subst
                .get(&symbol)
                .is_none_or(|ty| *ty == TypeId::UNKNOWN || *ty == TypeId::ERROR);
            if !needs_value {
                continue;
            }
            let value = match generic.default {
                Some(default) => self.substitute_type(default, subst),
                None if generic.is_effect_row => self
                    .arena_mut()
                    .effect_row(crate::ty::arena::EffectRow::EMPTY),
                None => TypeId::UNKNOWN,
            };
            subst.insert(symbol, value);
        }
        for generic in &candidate.generics {
            let Some(symbol) = generic.symbol else {
                continue;
            };
            let Some(constraint) = generic.constraint else {
                continue;
            };
            let Some(bound) = subst.get(&symbol).copied() else {
                continue;
            };
            if bound == TypeId::UNKNOWN || bound == TypeId::ERROR {
                continue;
            }
            let constraint = self.substitute_type(constraint, subst);
            if constraint == TypeId::UNKNOWN || constraint == TypeId::ERROR {
                continue;
            }
            if !self.is_assignable(bound, constraint) {
                let name = self.analysis.symbols.symbol(symbol).name.clone();
                let found = self.display(bound);
                let wanted = self.display(constraint);
                self.error(
                    "E3052",
                    format!(
                        "type argument `{name}` = `{found}` does not satisfy constraint `{wanted}`"
                    ),
                    span,
                );
            }
        }
    }

    pub(super) fn argument_expected_type(
        &mut self,
        candidate: &Candidate,
        param_ref: Option<ParamRef>,
        raw: TypeId,
        generic_symbols: &HashSet<SymbolId>,
        subst: &HashMap<SymbolId, TypeId>,
        expr: &Expr,
    ) -> Option<TypeId> {
        if is_nullish_literal(expr) {
            return None;
        }
        let mut erased = self.erase_unbound_generics(raw, generic_symbols, subst);
        if let Some(param_ref) = param_ref {
            if self.param_is_optional(candidate, param_ref) && is_contextual_non_nullish_expr(expr)
            {
                erased = self.strip_nullish(erased);
            }
        }
        let expected = self.usable_expected(erased)?;
        if is_array_literal_expr(expr) {
            if let Some(literal_expected) = self.contextual_literal_expected(expected) {
                return Some(literal_expected);
            }
        }
        Some(expected)
    }

    pub(super) fn usable_expected(&self, ty: TypeId) -> Option<TypeId> {
        if ty == TypeId::UNKNOWN || ty == TypeId::ERROR || ty == TypeId::NEVER {
            None
        } else {
            Some(ty)
        }
    }

    pub(super) fn raw_param_type(&self, candidate: &Candidate, param_ref: ParamRef) -> TypeId {
        match param_ref {
            ParamRef::Fixed(index) => candidate
                .params
                .get(index)
                .map(|param| param.ty)
                .unwrap_or(TypeId::ERROR),
            ParamRef::Rest(index) => candidate
                .params
                .get(index)
                .map(|param| self.rest_element(param.ty))
                .unwrap_or(TypeId::ERROR),
        }
    }

    pub(super) fn param_is_optional(&self, candidate: &Candidate, param_ref: ParamRef) -> bool {
        match param_ref {
            ParamRef::Fixed(index) => candidate
                .params
                .get(index)
                .is_some_and(|param| param.is_optional && !param.is_rest),
            ParamRef::Rest(_) => false,
        }
    }

    pub(super) fn rest_element(&self, ty: TypeId) -> TypeId {
        self.arena().array_element(ty).unwrap_or(ty)
    }
}

/// Whether `expr` is a direct `null` or `undefined` literal.
fn is_nullish_literal(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Literal(literal) => {
            matches!(literal.kind, LiteralKind::Null | LiteralKind::Undefined)
        }
        ExprKind::Paren(inner) => is_nullish_literal(inner),
        _ => false,
    }
}

/// Whether `expr` is a contextual literal or closure that cannot itself hold
/// `undefined` and benefits from stripping `undefined` from an optional
/// parameter's expected type. General expressions (such as forwarding an
/// optional parameter of type `T | undefined`) must keep `undefined` in the
/// expected type so assignability succeeds.
fn is_contextual_non_nullish_expr(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Literal(literal) => {
            !matches!(literal.kind, LiteralKind::Null | LiteralKind::Undefined)
        }
        ExprKind::Array(_) | ExprKind::ArrowFunction(_) | ExprKind::GeneratorFunction(_) => true,
        ExprKind::Paren(inner) => is_contextual_non_nullish_expr(inner),
        _ => false,
    }
}

/// Returns the callable signature at `overload_index` inside `ty`, handling
/// the overload-set, intersection, union, and optional representations a
/// callee expression can carry.
fn callable_at_overload(
    arena: &crate::ty::arena::TypeArena,
    ty: TypeId,
    overload_index: usize,
) -> Option<crate::ty::arena::CallableType> {
    match arena.get(ty) {
        Type::Callable(callable) => Some(callable.clone()),
        Type::OverloadSet(signatures) => {
            let chosen = signatures.get(overload_index).copied()?;
            callable_at_overload(arena, chosen, 0)
        }
        Type::Intersection(items) => items
            .iter()
            .filter(|item| matches!(arena.get(**item), Type::Callable(_)))
            .nth(overload_index)
            .and_then(|item| callable_at_overload(arena, *item, 0)),
        Type::Union(items) => items
            .iter()
            .find_map(|item| callable_at_overload(arena, *item, overload_index)),
        _ => None,
    }
}
