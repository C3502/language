//! Structural equivalence and assignability over interned types.
//!
//! [`is_equivalent`] compares normalized types structurally, ignoring tuple
//! labels and parameter names. [`is_assignable`] implements assignability:
//! strict numeric separation, literal widening, union/intersection rules,
//! nominal inheritance and declared variance, tuple rules, and structural
//! callable/constructor compatibility.

use std::collections::{HashMap, HashSet};

use crate::ty::arena::{
    CallableParam, CallableType, CapabilityKey, LiteralTypeValue, TupleElementType, Type,
    TypeArena, TypeId,
};
use crate::ty::TypeWorld;
use crate::SymbolId;
use tsp_syntax::ast::AccessModifier;

const MAX_DEPTH: u32 = 64;

/// Returns whether two types are structurally equivalent.
pub fn is_equivalent(arena: &TypeArena, a: TypeId, b: TypeId) -> bool {
    equivalent(arena, a, b, 0)
}
fn equivalent(arena: &TypeArena, a: TypeId, b: TypeId, depth: u32) -> bool {
    if a == b {
        return true;
    }
    if depth > MAX_DEPTH {
        return true;
    }
    let next = depth + 1;
    match (arena.get(a), arena.get(b)) {
        (Type::Error, _) | (_, Type::Error) => true,
        (Type::Literal(l), Type::Literal(r)) => l == r,
        (
            Type::Nominal {
                symbol: ls,
                args: la,
            },
            Type::Nominal {
                symbol: rs,
                args: ra,
            },
        ) => {
            ls == rs
                && la.len() == ra.len()
                && la
                    .iter()
                    .zip(ra)
                    .all(|(l, r)| equivalent(arena, *l, *r, next))
        }
        (Type::TypeParam { symbol: l, .. }, Type::TypeParam { symbol: r, .. }) => l == r,
        (
            Type::Tuple {
                is_readonly: lr,
                elements: le,
            },
            Type::Tuple {
                is_readonly: rr,
                elements: re,
            },
        ) => {
            lr == rr
                && le.len() == re.len()
                && le
                    .iter()
                    .zip(re)
                    .all(|(l, r)| l.is_rest == r.is_rest && equivalent(arena, l.ty, r.ty, next))
        }
        (Type::Union(l), Type::Union(r)) | (Type::Intersection(l), Type::Intersection(r)) => {
            unordered(arena, l, r, next)
        }
        // Overload order is part of the projection ABI. Structurally equal
        // signatures can share an index only when they occupy the same slot.
        (Type::OverloadSet(l), Type::OverloadSet(r)) => {
            l.len() == r.len()
                && l.iter()
                    .zip(r)
                    .all(|(l, r)| equivalent(arena, *l, *r, next))
        }
        (Type::Callable(l), Type::Callable(r)) => {
            l.is_constructor == r.is_constructor
                && callable_async_equivalent(arena, l, r)
                && l.type_params == r.type_params
                && l.params.len() == r.params.len()
                && l.params.iter().zip(&r.params).all(|(l, r)| {
                    l.is_optional == r.is_optional
                        && l.is_rest == r.is_rest
                        && equivalent(arena, l.ty, r.ty, next)
                })
                && equivalent(arena, l.return_type, r.return_type, next)
                && equivalent(arena, l.throws, r.throws, next)
                && capabilities_equivalent(arena, &l.injects, &r.injects, next)
                && l.with_row_vars == r.with_row_vars
                && l.throws_params == r.throws_params
                && l.inject_params == r.inject_params
        }
        (Type::EffectRow(l), Type::EffectRow(r)) => {
            equivalent(arena, l.throws, r.throws, next)
                && l.injects.len() == r.injects.len()
                && l.injects.iter().all(|key| r.injects.contains(key))
                && l.row_vars == r.row_vars
        }
        (Type::Namespace(l), Type::Namespace(r))
        | (Type::ConstructorOf(l), Type::ConstructorOf(r)) => l == r,
        _ => false,
    }
}

/// Whether two callable signatures expose the same asynchronous contract.
///
/// `async` is an implementation modifier: an async function's externally
/// visible contract is its `Promise<T, E>` return type. Structural equality
/// therefore ignores the modifier only when both signatures already return a
/// promise; an ordinary non-promise return type keeps the modifier relevant.
fn callable_async_equivalent(arena: &TypeArena, left: &CallableType, right: &CallableType) -> bool {
    left.is_async == right.is_async
        || ((left.is_async || right.is_async)
            && is_promise_type(arena, left.return_type)
            && is_promise_type(arena, right.return_type))
}

fn is_promise_type(arena: &TypeArena, ty: TypeId) -> bool {
    matches!(
        arena.get(ty),
        Type::Nominal { symbol, .. } if arena.well_known().is_promise(*symbol)
    )
}

/// Whether `source` may satisfy `target`'s async modifier.
///
/// An async implementation has an external `Promise` contract, so it may
/// implement a plain signature with a compatible promise return type. The
/// reverse direction remains distinct, and an async declaration whose lowered
/// return type is not a promise cannot satisfy a plain signature.
pub(crate) fn async_callable_compatible(
    arena: &TypeArena,
    source: &CallableType,
    target: &CallableType,
) -> bool {
    source.is_async == target.is_async
        || (source.is_async && !target.is_async && is_promise_type(arena, source.return_type))
}

fn capabilities_equivalent(
    _arena: &TypeArena,
    a: &[crate::ty::arena::CapabilityKey],
    b: &[crate::ty::arena::CapabilityKey],
    _depth: u32,
) -> bool {
    a.len() == b.len() && a.iter().all(|key| b.contains(key))
}
fn unordered(arena: &TypeArena, a: &[TypeId], b: &[TypeId], depth: u32) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut used = vec![false; b.len()];
    for left in a {
        let pos = b
            .iter()
            .enumerate()
            .position(|(i, right)| !used[i] && equivalent(arena, *left, *right, depth));
        let Some(pos) = pos else { return false };
        used[pos] = true;
    }
    true
}

