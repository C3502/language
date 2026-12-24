//! Compile-time type computation: `type` blocks, type-level `match`, and
//! `infer` pattern matching.
//!
//! Type blocks run local aliases and returns; `match` distributes over
//! unions, matches tuples and nominal/callable/constructor shapes, binds
//! `infer` variables transactionally, and merges arms into a canonical union.

use std::collections::{HashMap, HashSet};

use tsp_syntax::ast::{
    ReturnStmt, ReturnValue, TypeAliasStmt, TypeBlock, TypeBlockItem, TypeMatch, TypeMatchArmBody,
    TypeMatchBlock, TypeMatchBlockItem, TypeMatchPattern,
};

use crate::ty::arena::{CallableType, TupleElementType, Type, TypeArena, TypeId};
use crate::ty::lower::{substitute, substitute_callable, InferInfo, TypeEnv, TypeLowerer};
use crate::ty::subtype::{is_assignable, is_equivalent, param_slots};
use crate::SymbolId;

/// Transient inference bindings collected while matching one pattern.
#[derive(Clone)]
struct MatchCtx<'a> {
    infers: &'a [InferInfo],
    bindings: HashMap<SymbolId, TypeId>,
}

impl<'a> TypeLowerer<'a> {
    /// Executes a `type` computation block against `env`.
    pub(crate) fn execute_type_block(&mut self, block: &TypeBlock, env: &TypeEnv) -> TypeId {
        let mut env = env.clone();
        let mut result = None;
        for item in &block.items {
            if result.is_some() || self.pending_return.is_some() {
                break;
            }
            let value = match item {
                TypeBlockItem::TypeAlias(alias) => {
                    self.bind_local_alias(alias, &mut env);
                    continue;
                }
                TypeBlockItem::Return(ret) => self.lower_return(ret, &env),
                TypeBlockItem::Match(matched) => self.compute_type_match(matched, &env),
            };
            result = Some(self.pending_return.take().unwrap_or(value));
        }
        match result {
            Some(value) => value,
            None => {
                self.error(
                    "E2102",
                    "type computation does not return a type",
                    block.span,
                );
                TypeId::ERROR
            }
        }
    }

    /// Binds a local single-line type alias in a block.
    pub(crate) fn bind_local_alias(&mut self, alias: &TypeAliasStmt, env: &mut TypeEnv) {
        let ty = self.lower(&alias.ty, env);
        env.locals.insert(alias.name.name.clone(), ty);
    }
    fn lower_return(&mut self, ret: &ReturnStmt, env: &TypeEnv) -> TypeId {
        match &ret.value {
            None => TypeId::VOID,
            Some(ReturnValue::Type(ty)) => self.lower(ty, env),
            Some(ReturnValue::Expr(_)) => {
                self.error(
                    "E2102",
                    "type computation cannot return a value expression",
                    ret.span,
                );
                TypeId::ERROR
            }
        }
    }

