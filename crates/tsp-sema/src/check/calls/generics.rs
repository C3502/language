//! Parameter and generic signature lowering, completion, and substitution.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::Span;
use tsp_syntax::ast::{
    BindingPattern, Expr, ExprKind, LiteralKind, Parameter, TypeNode, TypeParameter,
};

use super::super::TypeChecker;
use crate::symbol::SymbolId;
use crate::ty::arena::{CallableParam, TypeId};
use crate::ty::lower::TypeEnv;

use super::context::is_array_literal_expr;
use super::{CallCompletion, Candidate, GenericSpec, ParamRef, ParamSpec};

/// Rebuilds callable parameter metadata from checker parameter slots. The
/// parameter names are needed while lowering `@Throws(fn)` / `@Inject(fn)`.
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
            };
            if let Some(param) = self.find_type_param_decl(*symbol) {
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
                crate::ty::TypeParamInfo::new(
                    symbol,
                    &name,
                    spec.constraint,
                    spec.default,
                    spec.default.is_some(),
                ),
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
        let mut return_type = self.refine_return_type(candidate, &subst);
        if is_super_constructor {
            return_type = TypeId::VOID;
        }
        if is_optional || optional_result {
            return_type = self.arena_mut().optional(return_type);
        }
        if let Some(expr) = expr {
            let declared = self.substitute_type(candidate.throws, &subst);
            let throws = self.arena_mut().union(&[declared, extra_throws]);
            if throws != TypeId::NEVER {
                self.result
                    .call_throws
                    .insert((self.module, expr.id), throws);
            }
            self.record_call(expr, candidate.kind.clone().into_resolved());
            let mut call_subst = candidate.owner_subst.clone();
            call_subst.extend(subst.iter().map(|(symbol, ty)| (*symbol, *ty)));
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