/// Returns whether a value of `source` is assignable to `target`.
pub fn is_assignable(world: &TypeWorld, source: TypeId, target: TypeId) -> bool {
    Checker::new(world).assignable(source, target)
}

/// Assignability used at an explicit parameter-polymorphic `@Forward` slot.
///
/// The callee forwards the actual callback's capabilities to its own caller,
/// so the callback may require more capabilities than the parameter's declared
/// callable type. Every other structural rule remains unchanged.
pub fn is_assignable_allowing_capabilities(
    world: &TypeWorld,
    source: TypeId,
    target: TypeId,
) -> bool {
    Checker::new_with_capabilities(world, true).assignable(source, target)
}

/// One flattened callable parameter slot (rest tuples are expanded).
#[derive(Clone, Copy)]
pub(crate) struct Slot {
    pub ty: TypeId,
    pub optional: bool,
    pub rest: bool,
}
pub(crate) fn param_slots(world: &TypeWorld, params: &[CallableParam]) -> Vec<Slot> {
    let mut slots = Vec::new();
    for param in params {
        if !param.is_rest {
            slots.push(Slot {
                ty: param.ty,
                optional: param.is_optional,
                rest: false,
            });
        } else if let Type::Tuple { elements, .. } = world.arena.get(param.ty) {
            for element in elements {
                let ty = if element.is_rest {
                    world.arena.array_element(element.ty).unwrap_or(element.ty)
                } else {
                    element.ty
                };
                slots.push(Slot {
                    ty,
                    optional: element.is_rest,
                    rest: element.is_rest,
                });
            }
        } else {
            let ty = world.arena.array_element(param.ty).unwrap_or(param.ty);
            slots.push(Slot {
                ty,
                optional: true,
                rest: true,
            });
        }
    }
    slots
}

struct Checker<'a> {
    world: &'a TypeWorld,
    frames: [Vec<HashMap<SymbolId, TypeId>>; 2],
    this_frames: [Vec<TypeId>; 2],
    visiting: HashSet<(TypeId, TypeId, u8, u8)>,
    depth: u32,
    allow_extra_capabilities: bool,
}

impl<'a> Checker<'a> {
    fn new(world: &'a TypeWorld) -> Self {
        Self::new_with_capabilities(world, false)
    }

    fn new_with_capabilities(world: &'a TypeWorld, allow_extra_capabilities: bool) -> Self {
        Self {
            world,
            frames: [Vec::new(), Vec::new()],
            this_frames: [Vec::new(), Vec::new()],
            visiting: HashSet::new(),
            depth: 0,
            allow_extra_capabilities,
        }
    }

