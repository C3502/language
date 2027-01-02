//! Flow-sensitive type narrowing.
//!
//! Narrowings are overlays on local bindings: the declared type stays on the
//! binding (so writes are still checked against the declared type), while reads
//! consult the current overlay.  Facts are intentionally conservative: an
//! unsupported expression produces no facts rather than a potentially unsound
//! assumption.

use std::collections::HashMap;

mod loop_effects;

use tsp_syntax::ast::{
    BinaryOp, Expr, ExprKind, Literal, LiteralKind, Pattern, PatternKind, UnaryOp,
};
use tsp_syntax::ast::{BlockStmt, Statement, StmtKind};

use super::TypeChecker;
use crate::symbol::SymbolId;
use crate::ty::arena::{LiteralTypeValue, Type, TypeId};
use crate::ty::lower::{parse_float, parse_int, unescape_string};

pub(crate) type Facts = HashMap<SymbolId, TypeId>;

impl<'a> TypeChecker<'a> {
    /// Computes the facts that hold after a condition evaluates to true and
    /// after it evaluates to false.
    pub(crate) fn condition_facts(
        &mut self,
        expr: &Expr,
    ) -> (HashMap<SymbolId, TypeId>, HashMap<SymbolId, TypeId>) {
        match &expr.kind {
            ExprKind::Paren(inner) => self.condition_facts(inner),
            ExprKind::Unary {
                op: UnaryOp::Not,
                operand,
            } => {
                let (then_facts, else_facts) = self.condition_facts(operand);
                (else_facts, then_facts)
            }
            ExprKind::InstanceOf {
                expr: value,
                ty: target,
            } => {
                let Some(symbol) = self.narrowable_symbol(value) else {
                    return (HashMap::new(), HashMap::new());
                };
                let Some(declared) = self.local_type(symbol) else {
                    return (HashMap::new(), HashMap::new());
                };
                let target = self.lower_type(target);
                if matches!(target, TypeId::ERROR | TypeId::UNKNOWN) {
                    return (HashMap::new(), HashMap::new());
                }
                let (then_ty, else_ty) = self.partition_type(declared, target, true);
                let mut then_facts = HashMap::new();
                let mut else_facts = HashMap::new();
                if then_ty != TypeId::NEVER {
                    then_facts.insert(symbol, then_ty);
                }
                if else_ty != TypeId::NEVER {
                    else_facts.insert(symbol, else_ty);
                }
                (then_facts, else_facts)
            }
            ExprKind::Binary {
                op:
                    op @ (BinaryOp::Equal
                    | BinaryOp::NotEqual
                    | BinaryOp::StrictEqual
                    | BinaryOp::StrictNotEqual),
                left,
                right,
            } => {
                let Some((symbol, literal)) = self.nullish_operand(left, right) else {
                    return (HashMap::new(), HashMap::new());
                };
                let Some(declared) = self.local_type(symbol) else {
                    return (HashMap::new(), HashMap::new());
                };
                let null_ty = match literal {
                    LiteralKind::Null => TypeId::NULL,
                    LiteralKind::Undefined => TypeId::UNDEFINED,
                    _ => return (HashMap::new(), HashMap::new()),
                };
                let (without, only) = self.partition_nullish(declared, null_ty);
                let equal = matches!(op, BinaryOp::Equal | BinaryOp::StrictEqual);
                let mut then_facts = HashMap::new();
                let mut else_facts = HashMap::new();
                if equal {
                    if only != TypeId::NEVER {
                        then_facts.insert(symbol, only);
                    }
                    if without != TypeId::NEVER {
                        else_facts.insert(symbol, without);
                    }
                } else {
                    if without != TypeId::NEVER {
                        then_facts.insert(symbol, without);
                    }
                    if only != TypeId::NEVER {
                        else_facts.insert(symbol, only);
                    }
                }
                (then_facts, else_facts)
            }
            _ => (HashMap::new(), HashMap::new()),
        }
    }

