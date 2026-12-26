//! Type queries, conditional types, indexed access, and signature utilities.

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, Span};
use tsp_syntax::ast::{QualifiedName, TypeNode, TypeQuery};

use super::{TypeEnv, TypeLowerer};
use crate::ty::arena::{
    CallableParam, CallableType, LiteralTypeValue, TupleElementType, Type, TypeId,
};
use crate::{ScopeId, SymbolId, SymbolKind};

use super::qualified;
use super::substitution::{substitute, substitute_callable};

impl<'a> TypeLowerer<'a> {
    pub(super) fn lower_type_query(
        &mut self,
        query: &TypeQuery,
        node: &TypeNode,
        env: &TypeEnv,
    ) -> TypeId {
        let name = match query {
            TypeQuery::Import(source) => return self.lower_import_type_query(source, node.span),
            TypeQuery::QualifiedName(name) => name,
        };
        let symbol = self
            .world
            .module_for_source(node.span.source)
            .and_then(|module| self.analysis.value_refs.get(&(module, node.id)).copied())
            .or_else(|| self.resolve_value_query(name, env.scope));
        let Some(symbol) = symbol else {
            return self.fail(
                "E2103",
                format!("cannot find value `{}`", qualified(name)),
                node.span,
            );
        };
        let symbol = self.analysis.canonical_namespace(symbol);
        match self.analysis.symbols.symbol(symbol).kind {
            SymbolKind::Class => self.world.arena.intern(Type::ConstructorOf(symbol)),
            SymbolKind::Namespace | SymbolKind::Enum => {
                self.world.arena.intern(Type::Namespace(symbol))
            }
            _ => self.fail(
                "E2103",
                format!("`typeof` cannot be applied to `{}`", qualified(name)),
                node.span,
            ),
        }
    }

    /// Lowers `typeof import("./target")` to the target module's namespace
    /// type. The module is already loaded by the module graph because
    /// import-type queries participate in dependency discovery.
    pub(super) fn lower_import_type_query(&mut self, raw_source: &str, span: Span) -> TypeId {
        let specifier = crate::module_graph::specifier_text(raw_source);
        let Some(from) = self.world.module_for_source(span.source) else {
            return self.fail(
                "E2103",
                format!("cannot resolve module `{specifier}`"),
                span,
            );
        };
        let Some(target) = self.analysis.modules.resolve_specifier(from, raw_source) else {
            return self.fail(
                "E2103",
                format!("cannot resolve module `{specifier}`"),
                span,
            );
        };
        let Some(namespace) = self.analysis.module_namespace(target) else {
            return self.fail(
                "E2103",
                format!("module `{specifier}` has no namespace type"),
                span,
            );
        };
        self.world.arena.intern(Type::Namespace(namespace))
    }