    fn assignable(&mut self, source: TypeId, target: TypeId) -> bool {
        self.sided(source, 0, target, 1)
    }
    fn resolve(&self, side: u8, ty: TypeId) -> TypeId {
        let mut ty = ty;
        for _ in 0..32 {
            let Type::TypeParam { symbol, .. } = self.world.arena.get(ty) else {
                break;
            };
            let frame = self.frames[side as usize]
                .iter()
                .rev()
                .find_map(|f| f.get(symbol).copied());
            let Some(next) = frame else { break };
            if next == ty {
                break;
            }
            ty = next;
        }
        ty
    }
    fn resolve_this(&self, side: u8, ty: TypeId) -> TypeId {
        if ty == TypeId::THIS {
            self.this_frames[side as usize]
                .last()
                .copied()
                .unwrap_or(ty)
        } else {
            ty
        }
    }
    fn with_frame<R>(
        &mut self,
        side: u8,
        frame: HashMap<SymbolId, TypeId>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        self.frames[side as usize].push(frame);
        let result = f(self);
        self.frames[side as usize].pop();
        result
    }
    fn with_this_frame<R>(
        &mut self,
        side: u8,
        this_ty: TypeId,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        if !self.this_frames[side as usize].is_empty() {
            return f(self);
        }
        self.this_frames[side as usize].push(this_ty);
        let result = f(self);
        self.this_frames[side as usize].pop();
        result
    }
    fn sided(&mut self, source: TypeId, s_side: u8, target: TypeId, t_side: u8) -> bool {
        let source = self.resolve(s_side, source);
        let source = self.resolve_this(s_side, source);
        let target = self.resolve(t_side, target);
        let target = self.resolve_this(t_side, target);
        if source == target {
            return true;
        }
        let key = (source, target, s_side, t_side);
        if self.visiting.contains(&key) {
            return true;
        }
        if self.depth >= MAX_DEPTH {
            return false;
        }
        self.visiting.insert(key);
        self.depth += 1;
        let result = self.sided_inner(source, s_side, target, t_side);
        self.depth -= 1;
        self.visiting.remove(&key);
        result
    }
    fn sided_inner(&mut self, source: TypeId, s_side: u8, target: TypeId, t_side: u8) -> bool {
        let world = self.world;
        let arena = &world.arena;
        match (arena.get(source), arena.get(target)) {
            (Type::Error, _) | (_, Type::Error) => true,
            (Type::Never, _) | (_, Type::Unknown) => true,
            (Type::Unknown, _) | (_, Type::Never) => false,
            (Type::Union(members), _) => members
                .iter()
                .all(|m| self.sided(*m, s_side, target, t_side)),
            (_, Type::Union(members)) => members
                .iter()
                .any(|m| self.sided(source, s_side, *m, t_side)),
            (_, Type::Intersection(members)) => members
                .iter()
                .all(|m| self.sided(source, s_side, *m, t_side)),
            (Type::Intersection(members), _) => members
                .iter()
                .any(|m| self.sided(*m, s_side, target, t_side)),
            (Type::TypeParam { symbol, .. }, _) => {
                // An unresolved type parameter is represented by its declared
                // upper bound. Concrete instantiations must satisfy that
                // bound, so every possible value of `T extends Bound` is
                // assignable to `Bound` (and to its supertypes).
                self.world
                    .type_param_info(*symbol)
                    .and_then(|info| info.constraint)
                    .is_some_and(|constraint| self.sided(constraint, s_side, target, t_side))
            }
            (Type::Literal(l), Type::Literal(r)) => l == r,
            (Type::Literal(l), Type::Nominal { symbol, .. }) => self.literal_assignable(l, *symbol),
            (Type::Literal(_), _) => false,
            (Type::Undefined, Type::Void) => true,
            (
                Type::Tuple {
                    is_readonly: sr,
                    elements: se,
                },
                Type::Tuple {
                    is_readonly: tr,
                    elements: te,
                },
            ) => self.tuple_assignable(se, *sr, te, *tr, s_side, t_side),
            (Type::Tuple { elements, .. }, Type::Nominal { symbol, args }) => {
                self.tuple_to_nominal(elements, *symbol, args, s_side, t_side)
            }
            (Type::Callable(l), Type::Callable(r)) => {
                self.callable_assignable(l, s_side, r, t_side)
            }
            // Overload sets are structural: their ordered signatures must be
            // equivalent, ignoring parameter names. Interning now preserves
            // parameter names, so two equal overload sets can have different
            // `TypeId`s.
            (Type::OverloadSet(l), Type::OverloadSet(r)) => {
                l.len() == r.len()
                    && l.iter()
                        .zip(r)
                        .all(|(left, right)| equivalent(arena, *left, *right, self.depth))
            }
            (Type::EffectRow(l), Type::EffectRow(r)) => {
                let (l_throws, l_injects, l_vars) = self.resolve_row_side(s_side, l);
                let (r_throws, r_injects, r_vars) = self.resolve_row_side(t_side, r);
                let throws_ok = l_throws.iter().all(|source| {
                    r_throws
                        .iter()
                        .any(|target| self.sided(*source, s_side, *target, t_side))
                });
                throws_ok
                    && self.capabilities_cover(&l_injects, s_side, &r_injects, t_side)
                    && l_vars.iter().all(|var| r_vars.contains(var))
            }
            (Type::Callable(c), Type::Nominal { symbol, args }) => {
                self.callable_to_nominal(c, s_side, *symbol, args, t_side)
            }
            (Type::Nominal { symbol, args }, Type::Callable(c)) => {
                self.nominal_to_callable(*symbol, args, s_side, c, t_side)
            }
            (Type::Nominal { symbol, args }, Type::Nominal { .. }) => {
                self.nominal_assignable(source, *symbol, args, s_side, target, t_side)
            }
            (Type::ConstructorOf(l), Type::ConstructorOf(r)) => {
                l == r || {
                    let ls = world.registry.constructors(*l);
                    let rs = world.registry.constructors(*r);
                    self.signatures_assignable(ls, 0, rs, 1)
                }
            }
            (Type::ConstructorOf(symbol), Type::Callable(c)) => {
                let ls = world.registry.constructors(*symbol);
                self.signatures_assignable(ls, 0, std::slice::from_ref(c), t_side)
            }
            (Type::Callable(c), Type::ConstructorOf(symbol)) => {
                let rs = world.registry.constructors(*symbol);
                self.signatures_assignable(std::slice::from_ref(c), s_side, rs, 1)
            }
            (
                Type::ConstructorOf(symbol),
                Type::Nominal {
                    symbol: target_symbol,
                    args,
                },
            ) => {
                let (symbol, target_symbol, args) = (*symbol, *target_symbol, args.as_slice());
                let Some(source) = self.constructor_contract_signatures(symbol) else {
                    return false;
                };
                let target = self.nominal_signatures(target_symbol, true);
                if target.is_empty() {
                    return false;
                }
                let frame = nominal_frame(world, target_symbol, args);
                self.with_frame(t_side, frame, |c| {
                    c.signatures_assignable(&source, 0, &target, t_side)
                        && c.class_static_members_satisfy(symbol, target_symbol, s_side, t_side)
                })
            }
            (Type::Nominal { symbol, args }, Type::ConstructorOf(target_symbol)) => {
                let source = self.nominal_signatures(*symbol, true);
                let target = world.registry.constructors(*target_symbol);
                if source.is_empty() || target.is_empty() {
                    return false;
                }
                let frame = nominal_frame(world, *symbol, args);
                self.with_frame(s_side, frame, |c| {
                    c.signatures_assignable(&source, s_side, target, 1)
                })
            }
            (Type::Namespace(l), Type::Namespace(r)) => l == r,
            // `this` is already instantiated to the current receiver by the
            // checker when it occurs in a class/interface member signature.
            // It must not act as a wildcard nominal type here: doing so makes
            // arbitrary values assignable to/from `this` outside that
            // receiver-specific context.
            _ => false,
        }
    }
    fn literal_assignable(&self, literal: &LiteralTypeValue, symbol: SymbolId) -> bool {
        let wk = self.world.well_known();
        match literal {
            LiteralTypeValue::Int(value) => {
                wk.is_int(symbol)
                    || wk
                        .int_range(symbol)
                        .is_some_and(|(lo, hi)| *value >= lo && *value <= hi)
            }
            LiteralTypeValue::FloatBits(_) => wk.is_float(symbol),
            LiteralTypeValue::String(_) => wk.is_string(symbol),
            LiteralTypeValue::Bool(_) => wk.is_boolean(symbol),
        }
    }
    fn tuple_pairs(
        &self,
        source: &[TupleElementType],
        target: &[TupleElementType],
    ) -> Option<Vec<(TypeId, TypeId)>> {
        let (s_rest, t_rest) = (
            source.iter().position(|e| e.is_rest),
            target.iter().position(|e| e.is_rest),
        );
        let mut pairs = Vec::new();
        match (s_rest, t_rest) {
            (None, None) => {
                if source.len() != target.len() {
                    return None;
                }
                pairs.extend(source.iter().zip(target).map(|(s, t)| (s.ty, t.ty)));
            }
            (None, Some(t)) => {
                let (prefix, rest_suffix) = target.split_at(t);
                let (rest, suffix) = rest_suffix.split_first()?;
                if source.len() < prefix.len() + suffix.len() {
                    return None;
                }
                pairs.extend(
                    source[..prefix.len()]
                        .iter()
                        .zip(prefix)
                        .map(|(s, t)| (s.ty, t.ty)),
                );
                let start = source.len() - suffix.len();
                pairs.extend(
                    source[start..]
                        .iter()
                        .zip(suffix)
                        .map(|(s, t)| (s.ty, t.ty)),
                );
                let rest_ty = self.world.arena.array_element(rest.ty).unwrap_or(rest.ty);
                pairs.extend(source[prefix.len()..start].iter().map(|s| (s.ty, rest_ty)));
            }
            (Some(_), None) => return None,
            (Some(s), Some(t)) => {
                let (sp, sr) = source.split_at(s);
                let (tp, tr) = target.split_at(t);
                let (s_rest, s_suffix) = sr.split_first()?;
                let (t_rest, t_suffix) = tr.split_first()?;
                if sp.len() != tp.len() || s_suffix.len() != t_suffix.len() {
                    return None;
                }
                pairs.extend(sp.iter().zip(tp).map(|(s, t)| (s.ty, t.ty)));
                pairs.extend(s_suffix.iter().zip(t_suffix).map(|(s, t)| (s.ty, t.ty)));
                let s_el = self
                    .world
                    .arena
                    .array_element(s_rest.ty)
                    .unwrap_or(s_rest.ty);
                let t_el = self
                    .world
                    .arena
                    .array_element(t_rest.ty)
                    .unwrap_or(t_rest.ty);
                pairs.push((s_el, t_el));
            }
        }
        Some(pairs)
    }
    fn tuple_assignable(
        &mut self,
        source: &[TupleElementType],
        source_ro: bool,
        target: &[TupleElementType],
        target_ro: bool,
        s_side: u8,
        t_side: u8,
    ) -> bool {
        if source_ro && !target_ro {
            return false;
        }
        let Some(pairs) = self.tuple_pairs(source, target) else {
            return false;
        };
        if !pairs
            .iter()
            .all(|(s, t)| self.sided(*s, s_side, *t, t_side))
        {
            return false;
        }
        if target_ro {
            return true;
        }
        // Mutable tuples are invariant.
        self.tuple_pairs(target, source)
            .is_some_and(|back| back.iter().all(|(t, s)| self.sided(*t, t_side, *s, s_side)))
    }
    fn tuple_to_nominal(
        &mut self,
        elements: &[TupleElementType],
        symbol: SymbolId,
        args: &[TypeId],
        s_side: u8,
        t_side: u8,
    ) -> bool {
        let wk = self.world.well_known();
        if !(wk.is_readonly_array(symbol) && args.len() == 1) {
            return false;
        }
        let element = args[0];
        elements.iter().all(|item| {
            let ty = if item.is_rest {
                self.world.arena.array_element(item.ty).unwrap_or(item.ty)
            } else {
                item.ty
            };
            self.sided(ty, s_side, element, t_side)
        })
    }
    fn callable_assignable(
        &mut self,
        source: &CallableType,
        s_side: u8,
        target: &CallableType,
        t_side: u8,
    ) -> bool {
        if source.is_constructor != target.is_constructor {
            return false;
        }
        if !async_callable_compatible(&self.world.arena, source, target) {
            return false;
        }
        let Some((source_frame, target_frame)) = self.generic_callable_frames(source, target)
        else {
            return false;
        };
        self.with_frame(s_side, source_frame, |this| {
            this.with_frame(t_side, target_frame, |this| {
                let (s_throws, s_injects, s_vars) = this.resolve_callable_row_side(s_side, source);
                let (t_throws, t_injects, t_vars) = this.resolve_callable_row_side(t_side, target);
                let throws_ok = s_throws.iter().all(|source_throw| {
                    t_throws.iter().any(|target_throw| {
                        this.sided(*source_throw, s_side, *target_throw, t_side)
                    })
                });
                let row_vars_ok = s_vars.iter().all(|var| t_vars.contains(var));
                this.generic_requirements_hold(source, s_side, target, t_side)
                    && throws_ok
                    && row_vars_ok
                    && (this.allow_extra_capabilities
                        || this.capabilities_cover(&s_injects, s_side, &t_injects, t_side))
                    // Parameter-level effect forwarding is part of the
                    // callable's accepted parameter contract. A target that
                    // forwards a callback slot must also be able to forward it
                    // through the source, otherwise a call that is valid for
                    // the target may reject or mishandle the callback when the
                    // source replaces it.
                    && target
                        .throws_params
                        .iter()
                        .all(|index| source.throws_params.contains(index))
                    && target
                        .inject_params
                        .iter()
                        .all(|index| source.inject_params.contains(index))
                    && this.callable_body_assignable(source, s_side, target, t_side)
            })
        })
    }