    pub(crate) fn merge_guaranteed(
        &mut self,
        first: &HashMap<SymbolId, TypeId>,
        second: &HashMap<SymbolId, TypeId>,
    ) -> HashMap<SymbolId, TypeId> {
        let mut result = first.clone();
        for (symbol, right) in second {
            let ty = match result.get(symbol).copied() {
                None => *right,
                Some(left) if self.is_assignable(left, *right) => left,
                Some(left) if self.is_assignable(*right, left) => *right,
                Some(left) => self.arena_mut().intersection(&[left, *right]),
            };
            if ty == TypeId::NEVER {
                result.remove(symbol);
            } else {
                result.insert(*symbol, ty);
            }
        }
        result
    }

    pub(crate) fn merge_alternatives(
        &mut self,
        first: &HashMap<SymbolId, TypeId>,
        second: &HashMap<SymbolId, TypeId>,
    ) -> HashMap<SymbolId, TypeId> {
        let mut result = HashMap::new();
        for (symbol, left) in first {
            let Some(right) = second.get(symbol) else {
                continue;
            };
            result.insert(*symbol, self.arena_mut().union(&[*left, *right]));
        }
        result
    }

    fn partition_type(
        &mut self,
        ty: TypeId,
        target: TypeId,
        keep_assignable: bool,
    ) -> (TypeId, TypeId) {
        if ty == target {
            return if keep_assignable {
                (ty, TypeId::NEVER)
            } else {
                (TypeId::NEVER, ty)
            };
        }
        match self.arena().get(ty).clone() {
            Type::Union(members) => {
                let mut matching = Vec::new();
                let mut rest = Vec::new();
                for member in members {
                    if self.is_assignable(member, target) {
                        // `instanceof` on a checked value preserves the member
                        // type, and in the negative branch removes it.
                        matching.push(member);
                    } else if self.instanceof_may_match(member, target) {
                        matching.push(target);
                        rest.push(member);
                    } else {
                        rest.push(member);
                    }
                }
                let matching = self.arena_mut().union(&matching);
                let rest = self.arena_mut().union(&rest);
                (matching, rest)
            }
            _ if self.is_assignable(ty, target) => (ty, TypeId::NEVER),
            _ if self.instanceof_may_match(ty, target) => (target, ty),
            _ => (TypeId::NEVER, ty),
        }
    }

    fn instanceof_may_match(&self, source: TypeId, target: TypeId) -> bool {
        // Subclass / interface implementations are handled by assignability in
        // both directions.  For unrelated values, `instanceof` cannot succeed.
        self.is_assignable(target, source)
    }

    fn partition_nullish(&mut self, ty: TypeId, literal: TypeId) -> (TypeId, TypeId) {
        match self.arena().get(ty).clone() {
            Type::Union(members) => {
                let mut kept = Vec::new();
                let mut matched = Vec::new();
                for member in members {
                    if member == literal
                        || self.is_assignable(literal, member)
                        || self.is_assignable(member, literal)
                    {
                        matched.push(member);
                    } else {
                        kept.push(member);
                    }
                }
                let without = self.arena_mut().union(&kept);
                let only = self.arena_mut().union(&matched);
                (without, only)
            }
            _ if ty == literal => (TypeId::NEVER, ty),
            _ => (ty, TypeId::NEVER),
        }
    }

