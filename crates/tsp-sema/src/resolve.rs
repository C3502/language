//! Pass 2: scope creation, statement traversal, and control-flow labels.
//!
//! Imports and module-level declarations were established in Pass 1. This
//! module walks every module, creates block/function/type scopes, predeclares
//! block-level declarations for hoisting, binds parameters and patterns, and
//! tracks loop labels. Type, expression, and pattern references are resolved
//! by [`crate::references`].

use std::collections::{HashMap, HashSet};

use tsp_diagnostics::{Diagnostic, DiagnosticBag, Span};
use tsp_syntax::ast::{
    BlockStmt, Declaration, DeclareGlobalDeclaration, ForInStmt, ForOfStmt, ForStmt, ForTarget,
    Ident, ModuleItem, NamespaceDeclaration, NamespaceItem, NodeId, ReturnStmt, ReturnValue,
    Statement, StmtKind, TypeAliasStmt, TypeBlockItem, TypeDeclaration, VariableDeclaration,
};

use crate::bindings::{declare_binding_pattern, declare_type_alias, BindingDecl};
use crate::collect::declare_block_statement;
use crate::module_graph::{LoadedModule, ModuleGraph, ModuleId};
use crate::symbol::{namespace_scope_for, ScopeId, ScopeKind, SymbolId, SymbolKind, SymbolTable};
use crate::ModuleNodeId;

pub(crate) struct LoopContext {
    label: Option<String>,
    statement: NodeId,
}

/// Reference maps produced by Pass 2, including the carried-over `span_refs`.
pub(crate) struct ResolveOutput {
    pub(crate) value_refs: HashMap<ModuleNodeId, SymbolId>,
    pub(crate) written_bindings: HashSet<SymbolId>,
    pub(crate) type_refs: HashMap<ModuleNodeId, SymbolId>,
    pub(crate) loop_targets: HashMap<ModuleNodeId, NodeId>,
    pub(crate) span_refs: HashMap<Span, SymbolId>,
}

/// Owns per-analysis mutable resolution state and reference maps.
pub(crate) struct Resolver<'a> {
    pub(crate) symbols: &'a mut SymbolTable,
    pub(crate) diagnostics: &'a mut DiagnosticBag,
    pub(crate) module: ModuleId,
    pub(crate) std_module: ModuleId,
    /// Modules that re-check files which duplicate the embedded standard
    /// library (for example analyzing `stdlib/std/index.d.tsp` directly).
    /// Built-in annotation macros declared there still count as std macros.
    pub(crate) std_alias_modules: HashSet<ModuleId>,
    pub(crate) value_refs: HashMap<ModuleNodeId, SymbolId>,
    pub(crate) written_bindings: HashSet<SymbolId>,
    pub(crate) type_refs: HashMap<ModuleNodeId, SymbolId>,
    pub(crate) span_refs: HashMap<Span, SymbolId>,
    pub(crate) loop_targets: HashMap<ModuleNodeId, NodeId>,
    pub(crate) loop_stack: Vec<LoopContext>,
}

/// Resolves every module in graph order. Reference keys include the module id,
/// so independently numbered modules cannot collide.
pub(crate) fn resolve_modules(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    graph: &ModuleGraph,
    module_scopes: &HashMap<ModuleId, ScopeId>,
    span_refs: HashMap<Span, SymbolId>,
) -> ResolveOutput {
    let mut resolver = Resolver {
        symbols,
        diagnostics,
        module: ModuleId(0),
        std_module: graph.std,
        std_alias_modules: {
            let std_path = graph.module(graph.std).path.clone();
            graph
                .iter()
                .filter(|module| module.id != graph.std && module.path.ends_with(&std_path))
                .map(|module| module.id)
                .collect()
        },
        value_refs: HashMap::new(),
        written_bindings: HashSet::new(),
        type_refs: HashMap::new(),
        span_refs,
        loop_targets: HashMap::new(),
        loop_stack: Vec::new(),
    };
    for module in graph.iter() {
        resolver.module = module.id;
        resolver.resolve_module(module, module_scopes[&module.id]);
    }
    ResolveOutput {
        value_refs: resolver.value_refs,
        written_bindings: resolver.written_bindings,
        type_refs: resolver.type_refs,
        loop_targets: resolver.loop_targets,
        span_refs: resolver.span_refs,
    }
}