    /// Resolves one effect row on `side` through the active nominal
    /// substitution frames. Row variables bound to concrete rows contribute
    /// those rows' error types, capability keys, and remaining open variables.
    fn resolve_row_side(
        &self,
        side: u8,
        row: &crate::ty::arena::EffectRow,
    ) -> (Vec<TypeId>, Vec<CapabilityKey>, HashSet<SymbolId>) {
        let mut throws = vec![row.throws];
        let mut injects = row.injects.clone();
        let mut vars = HashSet::new();
        for var in &row.row_vars {
            let mapped = self.frames[side as usize]
                .iter()
                .rev()
                .find_map(|frame| frame.get(var).copied());
            match mapped {
                None => {
                    vars.insert(*var);
                }
                Some(ty) => match self.world.arena.get(self.resolve(side, ty)) {
                    Type::EffectRow(concrete) => {
                        throws.push(concrete.throws);
                        injects.extend(concrete.injects.iter().cloned());
                        vars.extend(concrete.row_vars.iter().copied());
                    }
                    Type::TypeParam { symbol, .. } => {
                        vars.insert(*symbol);
                    }
                    _ => {}
                },
            }
        }
        (throws, injects, vars)
    }

    /// Resolves effect-row variables on one side through the active nominal
    /// substitution frames. A row variable bound to a concrete row contributes
    /// that row's remaining open variables.
    fn resolved_row_vars(&self, side: u8, vars: &[SymbolId]) -> HashSet<SymbolId> {
        let mut resolved = HashSet::new();
        for var in vars {
            let mapped = self.frames[side as usize]
                .iter()
                .rev()
                .find_map(|frame| frame.get(var).copied());
            match mapped {
                None => {
                    resolved.insert(*var);
                }
                Some(ty) => match self.world.arena.get(self.resolve(side, ty)) {
                    Type::EffectRow(row) => resolved.extend(row.row_vars.iter().copied()),
                    Type::TypeParam { symbol, .. } => {
                        resolved.insert(*symbol);
                    }
                    _ => {}
                },
            }
        }
        resolved
    }

