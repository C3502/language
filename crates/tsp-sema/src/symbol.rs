//! Symbols, lexical scopes, and per-module export tables.
//!
//! [`SymbolTable`] owns every symbol, scope, and export entry allocated during
//! name resolution. Its public surface is read-only lookup; Pass 1 and Pass 2
//! mutate the table through crate-private helpers. Values and types live in
//! separate binding maps per scope so `import type` can participate in type
//! lookup while remaining rejected in value position.

use std::collections::HashMap;

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{Ident, NodeId, QualifiedName, VariableKind};

use crate::module_graph::ModuleId;

/// Stable identity of a declared symbol.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SymbolId(pub u32);

/// Stable identity of a lexical scope.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ScopeId(pub u32);

/// Category of a declared symbol.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Class,
    Interface,
    Effect,
    Enum,
    EnumMember,
    TypeAlias,
    TypeBlock,
    Function,
    Variable(VariableKind),
    Parameter,
    TypeParameter,
    Namespace,
    Annotation,
    Macro,
}

/// A symbol declared by a module, namespace, block, or type scope.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub id: SymbolId,
    pub name: String,
    pub kind: SymbolKind,
    pub module: ModuleId,
    pub decl_span: Span,
    pub decl_node: Option<NodeId>,
    pub is_exported: bool,
    pub overloads: Vec<NodeId>,
    /// Member scope for namespaces, enums, and declarations merged with a
    /// same-named namespace. Enables qualified names such as `Int.Int32`.
    pub namespace_scope: Option<ScopeId>,
    /// Synthetic symbols are allocated by later passes (such as the synthetic
    /// namespace symbol for each module) and have no source-level declaration.
    pub is_synthetic: bool,
}

/// What a module exports under one name.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct ExportTarget {
    pub value: Option<SymbolId>,
    pub ty: Option<SymbolId>,
    pub is_type_only: bool,
    pub span: Span,
}

impl ExportTarget {
    pub(crate) fn value(symbol: SymbolId, span: Span) -> Self {
        Self {
            value: Some(symbol),
            ty: None,
            is_type_only: false,
            span,
        }
    }

    pub(crate) fn ty(symbol: SymbolId, span: Span) -> Self {
        Self {
            value: None,
            ty: Some(symbol),
            is_type_only: false,
            span,
        }
    }

    pub(crate) fn type_only(symbol: SymbolId, span: Span) -> Self {
        Self {
            value: None,
            ty: Some(symbol),
            is_type_only: true,
            span,
        }
    }

    pub(crate) fn both(symbol: SymbolId, span: Span) -> Self {
        Self {
            value: Some(symbol),
            ty: Some(symbol),
            is_type_only: false,
            span,
        }
    }

    /// Whether two targets denote the same bindings and can be merged.
    pub(crate) fn compatible(&self, other: &Self) -> bool {
        let same_value = self.value.is_none() || other.value.is_none() || self.value == other.value;
        let same_type = self.ty.is_none() || other.ty.is_none() || self.ty == other.ty;
        same_value && same_type
    }

    /// Merges compatible targets, filling in missing halves.
    pub(crate) fn merge(self, incoming: Self) -> Self {
        Self {
            value: self.value.or(incoming.value),
            ty: self.ty.or(incoming.ty),
            is_type_only: self.is_type_only && incoming.is_type_only,
            span: self.span,
        }
    }
}

/// Named and default exports of a module.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModuleExports {
    pub named: HashMap<String, ExportTarget>,
    pub default: Option<ExportTarget>,
}

/// Which lexical namespaces a declaration occupies.
#[derive(Copy, Clone)]
pub(crate) enum Slots {
    Value,
    Type,
    Both,
}

/// Lexical role of a scope.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum ScopeKind {
    Prelude,
    Module(ModuleId),
    Namespace(SymbolId),
    Class,
    Interface,
    Function,
    Block,
    TypeParams,
    Catch,
    MatchArm,
    TypeBlock,
}

/// One lexical scope with separate value and type binding namespaces.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub id: ScopeId,
    pub parent: Option<ScopeId>,
    pub kind: ScopeKind,
    pub value_bindings: HashMap<String, SymbolId>,
    pub type_bindings: HashMap<String, SymbolId>,
}