    fn nullish_operand<'e>(
        &self,
        left: &'e Expr,
        right: &'e Expr,
    ) -> Option<(SymbolId, LiteralKind)> {
        if let Some(symbol) = self.narrowable_symbol(left) {
            if let ExprKind::Literal(Literal {
                kind: kind @ (LiteralKind::Null | LiteralKind::Undefined),
                ..
            }) = &right.kind
            {
                return Some((symbol, kind.clone()));
            }
        }
        if let Some(symbol) = self.narrowable_symbol(right) {
            if let ExprKind::Literal(Literal {
                kind: kind @ (LiteralKind::Null | LiteralKind::Undefined),
                ..
            }) = &left.kind
            {
                return Some((symbol, kind.clone()));
            }
        }
        None
    }

    pub(crate) fn narrowable_symbol(&self, expr: &Expr) -> Option<SymbolId> {
        match &expr.kind {
            ExprKind::Paren(inner) => self.narrowable_symbol(inner),
            ExprKind::Ident(ident) => self
                .resolve_ident_symbol(expr.id, ident)
                .filter(|symbol| self.local_by_symbol(*symbol).is_some()),
            _ => None,
        }
    }

    fn local_type(&self, symbol: SymbolId) -> Option<TypeId> {
        self.local_by_symbol(symbol).map(|binding| {
            self.narrowed_types
                .get(&symbol)
                .copied()
                .unwrap_or(binding.ty)
        })
    }

    /// Applies a match pattern's narrowing facts to the scrutinee.
    pub(crate) fn pattern_facts(
        &mut self,
        pattern: &Pattern,
        scrutinee_ty: TypeId,
    ) -> Option<TypeId> {
        match &pattern.kind {
            PatternKind::Or(alternatives) => {
                let mut types = Vec::new();
                for alternative in alternatives {
                    types.push(self.pattern_facts(alternative, scrutinee_ty)?);
                }
                Some(self.arena_mut().union(&types))
            }
            PatternKind::Type { ty, .. } => Some(self.lower_type(ty)),
            PatternKind::Ident { .. } | PatternKind::Wildcard => Some(scrutinee_ty),
            PatternKind::Literal(literal) => Some(match literal.kind {
                LiteralKind::Null => TypeId::NULL,
                LiteralKind::Undefined => TypeId::UNDEFINED,
                LiteralKind::Int(_) => self.int_type(),
                LiteralKind::Float(_) => self.float_type(),
                LiteralKind::String(_) => self.string_type(),
                LiteralKind::Boolean(_) => self.boolean_type(),
                LiteralKind::RegExp { .. } => scrutinee_ty,
            }),
            PatternKind::Enum { path, .. } => path
                .parts
                .first()
                .and_then(|part| {
                    self.analysis
                        .symbols
                        .lookup_type(self.module_scope, &part.name)
                })
                .map(|symbol| self.instance_nominal(symbol, Vec::new()))
                .or(Some(scrutinee_ty)),
            PatternKind::Array { .. } => Some(scrutinee_ty),
            PatternKind::FloatConstant(_) => Some(scrutinee_ty),
        }
    }

    /// Remove only union members covered in their entirety by unguarded
    /// patterns. A literal matches one value, not its widened primitive type.
    pub(crate) fn subtract_patterns(&mut self, remaining: TypeId, patterns: &[&Pattern]) -> TypeId {
        if remaining == TypeId::NEVER {
            return remaining;
        }
        let members = match self.arena().get(remaining) {
            Type::Union(members) => members.clone(),
            _ => vec![remaining],
        };
        let flat: Vec<_> = patterns
            .iter()
            .flat_map(|pattern| pattern_alternatives(pattern))
            .collect();
        let mut kept = Vec::new();
        for ty in members {
            if flat
                .iter()
                .any(|pattern| self.pattern_covers_type(pattern, ty))
            {
                continue;
            }
            if let Type::Nominal { symbol, .. } = self.arena().get(ty) {
                if self.well_known().is_boolean(*symbol) {
                    let mut remaining_bools = [false, true].into_iter().filter(|value| {
                        !flat.iter().any(|pattern| matches!(&pattern.kind,
                            PatternKind::Literal(Literal { kind: LiteralKind::Boolean(matched), .. }) if matched == value))
                    });
                    match (remaining_bools.next(), remaining_bools.next()) {
                        (None, _) => continue,
                        (Some(value), None) => {
                            kept.push(
                                self.arena_mut()
                                    .intern(Type::Literal(LiteralTypeValue::Bool(value))),
                            );
                            continue;
                        }
                        _ => {}
                    }
                } else if let Some(info) = self.world.registry.enumeration(*symbol) {
                    if info.is_tagged
                        && !info.variants.is_empty()
                        && info.variants.iter().all(|variant| {
                            flat.iter().any(|pattern| {
                                let PatternKind::Enum { args, .. } = &pattern.kind else {
                                    return false;
                                };
                                self.analysis.value_refs.get(&(self.module, pattern.id))
                                    == Some(&variant.symbol)
                                    && args.as_ref().map_or(variant.payload.is_empty(), |args| {
                                        args.len() == variant.payload.len()
                                            && args.iter().all(|arg| {
                                                pattern_alternatives(arg).iter().any(|p| {
                                                    matches!(
                                                        p.kind,
                                                        PatternKind::Wildcard
                                                            | PatternKind::Ident { .. }
                                                    )
                                                })
                                            })
                                    })
                            })
                        })
                    {
                        continue;
                    }
                }
            }
            kept.push(ty);
        }
        self.arena_mut().union(&kept)
    }

    fn pattern_covers_type(&mut self, pattern: &Pattern, ty: TypeId) -> bool {
        match &pattern.kind {
            PatternKind::Wildcard | PatternKind::Ident { .. } => true,
            PatternKind::Type { ty: target, .. } => {
                let target = self.lower_type(target);
                !matches!(target, TypeId::ERROR | TypeId::UNKNOWN) && self.is_assignable(ty, target)
            }
            PatternKind::Literal(literal) => match (&literal.kind, self.arena().get(ty)) {
                (LiteralKind::Null, Type::Null) | (LiteralKind::Undefined, Type::Undefined) => true,
                (LiteralKind::Boolean(x), Type::Literal(LiteralTypeValue::Bool(y))) => x == y,
                (LiteralKind::String(x), Type::Literal(LiteralTypeValue::String(y))) => {
                    unescape_string(x) == *y
                }
                (LiteralKind::Int(x), Type::Literal(LiteralTypeValue::Int(y))) => {
                    parse_int(false, x) == Some(*y)
                }
                (LiteralKind::Float(x), Type::Literal(value @ LiteralTypeValue::FloatBits(_))) => {
                    parse_float(false, x).is_some_and(|x| LiteralTypeValue::float(x) == *value)
                }
                _ => false,
            },
            _ => false,
        }
    }
}