    /// Whether every open row variable required by `source` is provided by
    /// `target` after resolving nominal substitution frames on both sides.
    /// Expands one callable's row variables through the active nominal frames
    /// into concrete error types, capability keys, and remaining open vars.
    fn resolve_callable_row_side(
        &self,
        side: u8,
        callable: &CallableType,
    ) -> (Vec<TypeId>, Vec<CapabilityKey>, HashSet<SymbolId>) {
        let mut throws = vec![callable.throws];
        let mut injects = callable.injects.clone();
        let mut vars = HashSet::new();
        for var in &callable.with_row_vars {
            let mapped = self.frames[side as usize]
                .iter()
                .rev()
                .find_map(|frame| frame.get(var).copied());
            match mapped {
                None => {
                    vars.insert(*var);
                }
                Some(ty) => match self.world.arena.get(self.resolve(side, ty)) {
                    Type::EffectRow(concrete) => {
                        throws.push(concrete.throws);
                        injects.extend(concrete.injects.iter().cloned());
                        vars.extend(concrete.row_vars.iter().copied());
                    }
                    Type::TypeParam { symbol, .. } => {
                        vars.insert(*symbol);
                    }
                    _ => {}
                },
            }
        }
        (throws, injects, vars)
    }

    #[allow(dead_code)]
    fn row_vars_satisfied(
        &self,
        source: &CallableType,
        s_side: u8,
        target: &CallableType,
        t_side: u8,
    ) -> bool {
        let source_vars = self.resolved_row_vars(s_side, &source.with_row_vars);
        let target_vars = self.resolved_row_vars(t_side, &target.with_row_vars);
        source_vars.iter().all(|var| target_vars.contains(var))
    }

    /// Whether every capability/effect key required by `source` is covered by
    /// some key in `target`. A whole-effect key (`operation: None`) covers all
    /// operations of that effect; an operation key only covers itself. Key
    /// types are compared with side-aware assignability so generic arguments
    /// and effect inheritance are respected.
    fn capabilities_cover(
        &mut self,
        source: &[CapabilityKey],
        s_side: u8,
        target: &[CapabilityKey],
        t_side: u8,
    ) -> bool {
        source.iter().all(|source_key| {
            target.iter().any(|target_key| {
                target_key.tag == source_key.tag
                    && (target_key.operation.is_none()
                        || target_key.operation == source_key.operation)
                    && self.sided(source_key.ty, s_side, target_key.ty, t_side)
            })
        })
    }

    fn callable_body_assignable(
        &mut self,
        source: &CallableType,
        s_side: u8,
        target: &CallableType,
        t_side: u8,
    ) -> bool {
        let source_slots = param_slots(self.world, &source.params);
        let target_slots = param_slots(self.world, &target.params);
        let mut index = 0usize;
        for slot in &target_slots {
            if slot.rest {
                let Some(source_slot) = source_slots[index..].iter().find(|s| s.rest) else {
                    return false;
                };
                if !self.sided(slot.ty, t_side, source_slot.ty, s_side) {
                    return false;
                }
                continue;
            }
            let Some(source_slot) = source_slots.get(index) else {
                // A source callable may declare fewer parameters than the
                // target expects and simply ignore the extra arguments.
                continue;
            };
            if source_slot.rest {
                if !self.sided(slot.ty, t_side, source_slot.ty, s_side) {
                    return false;
                }
                continue;
            }
            if (!source_slot.optional && slot.optional)
                || !self.sided(slot.ty, t_side, source_slot.ty, s_side)
            {
                return false;
            }
            index += 1;
        }
        while index < source_slots.len() {
            if !source_slots[index].optional && !source_slots[index].rest {
                return false;
            }
            index += 1;
        }
        self.sided(source.return_type, s_side, target.return_type, t_side)
    }