/// Owns all symbols, scopes, and module export tables.
#[derive(Clone, Debug, Default)]
pub struct SymbolTable {
    symbols: Vec<Symbol>,
    scopes: Vec<Scope>,
    module_exports: HashMap<ModuleId, ModuleExports>,
    /// Names bound by `import type` or inline `type` specifiers, per scope.
    type_only_bindings: HashMap<ScopeId, HashMap<String, SymbolId>>,
}

impl SymbolTable {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns the symbol for `id`.
    ///
    /// # Panics
    /// Panics if `id` was not allocated by this table.
    pub fn symbol(&self, id: SymbolId) -> &Symbol {
        &self.symbols[id.0 as usize]
    }

    /// Returns the scope for `id`.
    ///
    /// # Panics
    /// Panics if `id` was not allocated by this table.
    pub fn scope(&self, id: ScopeId) -> &Scope {
        &self.scopes[id.0 as usize]
    }

    /// Looks up a value binding through the scope chain.
    pub fn lookup_value(&self, scope: ScopeId, name: &str) -> Option<SymbolId> {
        let mut current = Some(scope);
        while let Some(id) = current {
            let scope = self.scope(id);
            if let Some(symbol) = scope.value_bindings.get(name) {
                return Some(*symbol);
            }
            if self.type_only_in_scope(id, name).is_some() {
                return None;
            }
            current = scope.parent;
        }
        None
    }

    /// Looks up a type binding through the scope chain.
    pub fn lookup_type(&self, scope: ScopeId, name: &str) -> Option<SymbolId> {
        let mut current = Some(scope);
        while let Some(id) = current {
            let scope = self.scope(id);
            if let Some(symbol) = scope.type_bindings.get(name) {
                return Some(*symbol);
            }
            current = scope.parent;
        }
        None
    }

    /// Looks up a value binding in exactly `scope`, ignoring parents.
    pub fn lookup_value_in_scope(&self, scope: ScopeId, name: &str) -> Option<SymbolId> {
        self.scope(scope).value_bindings.get(name).copied()
    }

    /// Looks up a type binding in exactly `scope`, ignoring parents.
    pub fn lookup_type_in_scope(&self, scope: ScopeId, name: &str) -> Option<SymbolId> {
        self.scope(scope).type_bindings.get(name).copied()
    }

    /// Looks up a type-only import binding that would shadow `name`.
    pub fn lookup_type_only_binding(&self, scope: ScopeId, name: &str) -> Option<SymbolId> {
        let mut current = Some(scope);
        while let Some(id) = current {
            let scope = self.scope(id);
            if scope.value_bindings.contains_key(name) {
                return None;
            }
            if let Some(symbol) = self.type_only_in_scope(id, name) {
                return Some(symbol);
            }
            current = scope.parent;
        }
        None
    }

    /// Looks up a member directly inside `symbol`'s member scope.
    pub fn lookup_member_in_namespace(&self, symbol: SymbolId, name: &str) -> Option<SymbolId> {
        let scope = self.scope(self.symbol(symbol).namespace_scope?);
        scope
            .value_bindings
            .get(name)
            .or_else(|| scope.type_bindings.get(name))
            .copied()
    }

    /// Returns the export table for `module`, if allocated.
    pub fn module_exports(&self, module: ModuleId) -> Option<&ModuleExports> {
        self.module_exports.get(&module)
    }

    pub fn symbol_count(&self) -> usize {
        self.symbols
            .iter()
            .filter(|symbol| !symbol.is_synthetic)
            .count()
    }

    pub fn iter_symbols(&self) -> impl Iterator<Item = &Symbol> {
        self.symbols.iter().filter(|symbol| !symbol.is_synthetic)
    }

    pub fn iter_scopes(&self) -> impl Iterator<Item = &Scope> {
        self.scopes.iter()
    }

    fn type_only_in_scope(&self, scope: ScopeId, name: &str) -> Option<SymbolId> {
        self.type_only_bindings
            .get(&scope)
            .and_then(|bindings| bindings.get(name))
            .copied()
    }

    // ------------------------------------------------------------------
    // Crate-private mutation helpers used by Pass 1 and Pass 2.
    // ------------------------------------------------------------------

    pub(crate) fn add_scope(&mut self, parent: Option<ScopeId>, kind: ScopeKind) -> ScopeId {
        let id = ScopeId(self.scopes.len() as u32);
        self.scopes.push(Scope {
            id,
            parent,
            kind,
            value_bindings: HashMap::new(),
            type_bindings: HashMap::new(),
        });
        id
    }

