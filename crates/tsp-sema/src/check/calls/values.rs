//! First-class overload sets use an ordered projection ABI. The same method
//! candidates used for direct calls supply the signatures and virtual slots.

use std::collections::{HashMap, HashSet};

use tsp_syntax::ast::Expr;

use super::{CallKind, TypeChecker};
use crate::symbol::SymbolId;
use crate::ty::arena::{CallableParam, CallableType, Type, TypeId};

pub(super) enum ValueSelectionError {
    NoMatch,
    Ambiguous,
}

impl TypeChecker<'_> {
    pub(crate) fn overload_value_type(&mut self, signatures: Vec<TypeId>) -> TypeId {
        match signatures.as_slice() {
            [] => TypeId::UNKNOWN,
            [signature] => *signature,
            _ => self.arena_mut().intern(Type::OverloadSet(signatures)),
        }
    }

    pub(crate) fn method_value_type(
        &mut self,
        expr: &Expr,
        receiver: TypeId,
        owner: SymbolId,
        name: &str,
        is_static: bool,
    ) -> Option<TypeId> {
        let args = self.owner_args_for_receiver(receiver, owner);
        let candidates =
            self.collect_method_candidates(owner, args, receiver, receiver, name, is_static);
        let mut slots = Vec::with_capacity(candidates.len());
        let mut signatures = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            let CallKind::Method(key) = candidate.kind else {
                continue;
            };
            slots.push(key);
            signatures.push(
                self.arena_mut().intern(Type::Callable(CallableType {
                    is_constructor: false,
                    is_async: candidate.is_async,
                    type_params: candidate
                        .generics
                        .iter()
                        .filter_map(|param| param.symbol)
                        .collect(),
                    params: candidate
                        .params
                        .iter()
                        .map(|param| CallableParam {
                            name: String::new(),
                            ty: param.ty,
                            is_optional: param.is_optional,
                            is_rest: param.is_rest,
                        })
                        .collect(),
                    return_type: candidate.return_type,
                    throws: TypeId::NEVER,
                    injects: Vec::new(),
                    throws_params: Vec::new(),
                    inject_params: Vec::new(),
                    with_row_vars: Vec::new(),
                })),
            );
        }
        if slots.is_empty() {
            return None;
        }
        self.result
            .method_values
            .insert((self.module, expr.id), slots);
        Some(self.overload_value_type(signatures))
    }

    pub(super) fn single_callable_type(&mut self, ty: TypeId) -> Option<CallableType> {
        match self.arena().get(ty).clone() {
            Type::Callable(callable) if !callable.is_constructor => Some(callable),
            Type::Nominal { symbol, args } => {
                let [signature] = self.world.registry.call_signatures(symbol)? else {
                    return None;
                };
                let signature = signature.clone();
                let subst = self.nominal_subst(symbol, &args);
                Some(self.substitute_callable(signature, &subst))
            }
            Type::Union(_) => {
                let inner = self.strip_nullish(ty);
                (inner != ty)
                    .then(|| self.single_callable_type(inner))
                    .flatten()
            }
            _ => None,
        }
    }

    pub(crate) fn contextual_overload_value(
        &mut self,
        expr: &Expr,
        ty: TypeId,
        expected: Option<TypeId>,
    ) -> TypeId {
        let Type::OverloadSet(signatures) = self.arena().get(ty).clone() else {
            return ty;
        };
        let Some(expected) = expected.and_then(|ty| self.single_callable_type(ty)) else {
            return ty;
        };
        match self.select_value_overload(&signatures, &expected) {
            Ok((index, ty)) => {
                self.result
                    .overload_projections
                    .insert((self.module, expr.id), index);
                ty
            }
            Err(ValueSelectionError::NoMatch) => self.error(
                "E3055",
                "no overload is compatible with the expected callable type",
                expr.span,
            ),
            Err(ValueSelectionError::Ambiguous) => self.error(
                "E3059",
                "expected callable type is compatible with multiple overloads",
                expr.span,
            ),
        }
    }

    pub(super) fn select_value_overload(
        &mut self,
        signatures: &[TypeId],
        expected: &CallableType,
    ) -> Result<(usize, TypeId), ValueSelectionError> {
        let expected_ty = self.arena_mut().intern(Type::Callable(expected.clone()));
        let mut selected = None;
        for (index, &ty) in signatures.iter().enumerate() {
            let Type::Callable(callable) = self.arena().get(ty).clone() else {
                continue;
            };
            let actual = if callable.type_params.is_empty() || !expected.type_params.is_empty() {
                ty
            } else {
                let Some(instantiated) = self.instantiate_callable_value(callable, expected) else {
                    continue;
                };
                self.arena_mut().intern(Type::Callable(instantiated))
            };
            if self.is_assignable(actual, expected_ty)
                && selected.replace((index, actual)).is_some()
            {
                return Err(ValueSelectionError::Ambiguous);
            }
        }
        selected.ok_or(ValueSelectionError::NoMatch)
    }

    fn instantiate_callable_value(
        &mut self,
        mut callable: CallableType,
        expected: &CallableType,
    ) -> Option<CallableType> {
        let generics: HashSet<_> = callable.type_params.iter().copied().collect();
        let mut subst = HashMap::new();
        for (param, expected) in callable.params.iter().zip(&expected.params) {
            if self.contains_generic(param.ty, &generics)
                && !self.unify_inner(param.ty, expected.ty, &generics, &mut subst, 0)
            {
                return None;
            }
        }
        if self.contains_generic(callable.return_type, &generics)
            && !self.unify_inner(
                callable.return_type,
                expected.return_type,
                &generics,
                &mut subst,
                0,
            )
        {
            return None;
        }
        for generic in self.generic_specs_from_symbols(&callable.type_params) {
            let symbol = generic.symbol?;
            let ty = subst
                .get(&symbol)
                .copied()
                .or(generic.default)
                .or(generic.constraint)?;
            let ty = self.substitute_type(ty, &subst);
            if let Some(constraint) = generic.constraint {
                let constraint = self.substitute_type(constraint, &subst);
                if !self.is_assignable(ty, constraint) {
                    return None;
                }
            }
            subst.insert(symbol, ty);
        }
        callable.type_params.clear();
        Some(self.substitute_callable(callable, &subst))
    }
}
