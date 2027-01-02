//! Lowers AST `TypeNode`s into interned [`TypeId`]s.
//!
//! The lowering pipeline is split by concern:
//! - `literals`: literal types plus numeric and string literal parsing;
//! - `nominal`: references, aliases, type blocks, constructors, and patterns;
//! - `compound`: `typeof`, conditional, and indexed-access types;
//! - `substitution`: generic substitution and `infer` binder discovery.
//!
//! References resolve through read-only [`NameAnalysis`]; aliases, type blocks,
//! and generic defaults expand with cycle and depth guards.

mod compound;
mod literals;
mod nominal;
mod substitution;

pub(crate) use literals::{parse_float, parse_int};
pub(crate) use substitution::fold_row_throws_into_promise;
pub(crate) use substitution::realize_row_throws;
pub use substitution::substitute;
pub(crate) use substitution::substitute_callable;
pub(crate) use tsp_syntax::decode_string_literal as unescape_string;

use std::cell::OnceCell;
use std::collections::HashMap;

use tsp_syntax::ast::{
    ClassDeclaration, Declaration, EnumDeclaration, FunctionDeclaration, Ident,
    InterfaceDeclaration, KeywordType, ModuleItem, NamespaceItem, NodeId, QualifiedName, Statement,
    StmtKind, TupleElement, TypeAliasStmt, TypeDeclaration, TypeKind, TypeNode, TypeParameter,
    TypeReference, VariableStmt,
};

use crate::ty::arena::{TupleElementType, Type, TypeId};
use crate::ty::TypeWorld;
use crate::{ModuleId, NameAnalysis, ScopeId, SymbolId, SymbolKind};

/// Maximum recursion depth for lowering, alias expansion, and substitution.
pub(crate) const MAX_DEPTH: u32 = 64;
#[derive(Copy, Clone, Debug)]
pub(crate) enum DeclRef<'a> {
    Class(&'a ClassDeclaration),
    Function(&'a FunctionDeclaration),
    Variable(&'a VariableStmt),
    Interface(&'a InterfaceDeclaration),
    Effect(&'a tsp_syntax::ast::EffectDeclaration),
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
    /// Whether lowering writes `(span, type)` provenance into `world.type_nodes`.
    record_type_nodes: bool,
    /// Allows a reference to an effect-row parameter to lower to its symbol
    /// placeholder while classifying an item inside a `with` effect row.
    pub(crate) allow_effect_row_param: bool,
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
            record_type_nodes: true,
            allow_effect_row_param: false,
        }
    }
    /// Keeps speculative lowering from adding type-node provenance to the
    /// snapshot.
    pub(crate) fn without_type_node_recording(mut self) -> Self {
        self.record_type_nodes = false;
        self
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
        if self.record_type_nodes {
            self.world.type_nodes.entry(ty.span).or_insert(result);
        }
        result
    }
    /// Lowers a class `extends` reference that has no enclosing [`TypeNode`].
    pub(crate) fn lower_type_reference(
        &mut self,
        reference: &TypeReference,
        env: &TypeEnv,
    ) -> TypeId {
        let result = self.lower_reference_inner(reference, None, env);
        if self.record_type_nodes {
            self.world
                .type_nodes
                .entry(reference.span)
                .or_insert(result);
        }
        result
    }
    pub(super) fn lower_inner(&mut self, ty: &TypeNode, env: &TypeEnv) -> TypeId {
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
    pub(super) fn lower_readonly(&mut self, inner: &TypeNode, env: &TypeEnv) -> TypeId {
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
    pub(super) fn lower_tuple(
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

    pub(super) fn lower_infer(&mut self, name: &Ident, node: &TypeNode, env: &TypeEnv) -> TypeId {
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
        StmtKind::Variable(variable) => {
            out.insert((module, statement.id), DeclRef::Variable(variable));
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
        Declaration::Effect(e) => {
            out.insert((module, node), DeclRef::Effect(e));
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
            out.insert((module, node), DeclRef::Function(f));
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

/// Formats a qualified type name without source spacing.
pub(super) fn qualified(name: &QualifiedName) -> String {
    name.parts
        .iter()
        .map(|part| part.name.as_str())
        .collect::<Vec<_>>()
        .join(".")
}
