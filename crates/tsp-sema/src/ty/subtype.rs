//! Structural equivalence and assignability over interned types.
//!
//! [`is_equivalent`] compares normalized types structurally, ignoring tuple
//! labels and parameter names. [`is_assignable`] implements assignability:
//! strict numeric separation, literal widening, union/intersection rules,
//! nominal inheritance and declared variance, tuple rules, and structural
//! callable/constructor compatibility.

use std::collections::{HashMap, HashSet};

use crate::ty::arena::{
    CallableParam, CallableType, LiteralTypeValue, TupleElementType, Type, TypeArena, TypeId,
};
use crate::ty::TypeWorld;
use crate::SymbolId;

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
                && l.is_async == r.is_async
                && l.type_params == r.type_params
                && l.params.len() == r.params.len()
                && l.params.iter().zip(&r.params).all(|(l, r)| {
                    l.is_optional == r.is_optional
                        && l.is_rest == r.is_rest
                        && equivalent(arena, l.ty, r.ty, next)
                })
                && equivalent(arena, l.return_type, r.return_type, next)
        }
        (Type::Namespace(l), Type::Namespace(r))
        | (Type::ConstructorOf(l), Type::ConstructorOf(r)) => l == r,
        _ => false,
    }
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
    visiting: HashSet<(TypeId, TypeId, u8, u8)>,
    depth: u32,
}

impl<'a> Checker<'a> {
    fn new(world: &'a TypeWorld) -> Self {
        Self {
            world,
            frames: [Vec::new(), Vec::new()],
            visiting: HashSet::new(),
            depth: 0,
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
    fn sided(&mut self, source: TypeId, s_side: u8, target: TypeId, t_side: u8) -> bool {
        let source = self.resolve(s_side, source);
        let target = self.resolve(t_side, target);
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
            (Type::Callable(c), Type::Nominal { symbol, args }) => {
                self.callable_to_nominal(c, s_side, *symbol, args, t_side)
            }
            (Type::Nominal { symbol, args }, Type::Callable(c)) => {
                self.nominal_to_callable(*symbol, args, s_side, c, t_side)
            }
            (Type::Nominal { symbol, args }, Type::Nominal { .. }) => {
                self.nominal_assignable(*symbol, args, s_side, target, t_side)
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
                let source = world.registry.constructors(*symbol);
                let target = self.nominal_signatures(*target_symbol, true);
                if target.is_empty() {
                    return false;
                }
                let frame = nominal_frame(world, *target_symbol, args);
                self.with_frame(t_side, frame, |c| {
                    c.signatures_assignable(source, 0, &target, t_side)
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
            (Type::This, Type::Nominal { .. }) | (Type::Nominal { .. }, Type::This) => true,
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
        if source.is_async != target.is_async {
            return false;
        }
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
    fn nominal_assignable(
        &mut self,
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
        self.with_frame(s_side, frame, |c| {
            supertypes
                .iter()
                .any(|s| c.sided(*s, s_side, target, t_side))
        })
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