    fn type_param_identity(&self, symbol: SymbolId) -> TypeId {
        self.world
            .arena
            .find(&Type::TypeParam {
                symbol,
                name: String::new(),
            })
            .unwrap_or(TypeId::UNKNOWN)
    }

    fn generic_fallback(&self, symbol: SymbolId, frame: &HashMap<SymbolId, TypeId>) -> TypeId {
        self.world
            .type_param_info(symbol)
            .and_then(|info| info.default)
            .map(|default| {
                // Defaults may mention earlier parameters from this same
                // callable. Resolve them through the partial frame now that
                // every default is represented by an existing interned type.
                self.world.arena.substitute_lookup(default, frame)
            })
            .unwrap_or(TypeId::UNKNOWN)
    }

    /// Builds the alpha-renaming frames that compare two callable signatures.
    ///
    /// Matching generic lists share one bound parameter identity; a generic
    /// source assigned to a concrete target is existentially instantiated by
    /// matching its parameter and return shapes against the target. A concrete
    /// source can never implement a generic target contract.
    fn generic_callable_frames(
        &self,
        source: &CallableType,
        target: &CallableType,
    ) -> Option<(HashMap<SymbolId, TypeId>, HashMap<SymbolId, TypeId>)> {
        let source_params = &source.type_params;
        let target_params = &target.type_params;
        let mut source_frame = HashMap::new();
        let mut target_frame = HashMap::new();
        if !target_params.is_empty() {
            if source_params.len() < target_params.len() {
                return None;
            }
            for (source_param, target_param) in source_params.iter().zip(target_params) {
                let canonical = self.type_param_identity(*target_param);
                target_frame.insert(*target_param, canonical);
                source_frame.insert(*source_param, canonical);
            }
            for source_param in &source_params[target_params.len()..] {
                let fallback = self.generic_fallback(*source_param, &source_frame);
                source_frame.insert(*source_param, fallback);
            }
        } else if !source_params.is_empty() {
            let variables: HashSet<_> = source_params.iter().copied().collect();
            let mut inferred = HashMap::new();
            let source_slots = param_slots(self.world, &source.params);
            let target_slots = param_slots(self.world, &target.params);
            for (source_slot, target_slot) in source_slots.iter().zip(&target_slots) {
                if !self.infer_generic_type(
                    source_slot.ty,
                    target_slot.ty,
                    &variables,
                    &mut inferred,
                ) {
                    return None;
                }
            }
            if !self.infer_generic_type(
                source.return_type,
                target.return_type,
                &variables,
                &mut inferred,
            ) {
                return None;
            }
            for source_param in source_params {
                let fallback = self.generic_fallback(*source_param, &source_frame);
                source_frame.insert(
                    *source_param,
                    inferred.get(source_param).copied().unwrap_or(fallback),
                );
            }
        }
        Some((source_frame, target_frame))
    }

    fn infer_generic_type(
        &self,
        source: TypeId,
        target: TypeId,
        variables: &HashSet<SymbolId>,
        inferred: &mut HashMap<SymbolId, TypeId>,
    ) -> bool {
        // Callable inference runs while nominal frames for the containing
        // source/target types are active. Resolve those frames before
        // capturing an instantiation; otherwise a target such as `T` from
        // `BoxCtor<Int>` would be recorded as the unresolved interface
        // parameter rather than `Int`.
        let source = self.resolve(0, source);
        let target = self.resolve(1, target);
        match (self.world.arena.get(source), self.world.arena.get(target)) {
            (Type::TypeParam { symbol, .. }, _) if variables.contains(symbol) => {
                if let Some(previous) = inferred.get(symbol) {
                    is_equivalent(&self.world.arena, *previous, target)
                } else {
                    inferred.insert(*symbol, target);
                    true
                }
            }
            (
                Type::Nominal {
                    symbol: source_symbol,
                    args: source_args,
                },
                Type::Nominal {
                    symbol: target_symbol,
                    args: target_args,
                },
            ) if source_symbol == target_symbol && source_args.len() == target_args.len() => {
                source_args.iter().zip(target_args).all(|(source, target)| {
                    self.infer_generic_type(*source, *target, variables, inferred)
                })
            }
            (
                Type::Tuple {
                    elements: source_elements,
                    ..
                },
                Type::Tuple {
                    elements: target_elements,
                    ..
                },
            ) if source_elements.len() == target_elements.len() => source_elements
                .iter()
                .zip(target_elements)
                .all(|(source, target)| {
                    self.infer_generic_type(source.ty, target.ty, variables, inferred)
                }),
            (Type::Callable(source), Type::Callable(target)) => {
                source.params.len() == target.params.len()
                    && source
                        .params
                        .iter()
                        .zip(&target.params)
                        .all(|(source, target)| {
                            self.infer_generic_type(source.ty, target.ty, variables, inferred)
                        })
                    && self.infer_generic_type(
                        source.return_type,
                        target.return_type,
                        variables,
                        inferred,
                    )
            }
            _ => true,
        }
    }