impl Resolver<'_> {
    fn resolve_module(&mut self, module: &LoadedModule, scope: ScopeId) {
        for item in &module.ast.items {
            match item {
                ModuleItem::Import(declaration) => {
                    self.resolve_annotations(&declaration.annotations, scope);
                }
                ModuleItem::Export(declaration) => {
                    self.resolve_annotations(&declaration.annotations, scope);
                }
                ModuleItem::ExportDefault(declaration) => {
                    self.resolve_annotations(&declaration.annotations, scope);
                    self.resolve_expr(&declaration.expr, scope);
                }
                ModuleItem::Statement(statement) => self.resolve_statement(statement, scope),
            }
        }
    }

    fn resolve_statement(&mut self, statement: &Statement, scope: ScopeId) {
        self.resolve_annotations(&statement.annotations, scope);
        match &statement.kind {
            StmtKind::Block(block) => self.resolve_block(block, scope),
            StmtKind::Variable(variable) => {
                if let Some(ty) = &variable.ty {
                    self.resolve_type(ty, scope);
                }
                if let Some(default) = &variable.default {
                    self.resolve_expr(default, scope);
                }
            }
            StmtKind::TypeAlias(alias) => self.resolve_type_alias_stmt(alias, scope),
            StmtKind::Throw(throw_stmt) => self.resolve_expr(&throw_stmt.value, scope),
            StmtKind::If(if_stmt) => {
                self.resolve_expr(&if_stmt.condition, scope);
                self.resolve_branch(&if_stmt.then_branch, scope);
                if let Some(else_branch) = &if_stmt.else_branch {
                    self.resolve_branch(else_branch, scope);
                }
            }
            StmtKind::While(while_stmt) => {
                self.with_loop(
                    scope,
                    while_stmt.label.as_ref(),
                    statement.id,
                    |this, loop_scope| {
                        this.resolve_expr(&while_stmt.condition, loop_scope);
                        this.resolve_branch(&while_stmt.body, loop_scope);
                    },
                );
            }
            StmtKind::DoWhile(do_stmt) => {
                self.with_loop(
                    scope,
                    do_stmt.label.as_ref(),
                    statement.id,
                    |this, loop_scope| {
                        this.resolve_branch(&do_stmt.body, loop_scope);
                        this.resolve_expr(&do_stmt.condition, loop_scope);
                    },
                );
            }
            StmtKind::For(for_stmt) => self.resolve_for(for_stmt, statement.id, scope),
            StmtKind::ForIn(for_in) => self.resolve_for_in(for_in, statement.id, scope),
            StmtKind::ForOf(for_of) => self.resolve_for_of(for_of, statement.id, scope),
            StmtKind::Return(return_stmt) => self.resolve_return(return_stmt, scope),
            StmtKind::Break(break_stmt) => {
                self.resolve_jump(
                    statement.id,
                    break_stmt.label.as_ref(),
                    "break",
                    break_stmt.span,
                );
            }
            StmtKind::Continue(continue_stmt) => {
                self.resolve_jump(
                    statement.id,
                    continue_stmt.label.as_ref(),
                    "continue",
                    continue_stmt.span,
                );
            }
            StmtKind::Try(try_stmt) => {
                self.resolve_try_parts(
                    &try_stmt.body,
                    &try_stmt.catches,
                    try_stmt.finally.as_ref(),
                    scope,
                );
            }
            StmtKind::Expr { expr, .. } => self.resolve_expr(expr, scope),
            StmtKind::Decl(declaration) => self.resolve_declaration(declaration, scope),
        }
    }

    /// Resolves a `try`/`catch`/`finally` group. Shared by `TryStatement` and
    /// the `TryExpression` form.
    pub(crate) fn resolve_try_parts(
        &mut self,
        body: &BlockStmt,
        catches: &[tsp_syntax::ast::CatchClause],
        finally: Option<&BlockStmt>,
        scope: ScopeId,
    ) {
        self.resolve_block(body, scope);
        for catch in catches {
            let catch_scope = self.symbols.add_scope(Some(scope), ScopeKind::Catch);
            match &catch.binding {
                Some(tsp_syntax::ast::CatchBinding::Pattern(pattern)) => {
                    self.bind_pattern(pattern, catch_scope);
                }
                Some(tsp_syntax::ast::CatchBinding::Effect(effect)) => {
                    self.resolve_type_reference(&effect.effect_type, catch_scope, None);
                    for arg in &effect.args {
                        self.bind_pattern(arg, catch_scope);
                    }
                    // The resume parameter is an ordinary identifier binding.
                    declare_binding_pattern(
                        self.symbols,
                        self.diagnostics,
                        &mut self.span_refs,
                        catch_scope,
                        &tsp_syntax::ast::BindingPattern::Ident {
                            is_mutable: false,
                            name: effect.resume.clone(),
                            span: effect.resume.span,
                        },
                        BindingDecl {
                            module: self.module,
                            kind: SymbolKind::Variable(tsp_syntax::ast::VariableKind::Const),
                            decl_node: None,
                            is_exported: false,
                        },
                    );
                }
                None => {}
            }
            if let Some(guard) = &catch.guard {
                self.resolve_expr(guard, catch_scope);
            }
            self.resolve_block(&catch.body, catch_scope);
        }
        if let Some(finally) = finally {
            self.resolve_block(finally, scope);
        }
    }

    fn with_loop<F>(&mut self, parent: ScopeId, label: Option<&Ident>, statement: NodeId, body: F)
    where
        F: FnOnce(&mut Self, ScopeId),
    {
        let loop_scope = self.symbols.add_scope(Some(parent), ScopeKind::Block);
        self.loop_stack.push(LoopContext {
            label: label.map(|label| label.name.clone()),
            statement,
        });
        body(self, loop_scope);
        self.loop_stack.pop();
    }

    fn resolve_branch(&mut self, statement: &Statement, parent: ScopeId) {
        if let StmtKind::Block(block) = &statement.kind {
            self.resolve_block(block, parent);
            return;
        }
        let scope = self.symbols.add_scope(Some(parent), ScopeKind::Block);
        declare_block_statement(
            self.symbols,
            self.diagnostics,
            self.module,
            scope,
            statement,
            &mut self.span_refs,
        );
        self.resolve_statement(statement, scope);
    }

    pub(crate) fn resolve_block(&mut self, block: &BlockStmt, parent: ScopeId) {
        let scope = self.symbols.add_scope(Some(parent), ScopeKind::Block);
        // Function and type declarations are hoisted; local variables enter
        // scope at their declaration, including within their own initializer.
        for statement in block
            .statements
            .iter()
            .filter(|stmt| !matches!(stmt.kind, StmtKind::Variable(_)))
        {
            self.declare_block_binding(statement, scope);
        }
        for statement in &block.statements {
            if matches!(statement.kind, StmtKind::Variable(_)) {
                self.declare_block_binding(statement, scope);
            }
            self.resolve_statement(statement, scope);
        }
    }

    fn declare_block_binding(&mut self, statement: &Statement, scope: ScopeId) {
        declare_block_statement(
            self.symbols,
            self.diagnostics,
            self.module,
            scope,
            statement,
            &mut self.span_refs,
        );
    }

    fn resolve_for(&mut self, for_stmt: &ForStmt, statement: NodeId, scope: ScopeId) {
        self.with_loop(
            scope,
            for_stmt.label.as_ref(),
            statement,
            |this, loop_scope| {
                if let Some(init) = &for_stmt.init {
                    this.resolve_for_target(init, loop_scope);
                }
                if let Some(condition) = &for_stmt.condition {
                    this.resolve_expr(condition, loop_scope);
                }
                if let Some(update) = &for_stmt.update {
                    this.resolve_expr(update, loop_scope);
                }
                this.resolve_branch(&for_stmt.body, loop_scope);
            },
        );
    }

    fn resolve_for_each(
        &mut self,
        label: Option<&Ident>,
        statement: NodeId,
        target: &ForTarget,
        iterable: &tsp_syntax::ast::Expr,
        body: &Statement,
        scope: ScopeId,
    ) {
        self.with_loop(scope, label, statement, |this, loop_scope| {
            match target {
                ForTarget::Variable(declaration) => {
                    this.resolve_variable_declaration(declaration, loop_scope)
                }
                ForTarget::Expr(expr) => this.resolve_write_target(expr, loop_scope),
            }
            this.resolve_expr(iterable, loop_scope);
            this.resolve_branch(body, loop_scope);
        });
    }

    fn resolve_for_in(&mut self, for_in: &ForInStmt, statement: NodeId, scope: ScopeId) {
        self.resolve_for_each(
            for_in.label.as_ref(),
            statement,
            &for_in.target,
            &for_in.iterable,
            &for_in.body,
            scope,
        );
    }

    fn resolve_for_of(&mut self, for_of: &ForOfStmt, statement: NodeId, scope: ScopeId) {
        self.resolve_for_each(
            for_of.label.as_ref(),
            statement,
            &for_of.target,
            &for_of.iterable,
            &for_of.body,
            scope,
        );
    }

    fn resolve_for_target(&mut self, target: &ForTarget, scope: ScopeId) {
        match target {
            ForTarget::Variable(declaration) => {
                self.resolve_variable_declaration(declaration, scope);
            }
            ForTarget::Expr(expr) => self.resolve_expr(expr, scope),
        }
    }

    fn resolve_variable_declaration(&mut self, declaration: &VariableDeclaration, scope: ScopeId) {
        declare_binding_pattern(
            self.symbols,
            self.diagnostics,
            &mut self.span_refs,
            scope,
            &declaration.pattern,
            BindingDecl {
                module: self.module,
                kind: SymbolKind::Variable(declaration.kind),
                decl_node: None,
                is_exported: false,
            },
        );
        if let Some(ty) = &declaration.ty {
            self.resolve_type(ty, scope);
        }
        if let Some(default) = &declaration.default {
            self.resolve_expr(default, scope);
        }
    }

    fn resolve_jump(
        &mut self,
        statement: NodeId,
        label: Option<&Ident>,
        keyword: &str,
        span: Span,
    ) {
        if let Some(label) = label {
            let Some(target) = self
                .loop_stack
                .iter()
                .rev()
                .find(|context| context.label.as_deref() == Some(label.name.as_str()))
            else {
                self.diagnostics.push(
                    Diagnostic::error(format!("unknown label `{}`", label.name))
                        .with_code("E2007")
                        .with_primary(label.span, "unknown loop label"),
                );
                return;
            };
            self.loop_targets
                .insert((self.module, statement), target.statement);
            return;
        }
        match self.loop_stack.last() {
            Some(target) => {
                self.loop_targets
                    .insert((self.module, statement), target.statement);
            }
            None => self.diagnostics.push(
                Diagnostic::error(format!("`{keyword}` outside of a loop"))
                    .with_code("E2007")
                    .with_primary(span, format!("`{keyword}` is not inside a loop")),
            ),
        }
    }

    fn resolve_declaration(&mut self, declaration: &Declaration, scope: ScopeId) {
        match declaration {
            Declaration::Class(class) => self.resolve_class(class, scope),
            Declaration::Interface(interface) => self.resolve_interface(interface, scope),
            Declaration::Effect(effect) => self.resolve_effect(effect, scope),
            Declaration::Enum(enumeration) => self.resolve_enum(enumeration, scope),
            Declaration::TypeBlock(type_block) => self.resolve_type_declaration(type_block, scope),
            Declaration::Function(function) => self.resolve_function(function, scope),
            Declaration::Namespace(namespace) => self.resolve_namespace(namespace, scope),
            Declaration::Annotation(annotation) => self.resolve_annotation_decl(annotation, scope),
            Declaration::Macro(macro_declaration) => self.resolve_macro(macro_declaration, scope),
            Declaration::DeclareGlobal(global) => self.resolve_declare_global(global, scope),
        }
    }

    fn resolve_declare_global(&mut self, global: &DeclareGlobalDeclaration, scope: ScopeId) {
        for statement in &global.statements {
            self.resolve_statement(statement, scope);
        }
    }

    fn resolve_namespace(&mut self, namespace: &NamespaceDeclaration, scope: ScopeId) {
        self.resolve_annotations(&namespace.annotations, scope);
        let namespace_scope =
            namespace_scope_for(self.symbols, scope, &namespace.name).unwrap_or(scope);
        for item in &namespace.items {
            match item {
                NamespaceItem::Import(declaration) => {
                    self.resolve_annotations(&declaration.annotations, namespace_scope);
                }
                NamespaceItem::Export(declaration) => {
                    self.resolve_annotations(&declaration.annotations, namespace_scope);
                }
                NamespaceItem::Statement(statement) => {
                    self.resolve_statement(statement, namespace_scope);
                }
            }
        }
    }

    pub(crate) fn resolve_type_alias_stmt(&mut self, alias: &TypeAliasStmt, scope: ScopeId) {
        let type_scope = self.resolve_type_params(&alias.type_params, scope);
        self.resolve_type(&alias.ty, type_scope);
    }

    fn resolve_type_declaration(&mut self, declaration: &TypeDeclaration, scope: ScopeId) {
        self.resolve_annotations(&declaration.annotations, scope);
        let type_scope = self.resolve_type_params(&declaration.type_params, scope);
        if let Some(ty) = &declaration.ty {
            self.resolve_type(ty, type_scope);
        }
        let block_scope = self
            .symbols
            .add_scope(Some(type_scope), ScopeKind::TypeBlock);
        for item in &declaration.block.items {
            if let TypeBlockItem::TypeAlias(alias) = item {
                declare_type_alias(
                    self.symbols,
                    self.diagnostics,
                    &mut self.span_refs,
                    self.module,
                    block_scope,
                    &alias.name,
                );
            }
        }
        for item in &declaration.block.items {
            self.resolve_type_block_item(item, block_scope);
        }
    }

    fn resolve_type_block_item(&mut self, item: &TypeBlockItem, scope: ScopeId) {
        match item {
            TypeBlockItem::TypeAlias(alias) => self.resolve_type_alias_stmt(alias, scope),
            TypeBlockItem::Return(return_stmt) => self.resolve_return(return_stmt, scope),
            TypeBlockItem::Match(type_match) => self.resolve_type_match(type_match, scope),
        }
    }

    pub(crate) fn resolve_return(&mut self, return_stmt: &ReturnStmt, scope: ScopeId) {
        if let Some(value) = &return_stmt.value {
            match value {
                ReturnValue::Expr(expr) => self.resolve_expr(expr, scope),
                ReturnValue::Type(ty) => self.resolve_type(ty, scope),
            }
        }
    }
}