    /// Evaluates type-level `match`, distributing over union members.
    pub(crate) fn compute_type_match(&mut self, matched: &TypeMatch, env: &TypeEnv) -> TypeId {
        let scrutinee = self.lower(&matched.scrutinee, env);
        if self.pending_return.is_some() || scrutinee == TypeId::ERROR {
            return TypeId::ERROR;
        }
        if scrutinee == TypeId::NEVER {
            return TypeId::NEVER;
        }
        if let Type::Union(members) = self.world.arena.get(scrutinee).clone() {
            let mut results = Vec::with_capacity(members.len());
            for member in members {
                let narrowed = self.narrow_env(&matched.scrutinee, env, member);
                results.push(self.match_arms(member, matched, &narrowed));
                if self.pending_return.is_some() {
                    return TypeId::ERROR;
                }
            }
            return self.world.arena.union(&results);
        }
        self.match_arms(scrutinee, matched, env)
    }
    fn match_arms(&mut self, scrutinee: TypeId, matched: &TypeMatch, env: &TypeEnv) -> TypeId {
        for arm in &matched.arms {
            let (infers, bindings) = match &arm.pattern {
                TypeMatchPattern::Wildcard(_) => (Vec::new(), HashMap::new()),
                TypeMatchPattern::Type(pattern) => {
                    let (pattern_ty, infers) = self.lower_pattern(pattern, env);
                    let mut bindings = HashMap::new();
                    let hit = self.match_type(scrutinee, pattern_ty, &infers, &mut bindings);
                    if self.pending_return.is_some() {
                        return TypeId::ERROR;
                    }
                    if !hit {
                        continue;
                    }
                    (infers, bindings)
                }
            };
            let mut arm_env = env.clone();
            for info in &infers {
                let value = bindings
                    .get(&info.symbol)
                    .copied()
                    .unwrap_or(TypeId::UNKNOWN);
                arm_env.locals.insert(info.name.clone(), value);
            }
            let value = match &arm.body {
                TypeMatchArmBody::Type(ty) => self.lower(ty, &arm_env),
                TypeMatchArmBody::Block(block) => self.eval_match_block(block, &arm_env),
            };
            return if self.pending_return.is_some() {
                TypeId::NEVER
            } else {
                value
            };
        }
        TypeId::NEVER
    }
    fn eval_match_block(&mut self, block: &TypeMatchBlock, env: &TypeEnv) -> TypeId {
        let mut env = env.clone();
        for item in &block.items {
            match item {
                TypeMatchBlockItem::TypeAlias(alias) => self.bind_local_alias(alias, &mut env),
                TypeMatchBlockItem::Yield { ty, .. } => return self.lower(ty, &env),
                TypeMatchBlockItem::Return(ret) => {
                    let value = self.lower_return(ret, &env);
                    self.pending_return = Some(self.pending_return.take().unwrap_or(value));
                    return TypeId::NEVER;
                }
                TypeMatchBlockItem::Match(nested) => {
                    let _ = self.compute_type_match(nested, &env);
                    if self.pending_return.is_some() {
                        return TypeId::NEVER;
                    }
                }
            }
        }
        if let Some(tail) = &block.tail {
            return self.lower(tail, &env);
        }
        self.error("E2102", "match arm block yields no type", block.span);
        TypeId::ERROR
    }