    fn generic_requirements_hold(
        &mut self,
        source: &CallableType,
        s_side: u8,
        target: &CallableType,
        t_side: u8,
    ) -> bool {
        for (source_param, target_param) in source.type_params.iter().zip(&target.type_params) {
            let source_info = self.world.type_param_info(*source_param);
            let target_info = self.world.type_param_info(*target_param);
            let source_constraint = source_info.and_then(|info| info.constraint);
            let target_constraint = target_info.and_then(|info| info.constraint);
            match (target_constraint, source_constraint) {
                (_, None) => {}
                (None, Some(_)) => return false,
                (Some(target_constraint), Some(source_constraint)) => {
                    if !self.sided(target_constraint, t_side, source_constraint, s_side) {
                        return false;
                    }
                }
            }
            if let (Some(source_default), Some(target_default)) = (
                source_info.and_then(|info| info.default),
                target_info.and_then(|info| info.default),
            ) {
                if !self.sided(source_default, s_side, target_default, t_side)
                    || !self.sided(target_default, t_side, source_default, s_side)
                {
                    return false;
                }
            }
        }
        // Extra source parameters are not named by the target contract. They
        // must be supplied by a default (or were inferred above), and that
        // instantiation must satisfy the source parameter's bound.
        for source_param in source.type_params.iter().skip(target.type_params.len()) {
            let Some(constraint) = self
                .world
                .type_param_info(*source_param)
                .and_then(|info| info.constraint)
            else {
                continue;
            };
            let instantiated = self.resolve(s_side, self.type_param_identity(*source_param));
            if instantiated == TypeId::UNKNOWN
                || !self.sided(instantiated, s_side, constraint, s_side)
            {
                return false;
            }
        }
        true
    }
    fn signatures_assignable(
        &mut self,
        source: &[CallableType],
        s_side: u8,
        target: &[CallableType],
        t_side: u8,
    ) -> bool {
        target.iter().all(|target_sig| {
            source
                .iter()
                .any(|source_sig| self.callable_assignable(source_sig, s_side, target_sig, t_side))
        })
    }
    fn nominal_signatures(&self, symbol: SymbolId, constructor: bool) -> Vec<CallableType> {
        let sigs = if constructor {
            self.world.registry.construct_signatures(symbol)
        } else {
            self.world.registry.call_signatures(symbol)
        };
        sigs.map(<[_]>::to_vec).unwrap_or_default()
    }
    /// Constructor signatures that can actually produce a new instance from
    /// outside the class. Abstract classes and non-public slots are excluded,
    /// just as they are when selecting `new` targets. Class generics are
    /// implicit parameters of every constructor value, so include them in the
    /// signature used for alpha-renamed structural comparison.
    fn constructor_contract_signatures(&self, class_symbol: SymbolId) -> Option<Vec<CallableType>> {
        let info = self.world.registry.class(class_symbol)?;
        if info.is_abstract {
            return None;
        }
        let class_params: Vec<_> = info.type_params.iter().map(|param| param.symbol).collect();
        let mut signatures = Vec::new();
        for (index, signature) in info.constructors.iter().enumerate() {
            let access = info
                .constructor_access
                .get(index)
                .copied()
                .unwrap_or(AccessModifier::Public);
            if access != AccessModifier::Public {
                continue;
            }
            let mut signature = signature.clone();
            let mut type_params = class_params.clone();
            for parameter in &signature.type_params {
                if !type_params.contains(parameter) {
                    type_params.push(*parameter);
                }
            }
            signature.type_params = type_params;
            signatures.push(signature);
        }
        (!signatures.is_empty()).then_some(signatures)
    }

    fn class_static_members_satisfy(
        &mut self,
        class_symbol: SymbolId,
        target_symbol: SymbolId,
        s_side: u8,
        t_side: u8,
    ) -> bool {
        let Some(target) = self.world.registry.interface(target_symbol).cloned() else {
            return true;
        };
        for (name, expected) in target.members {
            let mut seen = HashSet::from([class_symbol]);
            match self.class_static_member_satisfies(
                class_symbol,
                &name,
                &expected,
                s_side,
                t_side,
                &mut seen,
            ) {
                Some(true) => {}
                Some(false) => return false,
                None if expected.is_optional => {}
                None => return false,
            }
        }
        true
    }

    fn class_static_member_satisfies(
        &mut self,
        class_symbol: SymbolId,
        name: &str,
        expected: &crate::ty::MemberSig,
        s_side: u8,
        t_side: u8,
        seen: &mut HashSet<SymbolId>,
    ) -> Option<bool> {
        let class = self.world.registry.class(class_symbol)?.clone();
        if let Some(source) = class
            .members
            .get(name)
            .filter(|source| source.is_static)
            .cloned()
        {
            return Some(self.member_satisfies_contract(&source, expected, s_side, t_side));
        }
        let base = self.resolve(s_side, class.base_class?);
        let Type::Nominal {
            symbol: base_symbol,
            args: base_args,
        } = self.world.arena.get(base).clone()
        else {
            return None;
        };
        if !seen.insert(base_symbol) {
            return None;
        }
        let frame = nominal_frame(self.world, base_symbol, &base_args);
        self.with_frame(s_side, frame, |c| {
            c.class_static_member_satisfies(base_symbol, name, expected, s_side, t_side, seen)
        })
    }

    fn interface_static_members_satisfy(
        &mut self,
        source_symbol: SymbolId,
        target_symbol: SymbolId,
        s_side: u8,
        t_side: u8,
    ) -> bool {
        let Some(target) = self.world.registry.interface(target_symbol).cloned() else {
            return false;
        };
        for (name, expected) in target.members {
            let Some(source) = self
                .world
                .registry
                .interface(source_symbol)
                .and_then(|info| info.members.get(&name))
                .filter(|source| source.is_static)
                .cloned()
            else {
                if expected.is_optional {
                    continue;
                }
                return false;
            };
            if !self.member_satisfies_contract(&source, &expected, s_side, t_side) {
                return false;
            }
        }
        true
    }

