//! Trailing-closure checking, generic unification, and type erasure.

use std::collections::{HashMap, HashSet};

use tsp_syntax::ast::BlockStmt;

use super::super::stmt::block_returns;
use super::super::{LocalBinding, ReturnContext, TypeChecker};
use crate::symbol::SymbolId;
use crate::ty::arena::{CallableType, LiteralTypeValue, Type, TypeId};

impl<'a> TypeChecker<'a> {
    /// Checks a trailing closure block, binding any parameters taken from the
    /// expected callable type and inferring its result.
    pub(crate) fn check_closure_value(
        &mut self,
        block: &BlockStmt,
        expected: Option<TypeId>,
    ) -> TypeId {
        let expected_callable = expected.and_then(|ty| self.callable_of_type(ty));
        let expected_params = expected_callable
            .as_ref()
            .map(|callable| callable.params.clone())
            .unwrap_or_default();
        let expected_return = expected_callable
            .as_ref()
            .map(|callable| callable.return_type);
        if let Some(expected_throws) = expected_callable
            .as_ref()
            .map(|callable| callable.throws)
            .filter(|throws| *throws != TypeId::ERROR)
        {
            self.result
                .closure_context_throws
                .insert(block.span, expected_throws);
        }
        let body_expected =
            expected_return.filter(|ty| *ty != TypeId::UNKNOWN && *ty != TypeId::ERROR);

        let saved_trailing = self.in_trailing_closure;
        self.in_trailing_closure = true;
        let (saved_narrowed, saved_mutations) = self.begin_nested_narrowing();
        let saved_yields = std::mem::take(&mut self.match_yields);
        let saved_initialized = self.initialized_snapshot();
        let mut scope_row_vars = self.current_row_vars.clone();
        if let Some(callable) = &expected_callable {
            scope_row_vars.extend(callable.with_row_vars.iter().copied());
            scope_row_vars.sort_unstable();
            scope_row_vars.dedup();
        }
        let saved_row_vars = std::mem::replace(&mut self.current_row_vars, scope_row_vars);
        self.push_locals();
        for param in &expected_params {
            if param.name.is_empty() {
                continue;
            }
            self.bind_local(
                &param.name,
                LocalBinding {
                    symbol: None,
                    ty: param.ty,
                    mutable: true,
                    initialized: true,
                },
            );
        }
        self.returns.push(ReturnContext {
            body_return: body_expected.unwrap_or(TypeId::UNKNOWN),
            is_constructor: false,
            is_async: false,
            inferred_returns: Vec::new(),
            generator: None,
        });
        let tail = self.check_block_with_tail(block, body_expected);
        let context = self.returns.pop().unwrap_or(ReturnContext {
            body_return: body_expected.unwrap_or(TypeId::UNKNOWN),
            is_constructor: false,
            is_async: false,
            inferred_returns: Vec::new(),
            generator: None,
        });
        self.pop_locals();
        self.current_row_vars = saved_row_vars;
        self.in_trailing_closure = saved_trailing;
        self.finish_nested_narrowing(saved_narrowed, saved_mutations);
        self.restore_initialized(&saved_initialized);
        self.match_yields = saved_yields;

        let mut returned = context.inferred_returns;
        if let Some(tail) = tail {
            returned.push(tail);
        }
        let return_type = if let Some(expected) = body_expected {
            if !self.accepts_no_return(expected)
                && tail.is_none()
                && !block_returns(block)
                && !returned.iter().any(|ty| self.is_assignable(*ty, expected))
            {
                let wanted = self.display(expected);
                self.error(
                    "E3063",
                    format!("closure is missing a return value of type `{wanted}`"),
                    block.span,
                );
            }
            expected
        } else if returned.is_empty() {
            TypeId::VOID
        } else {
            let widened: Vec<TypeId> = returned
                .into_iter()
                .map(|ty| self.widen_literal(ty))
                .collect();
            self.arena_mut().union(&widened)
        };
        let callable = CallableType {
            is_constructor: false,
            is_async: false,
            type_params: Vec::new(),
            params: expected_params,
            return_type,
            throws: TypeId::NEVER,
            injects: Vec::new(),
            throws_params: Vec::new(),
            inject_params: Vec::new(),
            with_row_vars: Vec::new(),
        };
        let ty = self.arena_mut().intern(Type::Callable(callable));
        self.result.closure_types.insert(block.span, ty);
        ty
    }