    /// Matches `scrutinee` against `pattern`, committing bindings on success.
    pub(crate) fn match_type(
        &mut self,
        scrutinee: TypeId,
        pattern: TypeId,
        infers: &[InferInfo],
        bindings: &mut HashMap<SymbolId, TypeId>,
    ) -> bool {
        let mut ctx = MatchCtx {
            infers,
            bindings: bindings.clone(),
        };
        if self.match_inner(scrutinee, pattern, &mut ctx) {
            *bindings = ctx.bindings;
            true
        } else {
            false
        }
    }
    fn match_inner(&mut self, scrutinee: TypeId, pattern: TypeId, ctx: &mut MatchCtx<'_>) -> bool {
        if scrutinee == TypeId::ERROR || pattern == TypeId::ERROR {
            return true;
        }
        let pattern_ty = self.world.arena.get(pattern).clone();
        if let Type::TypeParam { symbol, .. } = &pattern_ty {
            if ctx.infers.iter().any(|info| info.symbol == *symbol) {
                return self.bind_infer(*symbol, scrutinee, ctx);
            }
        }
        if !self.contains_infer(pattern, ctx.infers) {
            return is_assignable(self.world, scrutinee, pattern);
        }
        let scrutinee_ty = self.world.arena.get(scrutinee).clone();
        match (&scrutinee_ty, &pattern_ty) {
            (_, Type::Union(members)) => members
                .iter()
                .any(|m| self.match_type(scrutinee, *m, ctx.infers, &mut ctx.bindings)),
            (_, Type::Intersection(members)) => members
                .iter()
                .all(|m| self.match_type(scrutinee, *m, ctx.infers, &mut ctx.bindings)),
            (
                Type::Tuple {
                    is_readonly: sr,
                    elements: source,
                },
                Type::Tuple {
                    is_readonly: pr,
                    elements: pat,
                },
            ) => !(!*pr && *sr) && self.match_tuple(source, *sr, pat, ctx),
            (_, Type::Nominal { symbol, args }) => {
                self.match_nominal(scrutinee, *symbol, args, ctx)
            }
            (_, Type::Callable(target)) => {
                let source = self.signatures_of(scrutinee, target.is_constructor);
                !source.is_empty()
                    && self.signatures_match(&source, std::slice::from_ref(target), ctx)
            }
            _ => false,
        }
    }
    fn match_tuple(
        &mut self,
        source: &[TupleElementType],
        source_readonly: bool,
        pattern: &[TupleElementType],
        ctx: &mut MatchCtx<'_>,
    ) -> bool {
        let Some(rest_index) = pattern.iter().position(|e| e.is_rest) else {
            if source.iter().any(|e| e.is_rest) || source.len() != pattern.len() {
                return false;
            }
            return source
                .iter()
                .zip(pattern)
                .all(|(s, p)| self.match_type(s.ty, p.ty, ctx.infers, &mut ctx.bindings));
        };
        let (prefix, suffix) = (&pattern[..rest_index], &pattern[rest_index + 1..]);
        if let Some(rest_pos) = source.iter().position(|e| e.is_rest) {
            if !suffix.is_empty() || rest_pos + 1 < source.len() {
                return false;
            }
            for (index, element) in prefix.iter().enumerate() {
                let source_ty = if index < rest_pos {
                    source[index].ty
                } else {
                    self.rest_element(source[rest_pos].ty)
                };
                if !self.match_type(source_ty, element.ty, ctx.infers, &mut ctx.bindings) {
                    return false;
                }
            }
            let mut middle = source[prefix.len().min(rest_pos)..rest_pos].to_vec();
            let mut rest = source[rest_pos].clone();
            rest.is_rest |= prefix.len() <= rest_pos;
            middle.push(rest);
            let tuple = self.world.arena.intern(Type::Tuple {
                is_readonly: source_readonly,
                elements: middle,
            });
            return self.match_rest(&pattern[rest_index], tuple, ctx);
        }
        if source.len() < prefix.len() + suffix.len() {
            return false;
        }
        for (index, element) in prefix.iter().enumerate() {
            if !self.match_type(source[index].ty, element.ty, ctx.infers, &mut ctx.bindings) {
                return false;
            }
        }
        let tail = source.len() - suffix.len();
        for (offset, element) in suffix.iter().enumerate() {
            if !self.match_type(
                source[tail + offset].ty,
                element.ty,
                ctx.infers,
                &mut ctx.bindings,
            ) {
                return false;
            }
        }
        let elements = source[prefix.len()..tail].to_vec();
        let tuple = self.world.arena.intern(Type::Tuple {
            is_readonly: source_readonly,
            elements,
        });
        self.match_rest(&pattern[rest_index], tuple, ctx)
    }
    fn match_rest(
        &mut self,
        pattern: &TupleElementType,
        tuple: TypeId,
        ctx: &mut MatchCtx<'_>,
    ) -> bool {
        if self.is_infer_ty(pattern.ty, ctx.infers) {
            return self.match_type(tuple, pattern.ty, ctx.infers, &mut ctx.bindings);
        }
        let element = self.rest_element(pattern.ty);
        let Type::Tuple { elements, .. } = self.world.arena.get(tuple).clone() else {
            return self.match_type(tuple, element, ctx.infers, &mut ctx.bindings);
        };
        elements.into_iter().all(|item| {
            let ty = if item.is_rest {
                self.rest_element(item.ty)
            } else {
                item.ty
            };
            self.match_type(ty, element, ctx.infers, &mut ctx.bindings)
        })
    }
    fn match_nominal(
        &mut self,
        scrutinee: TypeId,
        pattern_symbol: SymbolId,
        pattern_args: &[TypeId],
        ctx: &mut MatchCtx<'_>,
    ) -> bool {
        for constructor in [false, true] {
            let signatures = {
                let registry = &self.world.registry;
                if constructor {
                    registry.construct_signatures(pattern_symbol)
                } else {
                    registry.call_signatures(pattern_symbol)
                }
            }
            .map(<[_]>::to_vec);
            let Some(signatures) = signatures else {
                continue;
            };
            let source = self.signatures_of(scrutinee, constructor);
            if source.is_empty() {
                continue;
            }
            let target = self.instantiate_signatures(pattern_symbol, pattern_args, &signatures);
            return self.signatures_match(&source, &target, ctx);
        }
        if let Type::Tuple { elements, .. } = self.world.arena.get(scrutinee).clone() {
            if self.world.well_known().is_readonly_array(pattern_symbol) && pattern_args.len() == 1
            {
                let members: Vec<_> = elements
                    .iter()
                    .map(|e| {
                        if e.is_rest {
                            self.rest_element(e.ty)
                        } else {
                            e.ty
                        }
                    })
                    .collect();
                let union = self.world.arena.union(&members);
                return self.match_type(union, pattern_args[0], ctx.infers, &mut ctx.bindings);
            }
        }
        let Type::Nominal { symbol, args } = self.world.arena.get(scrutinee).clone() else {
            return false;
        };
        let Some(found) = self.nominal_args_for(symbol, &args, pattern_symbol) else {
            return false;
        };
        found.len() == pattern_args.len()
            && found
                .into_iter()
                .zip(pattern_args)
                .all(|(s, p)| self.match_type(s, *p, ctx.infers, &mut ctx.bindings))
    }
    fn instantiate_signatures(
        &mut self,
        symbol: SymbolId,
        args: &[TypeId],
        signatures: &[CallableType],
    ) -> Vec<CallableType> {
        let subst = self.nominal_subst(symbol, args);
        signatures
            .iter()
            .map(|sig| substitute_callable(&mut self.world.arena, sig, &subst))
            .collect()
    }
    fn signatures_match(
        &mut self,
        source: &[CallableType],
        target: &[CallableType],
        ctx: &mut MatchCtx<'_>,
    ) -> bool {
        let mut merged = ctx.clone();
        for pattern in target {
            let mut matched: Option<MatchCtx<'_>> = None;
            for sig in source {
                let mut trial = merged.clone();
                if !self.match_call_signature(sig, pattern, &mut trial) {
                    continue;
                }
                match &mut matched {
                    None => matched = Some(trial),
                    Some(acc) => {
                        for (symbol, value) in trial.bindings {
                            acc.bindings
                                .entry(symbol)
                                .and_modify(|old| *old = self.world.arena.union(&[*old, value]))
                                .or_insert(value);
                        }
                    }
                }
            }
            let Some(next) = matched else { return false };
            merged = next;
        }
        ctx.bindings = merged.bindings;
        true
    }
    fn match_call_signature(
        &mut self,
        source: &CallableType,
        pattern: &CallableType,
        ctx: &mut MatchCtx<'_>,
    ) -> bool {
        if source.is_constructor != pattern.is_constructor {
            return false;
        }
        if let Some((rest, fixed)) = pattern
            .params
            .split_last()
            .filter(|(last, _)| last.is_rest && self.is_infer_ty(last.ty, ctx.infers))
        {
            for (index, param) in fixed.iter().enumerate() {
                let Some(source_param) = source.params.get(index) else {
                    if param.is_optional {
                        continue;
                    }
                    return false;
                };
                if !self.match_param_slot(source_param.ty, param.ty, ctx) {
                    return false;
                }
            }
            let remaining = source.params.get(fixed.len()..).unwrap_or(&[]);
            let tuple = self.tuple_from_params(remaining);
            return self.match_type(tuple, rest.ty, ctx.infers, &mut ctx.bindings)
                && self.match_type(
                    source.return_type,
                    pattern.return_type,
                    ctx.infers,
                    &mut ctx.bindings,
                );
        }
        let slots = param_slots(self.world, &source.params);
        let patterns = param_slots(self.world, &pattern.params);
        let mut index = 0;
        for slot in &patterns {
            if slot.rest {
                return slots[index..]
                    .iter()
                    .all(|s| self.match_param_slot(s.ty, slot.ty, ctx))
                    && self.match_type(
                        source.return_type,
                        pattern.return_type,
                        ctx.infers,
                        &mut ctx.bindings,
                    );
            }
            let Some(source_slot) = slots.get(index) else {
                if slot.optional {
                    continue;
                }
                return false;
            };
            if (!source_slot.optional && slot.optional)
                || !self.match_param_slot(source_slot.ty, slot.ty, ctx)
            {
                return false;
            }
            if !source_slot.rest {
                index += 1;
            }
        }
        slots[index..].iter().all(|slot| slot.optional || slot.rest)
            && self.match_type(
                source.return_type,
                pattern.return_type,
                ctx.infers,
                &mut ctx.bindings,
            )
    }
    fn match_param_slot(
        &mut self,
        source: TypeId,
        pattern: TypeId,
        ctx: &mut MatchCtx<'_>,
    ) -> bool {
        if self.contains_infer(pattern, ctx.infers) {
            self.match_type(source, pattern, ctx.infers, &mut ctx.bindings)
        } else {
            is_assignable(self.world, pattern, source)
        }
    }
    fn bind_infer(&mut self, symbol: SymbolId, value: TypeId, ctx: &mut MatchCtx<'_>) -> bool {
        let Some(info) = ctx.infers.iter().find(|info| info.symbol == symbol) else {
            return true;
        };
        if let Some(&existing) = ctx.bindings.get(&symbol) {
            return is_equivalent(&self.world.arena, existing, value);
        }
        if let Some(constraint) = info.constraint {
            let constraint = self.instantiate_infers(constraint, (symbol, value), ctx);
            if !self.satisfies_constraint(value, constraint) {
                return false;
            }
        }
        ctx.bindings.insert(symbol, value);
        true
    }
    fn instantiate_infers(
        &mut self,
        ty: TypeId,
        current: (SymbolId, TypeId),
        ctx: &MatchCtx<'_>,
    ) -> TypeId {
        let subst: HashMap<SymbolId, TypeId> = ctx
            .infers
            .iter()
            .map(|info| {
                let value = ctx.bindings.get(&info.symbol).copied().unwrap_or_else(|| {
                    if info.symbol == current.0 {
                        current.1
                    } else {
                        self.world.arena.intern(Type::TypeParam {
                            symbol: info.symbol,
                            name: info.name.clone(),
                        })
                    }
                });
                (info.symbol, value)
            })
            .collect();
        substitute(&mut self.world.arena, ty, &subst)
    }
    fn satisfies_constraint(&mut self, value: TypeId, constraint: TypeId) -> bool {
        let Type::Tuple { elements, .. } = self.world.arena.get(value).clone() else {
            return is_assignable(self.world, value, constraint);
        };
        let Type::Nominal { symbol, args } = self.world.arena.get(constraint).clone() else {
            return is_assignable(self.world, value, constraint);
        };
        let wk = self.world.well_known();
        if args.len() != 1 || !(wk.is_array(symbol) || wk.is_readonly_array(symbol)) {
            return is_assignable(self.world, value, constraint);
        }
        elements.into_iter().all(|item| {
            let ty = if item.is_rest {
                self.rest_element(item.ty)
            } else {
                item.ty
            };
            is_assignable(self.world, ty, args[0])
        })
    }
    fn is_infer_ty(&self, ty: TypeId, infers: &[InferInfo]) -> bool {
        matches!(self.world.arena.get(ty), Type::TypeParam { symbol, .. } if infers.iter().any(|i| i.symbol == *symbol))
    }
    fn contains_infer(&self, ty: TypeId, infers: &[InferInfo]) -> bool {
        fn walk(arena: &TypeArena, ty: TypeId, infers: &[InferInfo], depth: u32) -> bool {
            if depth > 32 {
                return false;
            }
            match arena.get(ty) {
                Type::TypeParam { symbol, .. } => infers.iter().any(|i| i.symbol == *symbol),
                Type::Nominal { args, .. } | Type::Union(args) | Type::Intersection(args) => {
                    args.iter().any(|arg| walk(arena, *arg, infers, depth + 1))
                }
                Type::Tuple { elements, .. } => elements
                    .iter()
                    .any(|e| walk(arena, e.ty, infers, depth + 1)),
                Type::Callable(c) => {
                    c.params
                        .iter()
                        .any(|p| walk(arena, p.ty, infers, depth + 1))
                        || walk(arena, c.return_type, infers, depth + 1)
                }
                _ => false,
            }
        }
        walk(&self.world.arena, ty, infers, 0)
    }