fn pattern_alternatives(pattern: &Pattern) -> Vec<&Pattern> {
    match &pattern.kind {
        PatternKind::Or(patterns) => patterns.iter().flat_map(pattern_alternatives).collect(),
        _ => vec![pattern],
    }
}

/// Returns whether a statement always leaves normal flow.
pub(crate) fn terminates(statement: &Statement) -> bool {
    match &statement.kind {
        StmtKind::Return(_) | StmtKind::Throw(_) | StmtKind::Break(_) | StmtKind::Continue(_) => {
            true
        }
        StmtKind::Block(block) => block_terminates(block),
        StmtKind::If(if_stmt) => {
            terminates(&if_stmt.then_branch)
                && if_stmt
                    .else_branch
                    .as_ref()
                    .is_some_and(|branch| terminates(branch))
        }
        StmtKind::Expr {
            expr,
            has_semicolon,
        } if !*has_semicolon => {
            matches!(expr.kind, ExprKind::Call { .. })
                && matches!(&expr.kind, ExprKind::Call { callee, .. }
                    if matches!(&callee.kind, ExprKind::Ident(ident) if ident.name == "throw"))
        }
        _ => false,
    }
}

pub(crate) fn block_terminates(block: &BlockStmt) -> bool {
    block.statements.iter().any(terminates)
}