    fn member_satisfies_contract(
        &mut self,
        source: &crate::ty::MemberSig,
        expected: &crate::ty::MemberSig,
        s_side: u8,
        t_side: u8,
    ) -> bool {
        if source.is_optional && !expected.is_optional {
            return false;
        }
        if !expected.overloads.is_empty() {
            let mut source_sigs = Vec::new();
            for method in &source.overloads {
                if !method.is_static
                    || method.is_abstract
                    || method.access != AccessModifier::Public
                {
                    continue;
                }
                let Type::Callable(callable) = self.world.arena.get(method.ty) else {
                    continue;
                };
                source_sigs.push(callable.clone());
            }
            if source_sigs.is_empty() {
                return false;
            }
            let mut target_sigs = Vec::new();
            for method in &expected.overloads {
                let Type::Callable(callable) = self.world.arena.get(method.ty) else {
                    return false;
                };
                target_sigs.push(callable.clone());
            }
            return !target_sigs.is_empty()
                && self.signatures_assignable(&source_sigs, s_side, &target_sigs, t_side);
        }
        if let Some(target_read) = expected.read_ty {
            let Some(source_read) = source.read_ty.filter(|_| {
                !source.read_is_abstract && source.read_access == AccessModifier::Public
            }) else {
                return false;
            };
            if !self.sided(source_read, s_side, target_read, t_side) {
                return false;
            }
        }
        if let Some(target_write) = expected.write_ty {
            let Some(source_write) = source.write_ty.filter(|_| {
                !source.write_is_abstract && source.write_access == AccessModifier::Public
            }) else {
                return false;
            };
            if !self.sided(target_write, t_side, source_write, s_side) {
                return false;
            }
        }
        true
    }

    fn nominal_assignable(
        &mut self,
        source: TypeId,
        source_symbol: SymbolId,
        source_args: &[TypeId],
        s_side: u8,
        target: TypeId,
        t_side: u8,
    ) -> bool {
        let target = self.resolve(t_side, target);
        let world = self.world;
        let Type::Nominal {
            symbol: target_symbol,
            args: target_args,
        } = world.arena.get(target)
        else {
            return false;
        };
        let (target_symbol, target_args) = (*target_symbol, target_args.as_slice());
        for constructor in [false, true] {
            let target_sigs = self.nominal_signatures(target_symbol, constructor);
            let source_sigs = self.nominal_signatures(source_symbol, constructor);
            if target_sigs.is_empty() || source_sigs.is_empty() {
                continue;
            }
            let tf = nominal_frame(world, target_symbol, target_args);
            let ok = self.with_frame(
                s_side,
                nominal_frame(world, source_symbol, source_args),
                |c| {
                    c.with_frame(t_side, tf, |c| {
                        c.signatures_assignable(&source_sigs, s_side, &target_sigs, t_side)
                            && (!constructor
                                || c.interface_static_members_satisfy(
                                    source_symbol,
                                    target_symbol,
                                    s_side,
                                    t_side,
                                ))
                    })
                },
            );
            if ok {
                return true;
            }
        }
        if source_symbol == target_symbol {
            return self.variance_assignable(
                source_symbol,
                source_args,
                s_side,
                target_args,
                t_side,
            );
        }
        let supertypes = world.registry.supertypes(source_symbol);
        if supertypes.is_empty() {
            return false;
        }
        let frame = nominal_frame(world, source_symbol, source_args);
        let result = self.with_frame(s_side, frame, |c| {
            c.with_this_frame(s_side, source, |c| {
                supertypes
                    .iter()
                    .any(|s| c.sided(*s, s_side, target, t_side))
            })
        });
        result
    }
    fn variance_assignable(
        &mut self,
        symbol: SymbolId,
        source_args: &[TypeId],
        s_side: u8,
        target_args: &[TypeId],
        t_side: u8,
    ) -> bool {
        if source_args.len() != target_args.len() {
            return false;
        }
        let wk = self.world.well_known();
        let covariant = wk.is_readonly_array(symbol)
            || wk.is_readonly_map(symbol)
            || wk.is_readonly_set(symbol)
            || wk.is_promise(symbol);
        source_args.iter().zip(target_args).all(|(s, t)| {
            self.sided(*s, s_side, *t, t_side) && (covariant || self.sided(*t, t_side, *s, s_side))
        })
    }
    fn callable_to_nominal(
        &mut self,
        callable: &CallableType,
        s_side: u8,
        symbol: SymbolId,
        args: &[TypeId],
        t_side: u8,
    ) -> bool {
        let target = self.nominal_signatures(symbol, callable.is_constructor);
        if target.is_empty() {
            return false;
        }
        let frame = nominal_frame(self.world, symbol, args);
        let source = std::slice::from_ref(callable);
        self.with_frame(t_side, frame, |c| {
            c.signatures_assignable(source, s_side, &target, t_side)
        })
    }
    fn nominal_to_callable(
        &mut self,
        symbol: SymbolId,
        args: &[TypeId],
        s_side: u8,
        callable: &CallableType,
        t_side: u8,
    ) -> bool {
        let source = self.nominal_signatures(symbol, callable.is_constructor);
        if source.is_empty() {
            return false;
        }
        let frame = nominal_frame(self.world, symbol, args);
        let target = std::slice::from_ref(callable);
        self.with_frame(s_side, frame, |c| {
            c.signatures_assignable(&source, s_side, target, t_side)
        })
    }
}
fn nominal_frame(
    world: &TypeWorld,
    symbol: SymbolId,
    args: &[TypeId],
) -> HashMap<SymbolId, TypeId> {
    world
        .registry
        .type_params(symbol)
        .unwrap_or(&[])
        .iter()
        .zip(args)
        .map(|(p, arg)| (p.symbol, *arg))
        .collect()
}