    fn resolve_value_query(&self, name: &QualifiedName, scope: ScopeId) -> Option<SymbolId> {
        let symbols = &self.analysis.symbols;
        let mut parts = name.parts.iter();
        let first = parts.next()?;
        let mut symbol = symbols
            .lookup_value(scope, &first.name)
            .or_else(|| symbols.lookup_type(scope, &first.name))?;
        let mut seen = HashSet::from([symbol]);
        for part in parts {
            symbol = symbols.lookup_member_in_namespace(symbol, &part.name)?;
            if !seen.insert(symbol) {
                return None;
            }
        }
        Some(self.analysis.canonical_namespace(symbol))
    }
    pub(super) fn lower_conditional(
        &mut self,
        check: &TypeNode,
        extends: &TypeNode,
        true_type: &TypeNode,
        false_type: &TypeNode,
        env: &TypeEnv,
    ) -> TypeId {
        let check_ty = self.lower(check, env);
        if check_ty == TypeId::ERROR || check_ty == TypeId::NEVER {
            return check_ty;
        }
        if self.pending_return.is_some() {
            return TypeId::ERROR;
        }
        let (members, distributed) = match self.world.arena.get(check_ty).clone() {
            Type::Union(m) => (m, true),
            _ => (vec![check_ty], false),
        };
        let mut results = Vec::with_capacity(members.len());
        for member in members {
            let branch_env = if distributed {
                self.narrow_env(check, env, member)
            } else {
                env.clone()
            };
            let (pattern, infers) = self.lower_pattern(extends, &branch_env);
            let mut bindings = HashMap::new();
            let matched = self.match_type(member, pattern, &infers, &mut bindings);
            if self.pending_return.is_some() {
                return TypeId::ERROR;
            }
            if matched {
                let mut true_env = branch_env;
                for info in &infers {
                    true_env.locals.insert(
                        info.name.clone(),
                        bindings
                            .get(&info.symbol)
                            .copied()
                            .unwrap_or(TypeId::UNKNOWN),
                    );
                }
                results.push(self.lower(true_type, &true_env));
            } else {
                results.push(self.lower(false_type, &branch_env));
            }
            if distributed && self.pending_return.is_some() {
                return TypeId::ERROR;
            }
        }
        self.world.arena.union(&results)
    }
    pub(super) fn lower_indexed_access(
        &mut self,
        object: &TypeNode,
        index: &TypeNode,
        span: Span,
        env: &TypeEnv,
    ) -> TypeId {
        let (object_ty, index_ty) = (self.lower(object, env), self.lower(index, env));
        if object_ty == TypeId::ERROR || index_ty == TypeId::ERROR || self.pending_return.is_some()
        {
            return TypeId::ERROR;
        }
        if let Some(ty) = self.index_type(object_ty, index_ty) {
            return ty;
        }
        let (o, i) = (
            self.world.arena.display(object_ty, &self.analysis.symbols),
            self.world.arena.display(index_ty, &self.analysis.symbols),
        );
        self.fail("E2105", format!("cannot index type `{o}` with `{i}`"), span)
    }
    fn index_type(&mut self, object: TypeId, index: TypeId) -> Option<TypeId> {
        if object == TypeId::ERROR || index == TypeId::ERROR {
            return Some(TypeId::ERROR);
        }
        if index == TypeId::NEVER {
            return Some(TypeId::NEVER);
        }
        if let Type::Union(ms) = self.world.arena.get(index).clone() {
            let mut out = Vec::with_capacity(ms.len());
            for m in ms {
                out.push(self.index_type(object, m)?);
            }
            return Some(self.world.arena.union(&out));
        }
        match self.world.arena.get(object).clone() {
            Type::Union(ms) => {
                let mut out = Vec::with_capacity(ms.len());
                for m in ms {
                    out.push(self.index_type(m, index)?);
                }
                Some(self.world.arena.union(&out))
            }
            Type::Intersection(ms) => {
                let out: Vec<_> = ms
                    .into_iter()
                    .filter_map(|m| self.index_single(m, index))
                    .collect();
                (!out.is_empty()).then(|| self.world.arena.intersection(&out))
            }
            _ => self.index_single(object, index),
        }
    }
    fn index_single(&mut self, object: TypeId, index: TypeId) -> Option<TypeId> {
        match self.world.arena.get(object).clone() {
            Type::Error => Some(TypeId::ERROR),
            Type::Never => Some(TypeId::NEVER),
            Type::Tuple { elements, .. } => self.index_tuple(&elements, index),
            Type::Nominal { symbol, args } => {
                let wk = self.world.well_known();
                if args.len() == 1
                    && (wk.is_array(symbol) || wk.is_readonly_array(symbol))
                    && self.is_int_index(index)
                {
                    return Some(args[0]);
                }
                self.index_member(symbol, &args, index)
            }
            Type::Intersection(ms) => {
                let out: Vec<_> = ms
                    .into_iter()
                    .filter_map(|m| self.index_single(m, index))
                    .collect();
                (!out.is_empty()).then(|| self.world.arena.intersection(&out))
            }
            _ => None,
        }
    }
    fn index_tuple(&mut self, elements: &[TupleElementType], index: TypeId) -> Option<TypeId> {
        if let Type::Literal(LiteralTypeValue::Int(value)) = self.world.arena.get(index).clone() {
            return self.index_tuple_literal(elements, value);
        }
        if !self.is_int_index(index) {
            return None;
        }
        if elements.is_empty() {
            return Some(TypeId::NEVER);
        }
        let parts: Vec<_> = elements
            .iter()
            .map(|e| {
                if e.is_rest {
                    self.rest_element(e.ty)
                } else {
                    e.ty
                }
            })
            .collect();
        Some(self.world.arena.union(&parts))
    }
    fn index_tuple_literal(&mut self, elements: &[TupleElementType], value: i64) -> Option<TypeId> {
        let rest = elements.iter().position(|e| e.is_rest);
        if value < 0 {
            if let Some(position) = rest {
                let fixed: Vec<_> = elements.iter().filter(|e| !e.is_rest).collect();
                let offset = value.unsigned_abs() as usize;
                let mut parts = vec![self.rest_element(elements[position].ty)];
                if offset <= fixed.len() {
                    parts.push(fixed[fixed.len() - offset].ty);
                }
                return Some(self.world.arena.union(&parts));
            }
            let position = elements.len() as i64 + value;
            return (position >= 0)
                .then(|| elements.get(position as usize).map(|e| e.ty))
                .flatten();
        }
        let index = value as usize;
        if let Some(position) = rest {
            if index < position {
                return elements.get(index).map(|e| e.ty);
            }
            return elements.get(position).map(|e| self.rest_element(e.ty));
        }
        elements.get(index).map(|e| e.ty)
    }
    fn index_member(&mut self, symbol: SymbolId, args: &[TypeId], index: TypeId) -> Option<TypeId> {
        match self.world.arena.get(index).clone() {
            Type::Literal(LiteralTypeValue::String(name)) => {
                self.member_type_of(symbol, args, &name, &mut HashSet::new())
            }
            Type::Union(members) => {
                let mut out = Vec::with_capacity(members.len());
                for member in members {
                    let Type::Literal(LiteralTypeValue::String(name)) =
                        self.world.arena.get(member).clone()
                    else {
                        return None;
                    };
                    out.push(self.member_type_of(symbol, args, &name, &mut HashSet::new())?);
                }
                Some(self.world.arena.union(&out))
            }
            _ => None,
        }
    }
    fn member_type_of(
        &mut self,
        symbol: SymbolId,
        args: &[TypeId],
        name: &str,
        visited: &mut HashSet<(SymbolId, Vec<TypeId>)>,
    ) -> Option<TypeId> {
        if !visited.insert((symbol, args.to_vec())) {
            return None;
        }
        let subst = self.nominal_subst(symbol, args);
        if let Some(s) = self
            .world
            .registry
            .member(symbol, name)
            .cloned()
            .filter(|s| !s.is_static)
        {
            return Some(substitute(&mut self.world.arena, s.ty, &subst));
        }
        for supertype in self.world.registry.supertypes(symbol) {
            let mut stack = vec![substitute(&mut self.world.arena, supertype, &subst)];
            while let Some(ty) = stack.pop() {
                match self.world.arena.get(ty).clone() {
                    Type::Nominal { symbol, args } => {
                        if let Some(found) = self.member_type_of(symbol, &args, name, visited) {
                            return Some(found);
                        }
                    }
                    Type::Intersection(members) => stack.extend(members),
                    _ => {}
                }
            }
        }
        None
    }
    fn is_int_index(&self, ty: TypeId) -> bool {
        match self.world.arena.get(ty) {
            Type::Literal(LiteralTypeValue::Int(_)) => true,
            Type::Nominal { symbol, args } if args.is_empty() => {
                let wk = self.world.well_known();
                wk.is_int(*symbol) || wk.int_range(*symbol).is_some()
            }
            _ => false,
        }
    }