    /// Finds the arguments of `target` in the nominal supertype closure.
    pub(crate) fn nominal_args_for(
        &mut self,
        symbol: SymbolId,
        args: &[TypeId],
        target: SymbolId,
    ) -> Option<Vec<TypeId>> {
        self.nominal_args_rec(symbol, args, target, &mut HashSet::new())
    }
    fn nominal_args_rec(
        &mut self,
        symbol: SymbolId,
        args: &[TypeId],
        target: SymbolId,
        visited: &mut HashSet<SymbolId>,
    ) -> Option<Vec<TypeId>> {
        if symbol == target {
            return Some(args.to_vec());
        }
        if !visited.insert(symbol) {
            return None;
        }
        let subst = self.nominal_subst(symbol, args);
        let supertypes = self.world.registry.supertypes(symbol);
        let result = supertypes.into_iter().find_map(|supertype| {
            let mut stack = vec![substitute(&mut self.world.arena, supertype, &subst)];
            while let Some(ty) = stack.pop() {
                match self.world.arena.get(ty).clone() {
                    Type::Nominal { symbol, args } => {
                        if let Some(found) = self.nominal_args_rec(symbol, &args, target, visited) {
                            return Some(found);
                        }
                    }
                    Type::Intersection(members) => stack.extend(members),
                    _ => {}
                }
            }
            None
        });
        visited.remove(&symbol);
        result
    }
}
