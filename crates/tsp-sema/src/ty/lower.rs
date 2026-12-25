//! Lowers AST `TypeNode`s into interned [`TypeId`]s.
//!
//! References resolve through read-only [`NameAnalysis`]; aliases, type blocks,
//! and generic defaults expand with cycle and depth guards. Indexed access,
//! conditional types, `infer`, and `typeof` lower into the arena.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, Span};
use tsp_syntax::ast::{
    ClassDeclaration, Declaration, EnumDeclaration, Ident, InterfaceDeclaration, KeywordType,
    LiteralType, ModuleItem, NamespaceItem, NodeId, QualifiedName, Statement, StmtKind,
    TupleElement, TypeAliasStmt, TypeDeclaration, TypeKind, TypeMatchPattern, TypeNode,
    TypeParameter, TypeQuery, TypeReference,
};

use crate::ty::arena::{
    CallableParam, CallableType, LiteralTypeValue, TupleElementType, Type, TypeArena, TypeId,
};
use crate::ty::{PendingBound, TypeWorld};
use crate::{ModuleId, NameAnalysis, ScopeId, SymbolId, SymbolKind};

/// Maximum recursion depth for lowering, alias expansion, and substitution.
pub(crate) const MAX_DEPTH: u32 = 64;
#[derive(Copy, Clone, Debug)]
pub(crate) enum DeclRef<'a> {
    Class(&'a ClassDeclaration),
    Interface(&'a InterfaceDeclaration),
    Enum(&'a EnumDeclaration),
    Alias(&'a TypeAliasStmt),
    Block(&'a TypeDeclaration),
}

/// One `infer` binder discovered inside a type pattern.
#[derive(Clone, Debug)]
pub(crate) struct InferInfo {
    pub(crate) symbol: SymbolId,
    pub(crate) name: String,
    pub(crate) constraint: Option<TypeId>,
}

/// Lexical context for lowering: scope, generic substitution, and local names.
#[derive(Clone, Debug)]
pub struct TypeEnv {
    pub scope: ScopeId,
    pub subst: HashMap<SymbolId, TypeId>,
    pub locals: HashMap<String, TypeId>,
}
impl TypeEnv {
    pub fn new(scope: ScopeId) -> Self {
        Self {
            scope,
            subst: HashMap::new(),
            locals: HashMap::new(),
        }
    }
}

/// Stateful lowerer borrowing a read-only analysis and mutable type world.
pub struct TypeLowerer<'a> {
    pub(crate) analysis: &'a NameAnalysis,
    pub(crate) world: &'a mut TypeWorld,
    /// Declaration index built only when alias or type-block expansion needs it.
    pub(crate) decls: OnceCell<HashMap<(ModuleId, NodeId), DeclRef<'a>>>,
    pub(crate) active: Vec<(SymbolId, Vec<TypeId>)>,
    pub(crate) depth: u32,
    pub(crate) pending_return: Option<TypeId>,
}
impl<'a> TypeLowerer<'a> {
    pub fn new(analysis: &'a NameAnalysis, world: &'a mut TypeWorld) -> Self {
        Self {
            analysis,
            world,
            decls: OnceCell::new(),
            active: Vec::new(),
            depth: 0,
            pending_return: None,
        }
    }
    pub(crate) fn decl_ref(&self, symbol: SymbolId) -> Option<DeclRef<'a>> {
        let info = self.analysis.symbols.symbol(symbol);
        let decls = self.decls.get_or_init(|| {
            let mut decls = HashMap::new();
            for module in self.analysis.modules.iter() {
                for item in &module.ast.items {
                    if let ModuleItem::Statement(statement) = item {
                        index_statement(statement, module.id, &mut decls);
                    }
                }
            }
            decls
        });
        decls.get(&(info.module, info.decl_node?)).copied()
    }
    pub(crate) fn type_scope_for_params(
        &self,
        params: &[TypeParameter],
        fallback: ScopeId,
    ) -> ScopeId {
        params
            .iter()
            .filter(|p| !p.name.name.is_empty())
            .find_map(|p| {
                let s = self.world.span_symbols.get(&p.name.span)?;
                self.world.type_param_scopes.get(s).copied()
            })
            .unwrap_or(fallback)
    }
    /// Instantiates type blocks whose parameters all have defaults so their declaration bounds run.
    pub(crate) fn lower_type_blocks(&mut self) {
        let blocks: Vec<_> = self
            .analysis
            .symbols
            .iter_symbols()
            .filter(|s| s.kind == SymbolKind::TypeBlock)
            .map(|s| (s.id, s.decl_span))
            .collect();
        for (symbol, span) in blocks {
            if matches!(self.decl_ref(symbol), Some(DeclRef::Block(d)) if d.type_params.iter().all(|p| p.default.is_some()))
            {
                self.instantiate_block(symbol, &[], span);
            }
        }
    }
    /// Lowers one type node in `env`.
    pub fn lower(&mut self, ty: &TypeNode, env: &TypeEnv) -> TypeId {
        if self.pending_return.is_some() {
            return TypeId::ERROR;
        }
        if self.depth >= MAX_DEPTH {
            return self.fail(
                "E2104",
                format!("type nesting exceeds the recursion limit of {MAX_DEPTH}"),
                ty.span,
            );
        }
        self.depth += 1;
        let result = self.lower_inner(ty, env);
        self.depth -= 1;
        result
    }
    /// Lowers a class `extends` reference that has no enclosing [`TypeNode`].
    pub(crate) fn lower_type_reference(
        &mut self,
        reference: &TypeReference,
        env: &TypeEnv,
    ) -> TypeId {
        self.lower_reference_inner(reference, None, env)
    }
    fn lower_inner(&mut self, ty: &TypeNode, env: &TypeEnv) -> TypeId {
        match &ty.kind {
            TypeKind::Keyword(k) => match k {
                KeywordType::Unknown => TypeId::UNKNOWN,
                KeywordType::Never => TypeId::NEVER,
                KeywordType::Void => TypeId::VOID,
                KeywordType::This => TypeId::THIS,
            },
            TypeKind::Literal(l) => self.lower_literal(l),
            TypeKind::Paren(inner) => self.lower(inner, env),
            TypeKind::Union(items) => {
                let m: Vec<_> = items.iter().map(|i| self.lower(i, env)).collect();
                self.world.arena.union(&m)
            }
            TypeKind::Intersection(items) => {
                let m: Vec<_> = items.iter().map(|i| self.lower(i, env)).collect();
                self.world.arena.intersection(&m)
            }
            TypeKind::Readonly(inner) => self.lower_readonly(inner, env),
            TypeKind::Array(el) => {
                let e = self.lower(el, env);
                self.world.arena.array(e, false)
            }
            TypeKind::Tuple(els) => self.lower_tuple(els, false, env),
            TypeKind::Reference(r) => self.lower_reference_inner(r, Some(ty), env),
            TypeKind::IndexedAccess { object, index } => {
                self.lower_indexed_access(object, index, ty.span, env)
            }
            TypeKind::Conditional {
                check,
                extends,
                true_type,
                false_type,
            } => self.lower_conditional(check, extends, true_type, false_type, env),
            TypeKind::TypeQuery(q) => self.lower_type_query(q, ty, env),
            TypeKind::Infer { name, .. } => self.lower_infer(name, ty, env),
            TypeKind::Match(m) => self.compute_type_match(m, env),
        }
    }
    fn lower_readonly(&mut self, inner: &TypeNode, env: &TypeEnv) -> TypeId {
        if let TypeKind::Array(el) = &inner.kind {
            let e = self.lower(el, env);
            return self.world.arena.array(e, true);
        }
        if let TypeKind::Tuple(els) = &inner.kind {
            return self.lower_tuple(els, true, env);
        }
        let lowered = self.lower(inner, env);
        match self.world.arena.get(lowered).clone() {
            Type::Tuple {
                is_readonly: false,
                elements,
            } => self.world.arena.intern(Type::Tuple {
                is_readonly: true,
                elements,
            }),
            Type::Nominal { symbol, args }
                if self.world.well_known().is_array(symbol) && args.len() == 1 =>
            {
                self.world.arena.array(args[0], true)
            }
            _ => lowered,
        }
    }
    fn lower_tuple(
        &mut self,
        elements: &[TupleElement],
        is_readonly: bool,
        env: &TypeEnv,
    ) -> TypeId {
        let elements = elements
            .iter()
            .map(|e| TupleElementType {
                label: e
                    .label
                    .as_ref()
                    .filter(|l| !l.name.is_empty())
                    .map(|l| l.name.clone()),
                ty: self.lower(&e.ty, env),
                is_rest: e.is_rest,
            })
            .collect();
        self.world.arena.intern(Type::Tuple {
            is_readonly,
            elements,
        })
    }
    fn lower_literal(&mut self, literal: &LiteralType) -> TypeId {
        match literal {
            LiteralType::Int {
                negative,
                raw,
                span,
            } => match parse_int(*negative, raw) {
                Some(v) => self
                    .world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::Int(v))),
                None => self.fail(
                    "E2103",
                    format!("invalid numeric literal type `{raw}`"),
                    *span,
                ),
            },
            LiteralType::Float {
                negative,
                raw,
                span,
            } => match parse_float(*negative, raw) {
                Some(v) => self
                    .world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::float(v))),
                None => self.fail(
                    "E2103",
                    format!("invalid numeric literal type `{raw}`"),
                    *span,
                ),
            },
            LiteralType::String { raw, .. } => {
                self.world
                    .arena
                    .intern(Type::Literal(LiteralTypeValue::String(unescape_string(
                        raw,
                    ))))
            }
            LiteralType::Boolean { value, .. } => self
                .world
                .arena
                .intern(Type::Literal(LiteralTypeValue::Bool(*value))),
            LiteralType::Null(_) => TypeId::NULL,
            LiteralType::Undefined(_) => TypeId::UNDEFINED,
        }
    }
    fn lower_infer(&mut self, name: &Ident, node: &TypeNode, env: &TypeEnv) -> TypeId {
        if let Some(&ty) = env.locals.get(&name.name) {
            return ty;
        }
        let symbol = self
            .world
            .span_symbols
            .get(&name.span)
            .copied()
            .or_else(|| {
                self.world
                    .module_for_source(node.span.source)
                    .and_then(|module| self.analysis.type_refs.get(&(module, node.id)).copied())
            });
        let Some(symbol) = symbol else {
            return self.fail(
                "E2103",
                format!("cannot resolve `infer {}`", name.name),
                node.span,
            );
        };
        env.subst.get(&symbol).copied().unwrap_or_else(|| {
            self.world.arena.intern(Type::TypeParam {
                symbol,
                name: name.name.clone(),
            })
        })
    }
    fn lower_reference_inner(
        &mut self,
        reference: &TypeReference,
        node: Option<&TypeNode>,
        env: &TypeEnv,
    ) -> TypeId {
        if reference.name.parts.len() == 1 {
            let name = &reference.name.parts[0].name;
            if let Some(&ty) = env.locals.get(name) {
                return if reference.type_args.is_empty() {
                    ty
                } else {
                    self.fail(
                        "E2102",
                        format!("local type alias `{name}` does not take type arguments"),
                        reference.span,
                    )
                };
            }
        }
        let symbol = node
            .and_then(|n| {
                self.world
                    .module_for_source(n.span.source)
                    .and_then(|module| self.analysis.type_refs.get(&(module, n.id)).copied())
            })
            .or_else(|| self.lookup_type_reference(reference, env.scope));
        let Some(symbol) = symbol else {
            return self.fail(
                "E2103",
                format!("cannot find type `{}`", qualified(&reference.name)),
                reference.span,
            );
        };
        if let Some(&bound) = env.subst.get(&symbol) {
            return bound;
        }
        let args: Vec<_> = reference
            .type_args
            .iter()
            .map(|arg| self.lower(arg, env))
            .collect();
        let display = qualified(&reference.name);
        match self.analysis.symbols.symbol(symbol).kind {
            SymbolKind::TypeParameter if args.is_empty() => {
                let name = self.analysis.symbols.symbol(symbol).name.clone();
                self.world.arena.intern(Type::TypeParam { symbol, name })
            }
            SymbolKind::TypeParameter => self.fail(
                "E2102",
                format!("type parameter `{display}` does not take type arguments"),
                reference.span,
            ),
            SymbolKind::Class | SymbolKind::Interface | SymbolKind::Enum => {
                self.nominal_with_args(symbol, &args, reference.span)
            }
            SymbolKind::EnumMember => match self.enum_of_member(symbol) {
                Some(s) => self.nominal_with_args(s, &args, reference.span),
                None => self.fail(
                    "E2103",
                    format!("cannot resolve enum member `{display}`"),
                    reference.span,
                ),
            },
            SymbolKind::TypeAlias if self.world.well_known().instance_type == Some(symbol) => {
                self.lower_constructor_utility(&args, reference.span, "InstanceType")
            }
            SymbolKind::TypeAlias
                if self.world.well_known().constructor_parameters == Some(symbol) =>
            {
                self.lower_constructor_utility(&args, reference.span, "ConstructorParameters")
            }
            SymbolKind::TypeAlias => self.expand_alias(symbol, &args, reference.span),
            SymbolKind::TypeBlock => self.instantiate_block(symbol, &args, reference.span),
            _ => self.fail(
                "E2103",
                format!("`{display}` cannot be used as a type"),
                reference.span,
            ),
        }
    }
    fn enum_of_member(&self, member: SymbolId) -> Option<SymbolId> {
        let symbols = &self.analysis.symbols;
        symbols.iter_symbols().find_map(|symbol| {
            if symbol.kind != SymbolKind::Enum {
                return None;
            }
            let scope = symbols.scope(symbol.namespace_scope?);
            (scope.value_bindings.values().any(|id| *id == member)
                || scope.type_bindings.values().any(|id| *id == member))
            .then_some(symbol.id)
        })
    }
    fn lookup_type_reference(&self, reference: &TypeReference, scope: ScopeId) -> Option<SymbolId> {
        let symbols = &self.analysis.symbols;
        let mut parts = reference.name.parts.iter();
        let mut symbol = symbols.lookup_type(scope, &parts.next()?.name)?;
        let mut seen = HashSet::from([symbol]);
        for part in parts {
            symbol = symbols.lookup_member_in_namespace(symbol, &part.name)?;
            if !seen.insert(symbol) {
                return None;
            }
        }
        Some(symbol)
    }
    fn nominal_with_args(&mut self, symbol: SymbolId, args: &[TypeId], span: Span) -> TypeId {
        let needs_fill = self
            .world
            .registry
            .type_params(symbol)
            .is_some_and(|ps| ps.iter().any(|p| p.has_default && p.default.is_none()))
            && !self.world.type_params_in_progress.contains(&symbol);
        if needs_fill {
            self.fill_nominal_type_params(symbol);
        }
        let params = self
            .world
            .registry
            .type_params(symbol)
            .map(<[_]>::to_vec)
            .unwrap_or_default();
        let name = self.analysis.symbols.symbol(symbol).name.clone();
        if args.len() > params.len() {
            return self.fail(
                "E2102",
                format!(
                    "type `{name}` expects at most {} type argument(s), found {}",
                    params.len(),
                    args.len()
                ),
                span,
            );
        }
        let mut resolved = args.to_vec();
        while resolved.len() < params.len() {
            let param = &params[resolved.len()];
            if let Some(default) = param.default {
                let subst = self.nominal_subst(symbol, &resolved);
                resolved.push(substitute(&mut self.world.arena, default, &subst));
            } else if param.has_default {
                resolved.push(TypeId::UNKNOWN);
            } else {
                return self.fail(
                    "E2102",
                    format!("type `{name}` is missing type argument `{}`", param.name),
                    span,
                );
            }
        }
        self.world.arena.nominal(symbol, resolved)
    }
    fn bind_type_params(
        &mut self,
        params: &[TypeParameter],
        args: &[TypeId],
        scope: ScopeId,
        owner: SymbolId,
        span: Span,
    ) -> Option<TypeEnv> {
        let mut env = TypeEnv::new(scope);
        let name = self.analysis.symbols.symbol(owner).name.clone();
        if args.len() > params.len() {
            self.error(
                "E2102",
                format!(
                    "type `{name}` expects at most {} type argument(s), found {}",
                    params.len(),
                    args.len()
                ),
                span,
            );
            return None;
        }
        for (index, param) in params.iter().enumerate() {
            if param.name.name.is_empty() {
                continue;
            }
            let Some(symbol) = self.world.span_symbols.get(&param.name.span).copied() else {
                continue;
            };
            let value = if let Some(arg) = args.get(index) {
                *arg
            } else if let Some(d) = &param.default {
                self.lower(d, &env)
            } else {
                self.error(
                    "E2102",
                    format!(
                        "type `{name}` is missing type argument `{}`",
                        param.name.name
                    ),
                    span,
                );
                return None;
            };
            env.subst.insert(symbol, value);
        }
        Some(env)
    }
    fn expand_alias(&mut self, symbol: SymbolId, args: &[TypeId], span: Span) -> TypeId {
        let key = (symbol, args.to_vec());
        if let Some(&cached) = self.world.alias_cache.get(&key) {
            return cached;
        }
        let name = self.analysis.symbols.symbol(symbol).name.clone();
        if self
            .active
            .iter()
            .any(|(id, active)| *id == symbol && active == args)
        {
            return self.fail(
                "E2104",
                format!("recursive type alias expansion involving `{name}`"),
                span,
            );
        }
        let Some(DeclRef::Alias(alias)) = self.decl_ref(symbol) else {
            return self.fail(
                "E2103",
                format!("cannot find declaration of type alias `{name}`"),
                span,
            );
        };
        let scope = self.type_scope_for_params(&alias.type_params, self.world.decl_scope(symbol));
        let Some(env) = self.bind_type_params(&alias.type_params, args, scope, symbol, span) else {
            return TypeId::ERROR;
        };
        self.active.push((symbol, args.to_vec()));
        let result = self.lower(&alias.ty, &env);
        self.active.pop();
        if result != TypeId::ERROR {
            self.world.alias_cache.insert(key, result);
        }
        result
    }
    fn instantiate_block(&mut self, symbol: SymbolId, args: &[TypeId], span: Span) -> TypeId {
        let key = (symbol, args.to_vec());
        if let Some(&cached) = self.world.block_cache.get(&key) {
            return cached;
        }
        let name = self.analysis.symbols.symbol(symbol).name.clone();
        if self
            .active
            .iter()
            .any(|(id, active)| *id == symbol && active == args)
        {
            return self.fail(
                "E2104",
                format!("recursive type computation involving `{name}`"),
                span,
            );
        }
        let Some(DeclRef::Block(declaration)) = self.decl_ref(symbol) else {
            return self.fail(
                "E2103",
                format!("cannot find declaration of type `{name}`"),
                span,
            );
        };
        let scope =
            self.type_scope_for_params(&declaration.type_params, self.world.decl_scope(symbol));
        let Some(env) = self.bind_type_params(&declaration.type_params, args, scope, symbol, span)
        else {
            return TypeId::ERROR;
        };
        self.active.push((symbol, args.to_vec()));
        let bound = declaration.ty.as_ref().map(|b| self.lower(b, &env));
        let result = self.execute_type_block(&declaration.block, &env);
        self.active.pop();
        if let Some(bound) = bound {
            if result != TypeId::ERROR {
                self.world.pending_bounds.push(PendingBound {
                    symbol,
                    result,
                    bound,
                    span,
                });
            }
        }
        if result != TypeId::ERROR {
            self.world.block_cache.insert(key, result);
        }
        result
    }
    fn lower_constructor_utility(&mut self, args: &[TypeId], span: Span, name: &str) -> TypeId {
        if args.len() != 1 {
            return self.fail(
                "E2102",
                format!("`{name}` expects 1 type argument, found {}", args.len()),
                span,
            );
        }
        if args[0] == TypeId::ERROR {
            return TypeId::ERROR;
        }
        if let Some(s) = self.signatures_of(args[0], true).first().cloned() {
            return if name == "ConstructorParameters" {
                self.tuple_from_params(&s.params)
            } else {
                s.return_type
            };
        }
        self.fail(
            "E2102",
            format!("`{name}` requires a constructor type"),
            span,
        )
    }
    fn lower_type_query(&mut self, query: &TypeQuery, node: &TypeNode, env: &TypeEnv) -> TypeId {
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
    fn lower_import_type_query(&mut self, raw_source: &str, span: Span) -> TypeId {
        let specifier = crate::module_graph::specifier_text(raw_source);
        let Some(from) = self.world.module_for_source(span.source) else {
            return self.fail(
                "E2103",
                format!("cannot resolve module `{specifier}`"),
                span,
            );
        };
        let Some(target) = self.analysis.modules.resolve_specifier(from, specifier) else {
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
    fn lower_conditional(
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
    fn lower_indexed_access(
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
    /// Narrows the union member variable referenced by a conditional `check`.
    pub(crate) fn narrow_env(&self, node: &TypeNode, env: &TypeEnv, member: TypeId) -> TypeEnv {
        let mut current = node;
        while let TypeKind::Paren(inner) = &current.kind {
            current = inner;
        }
        let TypeKind::Reference(reference) = &current.kind else {
            return env.clone();
        };
        if reference.name.parts.len() != 1 || !reference.type_args.is_empty() {
            return env.clone();
        }
        let name = &reference.name.parts[0].name;
        let mut narrowed = env.clone();
        if env.locals.contains_key(name) {
            narrowed.locals.insert(name.clone(), member);
            return narrowed;
        }
        let symbol = self
            .world
            .module_for_source(current.span.source)
            .and_then(|module| self.analysis.type_refs.get(&(module, current.id)).copied())
            .or_else(|| self.analysis.symbols.lookup_type(env.scope, name));
        if symbol.is_some_and(|s| env.subst.contains_key(&s)) {
            narrowed.locals.insert(name.clone(), member);
        }
        narrowed
    }
    /// Lowers a pattern, collecting unique `infer` binders and constraints.
    pub(crate) fn lower_pattern(
        &mut self,
        pattern: &TypeNode,
        env: &TypeEnv,
    ) -> (TypeId, Vec<InferInfo>) {
        let mut nodes = Vec::new();
        collect_infer_nodes(pattern, &mut nodes);
        let mut entries: Vec<(SymbolId, String, Vec<&TypeNode>)> = Vec::new();
        for node in nodes {
            let TypeKind::Infer { name, constraint } = &node.kind else {
                continue;
            };
            let symbol = self
                .world
                .span_symbols
                .get(&name.span)
                .copied()
                .or_else(|| {
                    self.world
                        .module_for_source(node.span.source)
                        .and_then(|module| self.analysis.type_refs.get(&(module, node.id)).copied())
                });
            let Some(symbol) = symbol else {
                continue;
            };
            let Some(entry) = entries.iter_mut().find(|(id, _, _)| *id == symbol) else {
                entries.push((
                    symbol,
                    name.name.clone(),
                    constraint.as_deref().into_iter().collect(),
                ));
                continue;
            };
            if let Some(constraint) = constraint.as_deref() {
                entry.2.push(constraint);
            }
        }
        let mut pattern_env = env.clone();
        for (symbol, name, _) in &entries {
            let placeholder = self.world.arena.intern(Type::TypeParam {
                symbol: *symbol,
                name: name.clone(),
            });
            pattern_env.locals.insert(name.clone(), placeholder);
        }
        let infers = entries
            .into_iter()
            .map(|(symbol, name, constraints)| {
                let constraint = constraints.into_iter().fold(None, |acc, node| {
                    let lowered = self.lower(node, &pattern_env);
                    Some(match acc {
                        Some(p) => self.world.arena.intersection(&[p, lowered]),
                        None => lowered,
                    })
                });
                InferInfo {
                    symbol,
                    name,
                    constraint,
                }
            })
            .collect();
        (self.lower(pattern, &pattern_env), infers)
    }
    /// Returns the element type of `Array<T>` / `ReadonlyArray<T>`, else `ty`.
    pub(crate) fn rest_element(&self, ty: TypeId) -> TypeId {
        self.world.arena.array_element(ty).unwrap_or(ty)
    }
    /// Builds the parameter tuple represented by `params`.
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
/// Substitutes type parameters recursively while preserving interning.
pub fn substitute(arena: &mut TypeArena, ty: TypeId, subst: &HashMap<SymbolId, TypeId>) -> TypeId {
    if subst.is_empty() {
        ty
    } else {
        substitute_inner(arena, ty, subst, 0)
    }
}
fn substitute_inner(
    arena: &mut TypeArena,
    ty: TypeId,
    subst: &HashMap<SymbolId, TypeId>,
    depth: u32,
) -> TypeId {
    if depth >= MAX_DEPTH {
        return TypeId::UNKNOWN;
    }
    match arena.get(ty).clone() {
        Type::TypeParam { symbol, .. } => subst.get(&symbol).copied().unwrap_or(ty),
        Type::Nominal { symbol, args } => {
            let m = args
                .iter()
                .map(|a| substitute_inner(arena, *a, subst, depth + 1))
                .collect();
            arena.nominal(symbol, m)
        }
        Type::Tuple {
            is_readonly,
            elements,
        } => {
            let el = elements
                .into_iter()
                .map(|e| TupleElementType {
                    ty: substitute_inner(arena, e.ty, subst, depth + 1),
                    ..e
                })
                .collect();
            arena.intern(Type::Tuple {
                is_readonly,
                elements: el,
            })
        }
        Type::Union(ms) => {
            let m: Vec<_> = ms
                .iter()
                .map(|x| substitute_inner(arena, *x, subst, depth + 1))
                .collect();
            arena.union(&m)
        }
        Type::Intersection(ms) => {
            let m: Vec<_> = ms
                .iter()
                .map(|x| substitute_inner(arena, *x, subst, depth + 1))
                .collect();
            arena.intersection(&m)
        }
        Type::Callable(c) => {
            let m = substitute_callable_inner(arena, &c, subst, depth + 1);
            arena.intern(Type::Callable(m))
        }
        _ => ty,
    }
}
pub(crate) fn substitute_callable(
    arena: &mut TypeArena,
    callable: &CallableType,
    subst: &HashMap<SymbolId, TypeId>,
) -> CallableType {
    substitute_callable_inner(arena, callable, subst, 0)
}
fn substitute_callable_inner(
    arena: &mut TypeArena,
    callable: &CallableType,
    subst: &HashMap<SymbolId, TypeId>,
    depth: u32,
) -> CallableType {
    let params = callable
        .params
        .iter()
        .map(|p| CallableParam {
            ty: substitute_inner(arena, p.ty, subst, depth),
            ..p.clone()
        })
        .collect();
    let return_type = substitute_inner(arena, callable.return_type, subst, depth);
    CallableType {
        params,
        return_type,
        ..callable.clone()
    }
}
fn index_statements<'a>(
    statements: &'a [Statement],
    module: ModuleId,
    out: &mut HashMap<(ModuleId, NodeId), DeclRef<'a>>,
) {
    for statement in statements {
        index_statement(statement, module, out);
    }
}
fn index_statement<'a>(
    statement: &'a Statement,
    module: ModuleId,
    out: &mut HashMap<(ModuleId, NodeId), DeclRef<'a>>,
) {
    match &statement.kind {
        StmtKind::TypeAlias(alias) => {
            out.insert((module, statement.id), DeclRef::Alias(alias));
        }
        StmtKind::Decl(d) => index_declaration(d, statement.id, module, out),
        StmtKind::Block(b) => index_statements(&b.statements, module, out),
        StmtKind::If(b) => {
            index_statement(&b.then_branch, module, out);
            if let Some(e) = &b.else_branch {
                index_statement(e, module, out);
            }
        }
        StmtKind::While(i) => index_statement(&i.body, module, out),
        StmtKind::DoWhile(i) => index_statement(&i.body, module, out),
        StmtKind::For(i) => index_statement(&i.body, module, out),
        StmtKind::ForIn(i) => index_statement(&i.body, module, out),
        StmtKind::ForOf(i) => index_statement(&i.body, module, out),
        StmtKind::Try(t) => {
            index_statements(&t.body.statements, module, out);
            for c in &t.catches {
                index_statements(&c.body.statements, module, out);
            }
            if let Some(f) = &t.finally {
                index_statements(&f.statements, module, out);
            }
        }
        _ => {}
    }
}
fn index_declaration<'a>(
    declaration: &'a Declaration,
    node: NodeId,
    module: ModuleId,
    out: &mut HashMap<(ModuleId, NodeId), DeclRef<'a>>,
) {
    match declaration {
        Declaration::Class(c) => {
            out.insert((module, node), DeclRef::Class(c));
        }
        Declaration::Interface(i) => {
            out.insert((module, node), DeclRef::Interface(i));
        }
        Declaration::Enum(e) => {
            out.insert((module, node), DeclRef::Enum(e));
        }
        Declaration::TypeBlock(b) => {
            out.insert((module, node), DeclRef::Block(b));
        }
        Declaration::Namespace(ns) => {
            for item in &ns.items {
                if let NamespaceItem::Statement(s) = item {
                    index_statement(s, module, out);
                }
            }
        }
        Declaration::Function(f) => {
            if let Some(b) = &f.body {
                index_statements(&b.statements, module, out);
            }
        }
        Declaration::Macro(m) => {
            if let Some(b) = &m.body {
                index_statements(&b.statements, module, out);
            }
        }
        Declaration::DeclareGlobal(g) => index_statements(&g.statements, module, out),
        Declaration::Annotation(_) => {}
    }
}
fn collect_infer_nodes<'a>(ty: &'a TypeNode, out: &mut Vec<&'a TypeNode>) {
    match &ty.kind {
        TypeKind::Infer { constraint, .. } => {
            out.push(ty);
            if let Some(c) = constraint {
                collect_infer_nodes(c, out);
            }
        }
        TypeKind::Conditional {
            check,
            extends,
            true_type,
            false_type,
        } => {
            for c in [
                check.as_ref(),
                extends.as_ref(),
                true_type.as_ref(),
                false_type.as_ref(),
            ] {
                collect_infer_nodes(c, out);
            }
        }
        TypeKind::Union(items) | TypeKind::Intersection(items) => {
            for i in items {
                collect_infer_nodes(i, out);
            }
        }
        TypeKind::Readonly(inner) | TypeKind::Array(inner) | TypeKind::Paren(inner) => {
            collect_infer_nodes(inner, out)
        }
        TypeKind::IndexedAccess { object, index } => {
            collect_infer_nodes(object, out);
            collect_infer_nodes(index, out);
        }
        TypeKind::Reference(r) => {
            for a in &r.type_args {
                collect_infer_nodes(a, out);
            }
        }
        TypeKind::Tuple(elements) => {
            for e in elements {
                collect_infer_nodes(&e.ty, out);
            }
        }
        TypeKind::Match(m) => {
            for arm in &m.arms {
                if let TypeMatchPattern::Type(p) = &arm.pattern {
                    collect_infer_nodes(p, out);
                }
            }
        }
        TypeKind::Literal(_) | TypeKind::Keyword(_) | TypeKind::TypeQuery(_) => {}
    }
}
fn qualified(name: &QualifiedName) -> String {
    name.parts
        .iter()
        .map(|part| part.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}
pub(crate) fn parse_int(negative: bool, raw: &str) -> Option<i64> {
    let cleaned: String = raw.chars().filter(|&c| c != '_').collect();
    let (negative, digits) = cleaned
        .strip_prefix('-')
        .map_or((negative, cleaned.as_str()), |rest| (true, rest));
    let digits = digits.to_ascii_lowercase();
    let (radix, digits) = if let Some(r) = digits.strip_prefix("0x") {
        (16, r)
    } else if let Some(r) = digits.strip_prefix("0b") {
        (2, r)
    } else if let Some(r) = digits.strip_prefix("0o") {
        (8, r)
    } else {
        (10, digits.as_str())
    };
    let magnitude = u128::from_str_radix(digits, radix).ok()?;
    if negative {
        if magnitude == i64::MAX as u128 + 1 {
            Some(i64::MIN)
        } else {
            (magnitude <= i64::MAX as u128).then(|| -(magnitude as i64))
        }
    } else {
        (magnitude <= i64::MAX as u128).then_some(magnitude as i64)
    }
}
pub(crate) fn parse_float(negative: bool, raw: &str) -> Option<f64> {
    let mut cleaned: String = raw.chars().filter(|&c| c != '_').collect();
    if negative && !cleaned.starts_with('-') {
        cleaned.insert(0, '-');
    }
    cleaned.parse().ok()
}
pub(crate) fn unescape_string(raw: &str) -> String {
    let inner = raw
        .strip_prefix('"')
        .and_then(|r| r.strip_suffix('"'))
        .or_else(|| raw.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')))
        .unwrap_or(raw);
    let (mut out, mut chars) = (String::new(), inner.chars().peekable());
    while let Some(current) = chars.next() {
        if current != '\\' {
            out.push(current);
            continue;
        }
        let Some(escaped) = chars.next() else {
            out.push('\\');
            break;
        };
        match escaped {
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            '0' => out.push('\0'),
            'b' => out.push('\u{0008}'),
            'f' => out.push('\u{000C}'),
            'v' => out.push('\u{000B}'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            '\\' => out.push('\\'),
            'x' => {
                let digits = take_hex_digits(&mut chars, 2);
                match (digits.len() == 2).then(|| decode_hex(&digits)).flatten() {
                    Some(character) => out.push(character),
                    None => push_invalid_escape(&mut out, "x", &digits),
                }
            }
            'u' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    let mut digits = String::new();
                    let mut closed = false;
                    while let Some(&c) = chars.peek() {
                        if c == '}' {
                            chars.next();
                            closed = true;
                            break;
                        }
                        if !c.is_ascii_hexdigit() {
                            break;
                        }
                        chars.next();
                        digits.push(c);
                    }
                    match closed.then(|| decode_hex(&digits)).flatten() {
                        Some(character) => out.push(character),
                        None => {
                            out.push_str("\\u{");
                            out.push_str(&digits);
                            if closed {
                                out.push('}');
                            }
                        }
                    }
                } else {
                    let digits = take_hex_digits(&mut chars, 4);
                    match (digits.len() == 4).then(|| decode_hex(&digits)).flatten() {
                        Some(character) => out.push(character),
                        None => push_invalid_escape(&mut out, "u", &digits),
                    }
                }
            }
            other => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

/// Reads at most `limit` hex digits from `chars`, stopping before the first
/// non-hex character.
fn take_hex_digits(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, limit: usize) -> String {
    let mut digits = String::new();
    while digits.len() < limit {
        match chars.peek() {
            Some(&c) if c.is_ascii_hexdigit() => {
                digits.push(c);
                chars.next();
            }
            _ => break,
        }
    }
    digits
}

/// Decodes hexadecimal escape digits into a Unicode scalar value.
fn decode_hex(digits: &str) -> Option<char> {
    u32::from_str_radix(digits, 16)
        .ok()
        .and_then(char::from_u32)
}

/// Preserves an invalid escape verbatim so the backslash is never dropped.
fn push_invalid_escape(out: &mut String, kind: &str, digits: &str) {
    out.push('\\');
    out.push_str(kind);
    out.push_str(digits);
}

#[cfg(test)]
mod unescape_tests {
    use super::unescape_string;

    #[test]
    fn decodes_valid_escapes() {
        assert_eq!(
            unescape_string(r#""a\n\t\0\b\f\v\'\"\\""#),
            "a\n\t\0\u{8}\u{c}\u{b}'\"\\"
        );
        assert_eq!(unescape_string(r#""\x41\u0042\u{1F600}""#), "AB\u{1F600}");
    }

    #[test]
    fn preserves_invalid_escapes_verbatim() {
        assert_eq!(unescape_string(r#""\q""#), r#"\q"#);
        assert_eq!(unescape_string(r#""\xZZ""#), r#"\xZZ"#);
        assert_eq!(unescape_string(r#""\x4""#), r#"\x4"#);
        assert_eq!(unescape_string(r#""\u12""#), r#"\u12"#);
        assert_eq!(unescape_string(r#""\u{110000}""#), r#"\u{110000}"#);
        assert_eq!(unescape_string(r#""\u{D800}""#), r#"\u{D800}"#);
        assert_eq!(unescape_string("\"a\\\nb\""), "a\\\nb");
        assert_eq!(unescape_string("trailing\\"), "trailing\\");
    }
}