    pub(crate) fn tuple_from_params(&mut self, params: &[CallableParam]) -> TypeId {
        let mut elements = Vec::with_capacity(params.len());
        for param in params {
            if param.is_rest {
                if let Type::Tuple {
                    elements: inner, ..
                } = self.world.arena.get(param.ty).clone()
                {
                    elements.extend(inner);
                } else {
                    elements.push(TupleElementType {
                        label: None,
                        ty: param.ty,
                        is_rest: true,
                    });
                }
            } else {
                let ty = if param.is_optional {
                    self.world.arena.optional(param.ty)
                } else {
                    param.ty
                };
                elements.push(TupleElementType {
                    label: None,
                    ty,
                    is_rest: false,
                });
            }
        }
        self.world.arena.intern(Type::Tuple {
            is_readonly: false,
            elements,
        })
    }
    /// Call or construct signatures provided by `ty`.
    pub(crate) fn signatures_of(&mut self, ty: TypeId, constructor: bool) -> Vec<CallableType> {
        match self.world.arena.get(ty).clone() {
            Type::Callable(c) if c.is_constructor == constructor => vec![c],
            Type::ConstructorOf(symbol) if constructor => {
                self.world.registry.constructors(symbol).to_vec()
            }
            Type::Nominal { symbol, args } => {
                let sigs = if constructor {
                    self.world.registry.construct_signatures(symbol)
                } else {
                    self.world.registry.call_signatures(symbol)
                }
                .map(<[_]>::to_vec);
                sigs.map(|sigs| {
                    let subst = self.nominal_subst(symbol, &args);
                    sigs.iter()
                        .map(|s| substitute_callable(&mut self.world.arena, s, &subst))
                        .collect()
                })
                .unwrap_or_default()
            }
            Type::Intersection(members) => members
                .into_iter()
                .flat_map(|m| self.signatures_of(m, constructor))
                .collect(),
            _ => Vec::new(),
        }
    }
    pub(crate) fn nominal_subst(
        &self,
        symbol: SymbolId,
        args: &[TypeId],
    ) -> HashMap<SymbolId, TypeId> {
        let Some(params) = self.world.registry.type_params(symbol) else {
            return HashMap::new();
        };
        params
            .iter()
            .zip(args)
            .map(|(param, arg)| (param.symbol, *arg))
            .collect()
    }
    pub(crate) fn error(&mut self, code: &'static str, message: impl Into<String>, span: Span) {
        self.world.diagnostics.push(
            Diagnostic::error(message)
                .with_code(code)
                .with_primary(span, "here"),
        );
    }
    /// Records an error diagnostic and returns [`TypeId::ERROR`].
    pub(crate) fn fail(
        &mut self,
        code: &'static str,
        message: impl Into<String>,
        span: Span,
    ) -> TypeId {
        self.error(code, message, span);
        TypeId::ERROR
    }
}