    pub(crate) fn add_symbol(
        &mut self,
        name: impl Into<String>,
        kind: SymbolKind,
        module: ModuleId,
        decl_span: Span,
        decl_node: Option<NodeId>,
        is_exported: bool,
    ) -> SymbolId {
        let id = SymbolId(self.symbols.len() as u32);
        let overloads = if kind == SymbolKind::Function {
            decl_node.into_iter().collect()
        } else {
            Vec::new()
        };
        self.symbols.push(Symbol {
            id,
            name: name.into(),
            kind,
            module,
            decl_span,
            decl_node,
            is_exported,
            overloads,
            namespace_scope: None,
            is_synthetic: false,
        });
        id
    }

    /// Allocates a symbol that has no source-level declaration.
    ///
    /// Synthetic symbols back compiler-created entities such as the namespace
    /// of a module. They are excluded from [`SymbolTable::iter_symbols`] and
    /// [`SymbolTable::symbol_count`] so declaration-oriented passes never
    /// mistake them for user declarations.
    pub(crate) fn add_synthetic_symbol(
        &mut self,
        name: impl Into<String>,
        kind: SymbolKind,
        module: ModuleId,
        decl_span: Span,
    ) -> SymbolId {
        let id = SymbolId(self.symbols.len() as u32);
        self.symbols.push(Symbol {
            id,
            name: name.into(),
            kind,
            module,
            decl_span,
            decl_node: None,
            is_exported: true,
            overloads: Vec::new(),
            namespace_scope: None,
            is_synthetic: true,
        });
        id
    }

    pub(crate) fn symbol_mut(&mut self, id: SymbolId) -> &mut Symbol {
        &mut self.symbols[id.0 as usize]
    }

    pub(crate) fn scope_mut(&mut self, id: ScopeId) -> &mut Scope {
        &mut self.scopes[id.0 as usize]
    }

    pub(crate) fn bind_value(&mut self, scope: ScopeId, name: impl Into<String>, symbol: SymbolId) {
        self.scope_mut(scope)
            .value_bindings
            .insert(name.into(), symbol);
    }

    pub(crate) fn bind_type(&mut self, scope: ScopeId, name: impl Into<String>, symbol: SymbolId) {
        self.scope_mut(scope)
            .type_bindings
            .insert(name.into(), symbol);
    }

    pub(crate) fn bind_type_only(
        &mut self,
        scope: ScopeId,
        name: impl Into<String>,
        symbol: SymbolId,
    ) {
        let name = name.into();
        self.bind_type(scope, name.clone(), symbol);
        self.type_only_bindings
            .entry(scope)
            .or_default()
            .insert(name, symbol);
    }

    pub(crate) fn exports_mut(&mut self, module: ModuleId) -> &mut ModuleExports {
        self.module_exports.entry(module).or_default()
    }
}

pub(crate) fn duplicate_declaration(
    diagnostics: &mut DiagnosticBag,
    name: &str,
    span: Span,
    previous_span: Span,
) {
    diagnostics.push(
        Diagnostic::error(format!("duplicate declaration of `{name}`"))
            .with_code("E2001")
            .with_primary(span, "duplicate declaration")
            .with_secondary(previous_span, "previous declaration here"),
    );
}

pub(crate) fn duplicate_export(
    diagnostics: &mut DiagnosticBag,
    name: &str,
    span: Span,
    previous_span: Span,
) {
    diagnostics.push(
        Diagnostic::error(format!("duplicate export of `{name}`"))
            .with_code("E2003")
            .with_primary(span, "duplicate export")
            .with_secondary(previous_span, "previous export here"),
    );
}

/// Returns whether `incoming` may share a symbol with `existing`.
pub(crate) fn can_merge(existing: SymbolKind, incoming: SymbolKind) -> bool {
    use SymbolKind::*;
    matches!(
        (existing, incoming),
        (Function, Function)
            | (Namespace, Namespace | Class | Interface | Enum | Function)
            | (Class | Interface | Enum | Function, Namespace)
    )
}

/// Parameters describing one declaration site.
#[derive(Copy, Clone)]
pub(crate) struct DeclareSpec<'a> {
    pub scope: ScopeId,
    pub name: &'a Ident,
    pub kind: SymbolKind,
    pub slots: Slots,
    pub decl_node: Option<NodeId>,
    pub is_exported: bool,
}