    // ------------------------------------------------------------------
    // Generic unification and literal adaptation
    // ------------------------------------------------------------------

    pub(super) fn unify_inner(
        &mut self,
        pattern: TypeId,
        actual: TypeId,
        generics: &HashSet<SymbolId>,
        subst: &mut HashMap<SymbolId, TypeId>,
        depth: usize,
    ) -> bool {
        if depth > 32 {
            return true;
        }
        if matches!(pattern, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
            || matches!(actual, TypeId::ERROR | TypeId::UNKNOWN | TypeId::NEVER)
        {
            return true;
        }
        if pattern == actual {
            return true;
        }
        let pattern = self.substitute_type(pattern, subst);
        if pattern == actual {
            return true;
        }
        if let Type::TypeParam { symbol, .. } = self.arena().get(pattern).clone() {
            if generics.contains(&symbol) {
                let bound = self.widen_literal(actual);
                if let Some(existing) = subst.get(&symbol).copied() {
                    if existing == TypeId::UNKNOWN || existing == TypeId::ERROR {
                        subst.insert(symbol, bound);
                        return true;
                    }
                    return self.is_assignable(bound, existing)
                        || self.is_assignable(existing, bound);
                }
                subst.insert(symbol, bound);
                return true;
            }
            return self.is_assignable(actual, pattern);
        }
        if let Type::OverloadSet(signatures) = self.arena().get(actual).clone() {
            if let Some(expected) = self.single_callable_type(pattern) {
                return self.select_value_overload(&signatures, &expected).is_ok();
            }
        }
        if matches!(self.arena().get(pattern), Type::Literal(_)) {
            return self.literal_adapts_to(actual, pattern) || self.is_assignable(actual, pattern);
        }
        match self.arena().get(pattern).clone() {
            Type::Nominal { symbol, args } => {
                if self.literal_adapts_to(actual, pattern) {
                    return true;
                }
                if let Some((actual_symbol, actual_args)) = self.nominal_parts(actual) {
                    if actual_symbol == symbol && actual_args.len() == args.len() {
                        let mut trial = subst.clone();
                        let mut matched = true;
                        for (pattern_arg, actual_arg) in args.iter().zip(actual_args.iter()) {
                            if !self.unify_inner(
                                *pattern_arg,
                                *actual_arg,
                                generics,
                                &mut trial,
                                depth + 1,
                            ) {
                                matched = false;
                                break;
                            }
                        }
                        if matched {
                            *subst = trial;
                            return true;
                        }
                    }
                }
                // A callable value may satisfy an interface that declares a
                // call or construct signature (for example `Array.Mapper`).
                // Substitute the interface's type arguments into its
                // signatures and unify against the actual callable so
                // generics occurring inside those signatures still bind.
                if let Some(actual_callable) = self.callable_of_type(actual) {
                    let signatures = if actual_callable.is_constructor {
                        self.world.registry.construct_signatures(symbol)
                    } else {
                        self.world.registry.call_signatures(symbol)
                    };
                    if let Some(signatures) = signatures {
                        let signatures = signatures.to_vec();
                        let frame = self.nominal_subst(symbol, &args);
                        for signature in signatures {
                            let pattern_callable = self.substitute_callable(signature, &frame);
                            let pattern_ty =
                                self.arena_mut().intern(Type::Callable(pattern_callable));
                            let mut trial = subst.clone();
                            if self.unify_inner(pattern_ty, actual, generics, &mut trial, depth + 1)
                            {
                                *subst = trial;
                                return true;
                            }
                        }
                    }
                }
                // Follow the actual value's nominal supertypes so generic
                // arguments flowing through interfaces (for example
                // `Array<Int>` to `Iterable<Int, R>`) are unified, not
                // merely checked non-generically.
                if let Some((actual_symbol, actual_args)) = self.nominal_parts(actual) {
                    if actual_symbol != symbol {
                        let supertypes = self.world.registry.supertypes(actual_symbol).to_vec();
                        if !supertypes.is_empty() {
                            let frame = self.nominal_subst(actual_symbol, &actual_args);
                            for super_ty in supertypes {
                                let resolved = self.substitute_type(super_ty, &frame);
                                let mut trial = subst.clone();
                                if self.unify_inner(
                                    pattern,
                                    resolved,
                                    generics,
                                    &mut trial,
                                    depth + 1,
                                ) {
                                    *subst = trial;
                                    return true;
                                }
                            }
                        }
                    }
                }
                self.is_assignable(actual, pattern)
            }
            Type::Tuple {
                elements: pattern_elements,
                ..
            } => {
                match self.arena().get(actual).clone() {
                    Type::Tuple {
                        elements: actual_elements,
                        ..
                    } if pattern_elements.len() == actual_elements.len() => {
                        for (pattern_element, actual_element) in
                            pattern_elements.iter().zip(actual_elements.iter())
                        {
                            let pattern_ty = if pattern_element.is_rest {
                                self.rest_element(pattern_element.ty)
                            } else {
                                pattern_element.ty
                            };
                            let actual_ty = if actual_element.is_rest {
                                self.rest_element(actual_element.ty)
                            } else {
                                actual_element.ty
                            };
                            if !self.unify_inner(pattern_ty, actual_ty, generics, subst, depth + 1)
                            {
                                return false;
                            }
                        }
                        return true;
                    }
                    _ => {
                        if let Some(element) = self.array_element_of(actual) {
                            for pattern_element in &pattern_elements {
                                let pattern_ty = if pattern_element.is_rest {
                                    self.rest_element(pattern_element.ty)
                                } else {
                                    pattern_element.ty
                                };
                                if !self.unify_inner(
                                    pattern_ty,
                                    element,
                                    generics,
                                    subst,
                                    depth + 1,
                                ) {
                                    return false;
                                }
                            }
                            return true;
                        }
                    }
                }
                self.is_assignable(actual, pattern)
            }
            Type::Callable(pattern_callable) => {
                if let Some(actual_callable) = self.callable_of_type(actual) {
                    if actual_callable.params.len() <= pattern_callable.params.len() {
                        for (pattern_param, actual_param) in pattern_callable
                            .params
                            .iter()
                            .zip(actual_callable.params.iter())
                        {
                            if !self.unify_inner(
                                pattern_param.ty,
                                actual_param.ty,
                                generics,
                                subst,
                                depth + 1,
                            ) {
                                return false;
                            }
                        }
                        if !self.unify_inner(
                            pattern_callable.return_type,
                            actual_callable.return_type,
                            generics,
                            subst,
                            depth + 1,
                        ) {
                            return false;
                        }
                        // Unify the callable's effect row. A generic row
                        // variable binds to the actual callback's whole row
                        // (`throws`, capability/effect keys, and open row
                        // variables). Concrete capability contracts are
                        // enforced by callable assignability and the effects
                        // pass, not by unification, because `@Forward` and
                        // `@Inject` parameter contracts may legitimately widen
                        // or forward callback requirements.
                        let actual_row = crate::ty::arena::EffectRow {
                            throws: actual_callable.throws,
                            injects: actual_callable.injects.clone(),
                            row_vars: actual_callable.with_row_vars.clone(),
                        };
                        for var in &pattern_callable.with_row_vars {
                            if generics.contains(var) {
                                let bound = self.arena_mut().effect_row(actual_row.clone());
                                match subst.get(var).copied() {
                                    Some(existing) => {
                                        let merged = match self.arena().get(existing).clone() {
                                            Type::EffectRow(mut existing_row) => {
                                                self.arena_mut().merge_effect_row(
                                                    &mut existing_row,
                                                    &actual_row,
                                                );
                                                self.arena_mut().effect_row(existing_row)
                                            }
                                            _ => bound,
                                        };
                                        subst.insert(*var, merged);
                                    }
                                    None => {
                                        subst.insert(*var, bound);
                                    }
                                }
                            } else if !actual_callable.with_row_vars.contains(var) {
                                return false;
                            }
                        }
                        return true;
                    }
                }
                self.is_assignable(actual, pattern)
            }
            Type::EffectRow(pattern_row) => {
                let Type::EffectRow(actual_row) = self.arena().get(actual).clone() else {
                    return self.is_assignable(actual, pattern);
                };
                // Concrete requirements spelled in the pattern must already be
                // covered by the actual row; the actual row's error types must
                // be assignable to the pattern's error requirement.
                if !self.is_assignable(actual_row.throws, pattern_row.throws) {
                    return false;
                }
                if !pattern_row.injects.iter().all(|key| {
                    actual_row
                        .injects
                        .iter()
                        .any(|actual_key| actual_key == key)
                }) {
                    return false;
                }
                for var in &pattern_row.row_vars {
                    if generics.contains(var) {
                        let bound = match pattern_row.row_vars.len() {
                            0 | 1 => actual_row.clone(),
                            _ => actual_row.clone(),
                        };
                        let bound_ty = self.arena_mut().effect_row(bound);
                        match subst.get(var).copied() {
                            Some(existing) => {
                                let merged = match self.arena().get(existing).clone() {
                                    Type::EffectRow(mut existing_row) => {
                                        self.arena_mut()
                                            .merge_effect_row(&mut existing_row, &actual_row);
                                        self.arena_mut().effect_row(existing_row)
                                    }
                                    _ => bound_ty,
                                };
                                subst.insert(*var, merged);
                            }
                            None => {
                                subst.insert(*var, bound_ty);
                            }
                        }
                    } else if !actual_row.row_vars.contains(var) {
                        return false;
                    }
                }
                true
            }
            Type::Union(members) => {
                for member in members {
                    let mut trial = subst.clone();
                    if self.unify_inner(member, actual, generics, &mut trial, depth + 1) {
                        *subst = trial;
                        return true;
                    }
                }
                self.is_assignable(actual, pattern)
            }
            Type::Intersection(members) => {
                let generic_members: Vec<TypeId> = members
                    .iter()
                    .copied()
                    .filter(|member| self.contains_generic(*member, generics))
                    .collect();
                if generic_members.is_empty() {
                    return self.is_assignable(actual, pattern);
                }
                let mut trial = subst.clone();
                for member in generic_members {
                    if !self.unify_inner(member, actual, generics, &mut trial, depth + 1) {
                        return false;
                    }
                }
                *subst = trial;
                true
            }
            _ => self.is_assignable(actual, pattern),
        }
    }

    pub(super) fn literal_adapts_to(&self, actual: TypeId, pattern: TypeId) -> bool {
        let Type::Literal(value) = self.arena().get(actual) else {
            return false;
        };
        let Type::Nominal { symbol, .. } = self.arena().get(pattern) else {
            return false;
        };
        match value {
            LiteralTypeValue::Int(value) => {
                self.is_float_nominal(*symbol)
                    || self
                        .well_known()
                        .int_range(*symbol)
                        .is_some_and(|(low, high)| *value >= low && *value <= high)
            }
            LiteralTypeValue::FloatBits(_) => self.is_float_nominal(*symbol),
            _ => false,
        }
    }

    pub(super) fn contains_generic(&self, ty: TypeId, generics: &HashSet<SymbolId>) -> bool {
        self.contains_generic_inner(ty, generics, 0)
    }

    pub(super) fn contains_generic_inner(
        &self,
        ty: TypeId,
        generics: &HashSet<SymbolId>,
        depth: usize,
    ) -> bool {
        if depth > 32 {
            return false;
        }
        match self.arena().get(ty) {
            Type::TypeParam { symbol, .. } => generics.contains(symbol),
            Type::Nominal { args, .. } => args
                .iter()
                .any(|arg| self.contains_generic_inner(*arg, generics, depth + 1)),
            Type::Union(members) | Type::Intersection(members) => members
                .iter()
                .any(|member| self.contains_generic_inner(*member, generics, depth + 1)),
            Type::Tuple { elements, .. } => elements
                .iter()
                .any(|element| self.contains_generic_inner(element.ty, generics, depth + 1)),
            Type::EffectRow(row) => {
                self.contains_generic_inner(row.throws, generics, depth + 1)
                    || row.row_vars.iter().any(|var| generics.contains(var))
                    || row
                        .injects
                        .iter()
                        .any(|key| self.contains_generic_inner(key.ty, generics, depth + 1))
            }
            Type::Callable(callable) => {
                callable
                    .params
                    .iter()
                    .any(|param| self.contains_generic_inner(param.ty, generics, depth + 1))
                    || self.contains_generic_inner(callable.return_type, generics, depth + 1)
                    || self.contains_generic_inner(callable.throws, generics, depth + 1)
                    || callable
                        .with_row_vars
                        .iter()
                        .any(|var| generics.contains(var))
                    || callable
                        .injects
                        .iter()
                        .any(|key| self.contains_generic_inner(key.ty, generics, depth + 1))
            }
            _ => false,
        }
    }

    pub(super) fn erase_unbound_generics(
        &mut self,
        ty: TypeId,
        generics: &HashSet<SymbolId>,
        subst: &HashMap<SymbolId, TypeId>,
    ) -> TypeId {
        let substituted = self.substitute_type(ty, subst);
        self.erase_type_params(substituted, generics, 0)
    }

    pub(super) fn erase_type_params(
        &mut self,
        ty: TypeId,
        generics: &HashSet<SymbolId>,
        depth: usize,
    ) -> TypeId {
        if depth > 32 {
            return ty;
        }
        match self.arena().get(ty).clone() {
            Type::TypeParam { symbol, .. } if generics.contains(&symbol) => TypeId::UNKNOWN,
            Type::Nominal { symbol, args } => {
                let args: Vec<TypeId> = args
                    .into_iter()
                    .map(|arg| self.erase_type_params(arg, generics, depth + 1))
                    .collect();
                self.arena_mut().nominal(symbol, args)
            }
            Type::Union(members) => {
                let members: Vec<TypeId> = members
                    .into_iter()
                    .map(|member| self.erase_type_params(member, generics, depth + 1))
                    .collect();
                self.arena_mut().union(&members)
            }
            Type::Intersection(members) => {
                let members: Vec<TypeId> = members
                    .into_iter()
                    .map(|member| self.erase_type_params(member, generics, depth + 1))
                    .collect();
                self.arena_mut().intersection(&members)
            }
            Type::Tuple {
                is_readonly,
                elements,
            } => {
                let elements = elements
                    .into_iter()
                    .map(|mut element| {
                        element.ty = self.erase_type_params(element.ty, generics, depth + 1);
                        element
                    })
                    .collect();
                self.arena_mut().intern(Type::Tuple {
                    is_readonly,
                    elements,
                })
            }
            Type::EffectRow(row) => {
                let throws = self.erase_type_params(row.throws, generics, depth + 1);
                let mut row_vars: Vec<SymbolId> = row
                    .row_vars
                    .into_iter()
                    .filter(|var| !generics.contains(var))
                    .collect();
                row_vars.sort_unstable();
                row_vars.dedup();
                self.arena_mut().effect_row(crate::ty::arena::EffectRow {
                    throws,
                    injects: row.injects,
                    row_vars,
                })
            }
            Type::Callable(callable) => {
                let params = callable
                    .params
                    .into_iter()
                    .map(|mut param| {
                        param.ty = self.erase_type_params(param.ty, generics, depth + 1);
                        param
                    })
                    .collect();
                let return_type = self.erase_type_params(callable.return_type, generics, depth + 1);
                self.arena_mut().intern(Type::Callable(CallableType {
                    params,
                    return_type,
                    ..callable
                }))
            }
            _ => ty,
        }
    }
}