/// Declares a name in `spec.scope`, merging compatible declarations.
pub(crate) fn declare_in_scope(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    module: ModuleId,
    spec: DeclareSpec<'_>,
) -> SymbolId {
    let DeclareSpec {
        scope,
        name,
        kind,
        slots,
        decl_node,
        is_exported,
    } = spec;
    if name.name.is_empty() {
        return symbols.add_symbol("", kind, module, name.span, decl_node, is_exported);
    }
    let existing = existing_symbols(symbols, scope, &name.name);
    if let Some(&first) = existing.first() {
        let existing_kind = symbols.symbol(first).kind;
        if existing.len() > 1 || !can_merge(existing_kind, kind) {
            let previous_span = symbols.symbol(first).decl_span;
            duplicate_declaration(diagnostics, &name.name, name.span, previous_span);
            return first;
        }
        if existing_kind == SymbolKind::Namespace && kind != SymbolKind::Namespace {
            symbols.symbol_mut(first).kind = kind;
        }
        if kind == SymbolKind::Namespace {
            ensure_namespace_scope(symbols, first, scope);
        }
        if kind == SymbolKind::Function {
            if let Some(node) = decl_node {
                let overloads = &mut symbols.symbol_mut(first).overloads;
                if !overloads.contains(&node) {
                    overloads.push(node);
                }
            }
        }
        symbols.symbol_mut(first).is_exported |= is_exported;
        let slots = if kind == SymbolKind::Namespace {
            Slots::Both
        } else {
            slots
        };
        bind_slots(symbols, scope, &name.name, first, slots);
        return first;
    }
    let symbol = symbols.add_symbol(
        name.name.clone(),
        kind,
        module,
        name.span,
        decl_node,
        is_exported,
    );
    if kind == SymbolKind::Namespace {
        ensure_namespace_scope(symbols, symbol, scope);
        bind_slots(symbols, scope, &name.name, symbol, Slots::Both);
    } else {
        bind_slots(symbols, scope, &name.name, symbol, slots);
    }
    symbol
}

fn bind_slots(
    symbols: &mut SymbolTable,
    scope: ScopeId,
    name: &str,
    symbol: SymbolId,
    slots: Slots,
) {
    if !matches!(slots, Slots::Type) && symbols.lookup_value_in_scope(scope, name).is_none() {
        symbols.bind_value(scope, name.to_string(), symbol);
    }
    if !matches!(slots, Slots::Value) && symbols.lookup_type_in_scope(scope, name).is_none() {
        symbols.bind_type(scope, name.to_string(), symbol);
    }
}

/// Returns the member scope for `symbol`, creating it under `parent_scope` if
/// this is the first declaration merged under the name.
pub(crate) fn ensure_namespace_scope(
    symbols: &mut SymbolTable,
    symbol: SymbolId,
    parent_scope: ScopeId,
) -> ScopeId {
    if let Some(scope) = symbols.symbol(symbol).namespace_scope {
        return scope;
    }
    let scope = symbols.add_scope(Some(parent_scope), ScopeKind::Namespace(symbol));
    symbols.symbol_mut(symbol).namespace_scope = Some(scope);
    scope
}

/// Returns every distinct symbol bound under `name` in `scope`.
pub(crate) fn existing_symbols(symbols: &SymbolTable, scope: ScopeId, name: &str) -> Vec<SymbolId> {
    let value = symbols.lookup_value_in_scope(scope, name);
    let ty = symbols.lookup_type_in_scope(scope, name);
    match (value, ty) {
        (Some(value), Some(ty)) if value != ty => vec![value, ty],
        (Some(value), _) => vec![value],
        (None, Some(ty)) => vec![ty],
        (None, None) => Vec::new(),
    }
}

/// Resolves the namespace scope introduced by a (possibly dotted) name.
pub(crate) fn namespace_scope_for(
    symbols: &SymbolTable,
    scope: ScopeId,
    name: &QualifiedName,
) -> Option<ScopeId> {
    let first = name.parts.first()?;
    let mut symbol = symbols
        .lookup_type_in_scope(scope, &first.name)
        .or_else(|| symbols.lookup_value_in_scope(scope, &first.name))?;
    for part in &name.parts[1..] {
        symbol = symbols.lookup_member_in_namespace(symbol, &part.name)?;
    }
    symbols.symbol(symbol).namespace_scope
}
