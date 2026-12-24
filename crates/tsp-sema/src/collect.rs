//! Pass 1: declaration collection for modules, namespaces, and blocks.
//!
//! Allocates symbols for every declaration, merges function overloads and
//! same-named namespaces, and records direct module exports. Import bindings
//! and re-export linking are handled afterwards by [`crate::link`]. The pass
//! only reads AST nodes and never rewrites them.

use std::collections::HashMap;

use tsp_diagnostics::{DiagnosticBag, Span};
use tsp_syntax::ast::{
    BindingPattern, ClassDeclaration, ClassMember, Declaration, EnumBody, EnumDeclaration,
    ExportModifier, FunctionDeclaration, Ident, ModuleItem, NamespaceDeclaration, NamespaceItem,
    NodeId, Statement, StmtKind, TypeAliasStmt, VariableKind,
};

use crate::exports::{record_default_export, record_named_export};
use crate::module_graph::{LoadedModule, ModuleGraph, ModuleId};
use crate::symbol::{
    declare_in_scope, duplicate_declaration, ensure_namespace_scope, existing_symbols, DeclareSpec,
    ExportTarget, ScopeId, ScopeKind, Slots, SymbolId, SymbolKind, SymbolTable,
};

#[derive(Copy, Clone)]
enum ExportShape {
    Value,
    Type,
    TypeOnly,
    Both,
}

/// Creates the implicit Prelude scope and one module scope per loaded module.
pub(crate) fn create_scope_graph(
    symbols: &mut SymbolTable,
    graph: &ModuleGraph,
) -> (ScopeId, HashMap<ModuleId, ScopeId>) {
    let prelude = symbols.add_scope(None, ScopeKind::Prelude);
    let module_scopes = graph
        .iter()
        .map(|module| {
            let scope = symbols.add_scope(Some(prelude), ScopeKind::Module(module.id));
            (module.id, scope)
        })
        .collect();
    (prelude, module_scopes)
}

/// Collects declarations for one module and records its direct exports.
pub(crate) fn collect_module_declarations(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    module: &LoadedModule,
    module_scope: ScopeId,
) {
    let mut ctx = DeclareCtx {
        symbols,
        diagnostics,
        module: module.id,
    };
    for item in &module.ast.items {
        match item {
            ModuleItem::Statement(statement) => ctx.statement(module_scope, statement, true),
            ModuleItem::ExportDefault(declaration) => {
                let symbol = ctx.new_symbol(
                    "default",
                    SymbolKind::Variable(VariableKind::Const),
                    declaration.span,
                    None,
                    true,
                );
                let target = if declaration.is_type_only {
                    ExportTarget::type_only(symbol, declaration.span)
                } else {
                    ExportTarget::value(symbol, declaration.span)
                };
                ctx.export_default(target);
            }
            ModuleItem::Import(_) | ModuleItem::Export(_) => {}
        }
    }
}

/// Declares declarations from a statement in a block scope during Pass 2.
pub(crate) fn declare_block_statement(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    module: ModuleId,
    scope: ScopeId,
    statement: &Statement,
) {
    let mut ctx = DeclareCtx {
        symbols,
        diagnostics,
        module,
    };
    ctx.statement(scope, statement, false);
}

struct DeclareCtx<'a> {
    symbols: &'a mut SymbolTable,
    diagnostics: &'a mut DiagnosticBag,
    module: ModuleId,
}

#[derive(Copy, Clone)]
struct ModifierDecl<'a> {
    name: Option<&'a Ident>,
    export: ExportModifier,
    kind: SymbolKind,
    slots: Slots,
    decl_node: Option<NodeId>,
    span: Span,
}

impl DeclareCtx<'_> {
    fn statement(&mut self, scope: ScopeId, statement: &Statement, module_level: bool) {
        match &statement.kind {
            StmtKind::Variable(variable) => {
                let exported = module_level && variable.is_export;
                let bindings = declare_binding_pattern(
                    self.symbols,
                    self.diagnostics,
                    scope,
                    &variable.pattern,
                    BindingDecl {
                        module: self.module,
                        kind: SymbolKind::Variable(variable.kind),
                        decl_node: Some(statement.id),
                        is_exported: exported,
                    },
                );
                if exported {
                    for (name, symbol, span) in bindings {
                        self.export_named(&name, ExportTarget::value(symbol, span));
                    }
                }
            }
            StmtKind::TypeAlias(alias) => {
                self.type_alias(scope, alias, Some(statement.id), module_level);
            }
            StmtKind::Decl(declaration) => {
                self.declaration(scope, declaration, Some(statement.id), module_level);
            }
            _ => {}
        }
    }

    fn type_alias(
        &mut self,
        scope: ScopeId,
        alias: &TypeAliasStmt,
        decl_node: Option<NodeId>,
        module_level: bool,
    ) {
        let export = (module_level && alias.is_export).then_some(ExportShape::TypeOnly);
        self.simple(
            scope,
            &alias.name,
            SymbolKind::TypeAlias,
            Slots::Type,
            export,
            decl_node,
        );
    }

    fn declaration(
        &mut self,
        scope: ScopeId,
        declaration: &Declaration,
        decl_node: Option<NodeId>,
        module_level: bool,
    ) {
        match declaration {
            Declaration::Class(class) => self.class(scope, class, decl_node, module_level),
            Declaration::Function(function) => {
                self.function(scope, function, decl_node, module_level);
            }
            Declaration::Interface(interface) => {
                let export = (module_level && interface.is_export).then_some(ExportShape::Type);
                self.simple(
                    scope,
                    &interface.name,
                    SymbolKind::Interface,
                    Slots::Type,
                    export,
                    decl_node,
                );
            }
            Declaration::Enum(enumeration) => {
                self.enum_decl(scope, enumeration, decl_node, module_level);
            }
            Declaration::TypeBlock(type_block) => {
                let export =
                    (module_level && type_block.is_export).then_some(ExportShape::TypeOnly);
                self.simple(
                    scope,
                    &type_block.name,
                    SymbolKind::TypeBlock,
                    Slots::Type,
                    export,
                    decl_node,
                );
            }
            Declaration::Namespace(namespace) => {
                self.namespace(scope, namespace, decl_node, module_level);
            }
            Declaration::Annotation(annotation) => {
                let export = (module_level && annotation.is_export).then_some(ExportShape::Both);
                self.simple(
                    scope,
                    &annotation.name,
                    SymbolKind::Annotation,
                    Slots::Both,
                    export,
                    decl_node,
                );
            }
            Declaration::Macro(macro_declaration) => {
                let export =
                    (module_level && macro_declaration.is_export).then_some(ExportShape::Value);
                self.simple(
                    scope,
                    &macro_declaration.name,
                    SymbolKind::Macro,
                    Slots::Value,
                    export,
                    decl_node,
                );
            }
            Declaration::DeclareGlobal(global) => {
                for statement in &global.statements {
                    self.statement(scope, statement, false);
                }
            }
        }
    }

    fn class(
        &mut self,
        scope: ScopeId,
        class: &ClassDeclaration,
        decl_node: Option<NodeId>,
        module_level: bool,
    ) {
        let decl = ModifierDecl {
            name: class.name.as_ref(),
            export: class.export,
            kind: SymbolKind::Class,
            slots: Slots::Both,
            decl_node,
            span: class.span,
        };
        let Some(symbol) = self.declare_with_modifier(scope, module_level, decl) else {
            return;
        };
        let member_scope = ensure_namespace_scope(self.symbols, symbol, scope);
        for member in &class.members {
            self.class_member(member_scope, member);
        }
    }

    fn function(
        &mut self,
        scope: ScopeId,
        function: &FunctionDeclaration,
        decl_node: Option<NodeId>,
        module_level: bool,
    ) {
        let decl = ModifierDecl {
            name: function.name.as_ref(),
            export: function.export,
            kind: SymbolKind::Function,
            slots: Slots::Value,
            decl_node,
            span: function.span,
        };
        self.declare_with_modifier(scope, module_level, decl);
    }

    fn declare_with_modifier(
        &mut self,
        scope: ScopeId,
        module_level: bool,
        decl: ModifierDecl<'_>,
    ) -> Option<SymbolId> {
        let exported = decl.export != ExportModifier::None;
        let symbol = match (decl.name, decl.export) {
            (Some(name), _) => {
                self.declare(scope, name, decl.kind, decl.slots, decl.decl_node, exported)
            }
            (None, ExportModifier::ExportDefault) => {
                self.new_symbol("default", decl.kind, decl.span, decl.decl_node, true)
            }
            (None, _) => return None,
        };
        if module_level {
            self.export_with_modifier(&decl, symbol);
        }
        Some(symbol)
    }

    fn export_with_modifier(&mut self, decl: &ModifierDecl<'_>, symbol: SymbolId) {
        let target_span = if decl.export == ExportModifier::ExportDefault {
            decl.span
        } else {
            decl.name.map_or(decl.span, |name| name.span)
        };
        let target = match decl.slots {
            Slots::Value => ExportTarget::value(symbol, target_span),
            Slots::Type => ExportTarget::ty(symbol, target_span),
            Slots::Both => ExportTarget::both(symbol, target_span),
        };
        match (decl.export, decl.name) {
            (ExportModifier::Export, Some(name)) => self.export_named(&name.name, target),
            (ExportModifier::ExportDefault, _) => self.export_default(target),
            _ => {}
        }
    }

    fn simple(
        &mut self,
        scope: ScopeId,
        name: &Ident,
        kind: SymbolKind,
        slots: Slots,
        export: Option<ExportShape>,
        decl_node: Option<NodeId>,
    ) -> SymbolId {
        let symbol = self.declare(scope, name, kind, slots, decl_node, export.is_some());
        if let Some(shape) = export {
            let span = name.span;
            let target = match shape {
                ExportShape::Value => ExportTarget::value(symbol, span),
                ExportShape::Type => ExportTarget::ty(symbol, span),
                ExportShape::TypeOnly => ExportTarget::type_only(symbol, span),
                ExportShape::Both => ExportTarget::both(symbol, span),
            };
            self.export_named(&name.name, target);
        }
        symbol
    }

    fn class_member(&mut self, scope: ScopeId, member: &ClassMember) {
        match member {
            ClassMember::Field { name, .. } => {
                self.member(scope, name, SymbolKind::Variable(VariableKind::Const));
            }
            ClassMember::Method { name, .. }
            | ClassMember::Getter { name, .. }
            | ClassMember::Setter { name, .. } => {
                self.member(scope, name, SymbolKind::Function);
            }
            ClassMember::Constructor { .. } | ClassMember::StaticBlock { .. } => {}
        }
    }

    fn member(&mut self, scope: ScopeId, name: &Ident, kind: SymbolKind) {
        if name.name.is_empty() || !existing_symbols(self.symbols, scope, &name.name).is_empty() {
            return;
        }
        let symbol = self.new_symbol(&name.name, kind, name.span, None, false);
        self.symbols.bind_value(scope, name.name.clone(), symbol);
    }

    fn enum_decl(
        &mut self,
        scope: ScopeId,
        enumeration: &EnumDeclaration,
        decl_node: Option<NodeId>,
        module_level: bool,
    ) {
        let symbol = self.declare(
            scope,
            &enumeration.name,
            SymbolKind::Enum,
            Slots::Both,
            decl_node,
            enumeration.is_export,
        );
        let enum_scope = ensure_namespace_scope(self.symbols, symbol, scope);
        let names: Vec<&Ident> = match &enumeration.body {
            EnumBody::Constant(members) => members.iter().map(|member| &member.name).collect(),
            EnumBody::Tagged(members) => members.iter().map(|member| &member.name).collect(),
        };
        for name in names {
            self.declare(
                enum_scope,
                name,
                SymbolKind::EnumMember,
                Slots::Both,
                None,
                false,
            );
        }
        self.export_if(
            module_level && enumeration.is_export,
            &enumeration.name,
            ExportTarget::both(symbol, enumeration.name.span),
        );
    }

    fn namespace(
        &mut self,
        scope: ScopeId,
        namespace: &NamespaceDeclaration,
        decl_node: Option<NodeId>,
        module_level: bool,
    ) {
        let Some(first) = namespace.name.parts.first() else {
            return;
        };
        let mut current = scope;
        let mut first_symbol = None;
        for (index, part) in namespace.name.parts.iter().enumerate() {
            let symbol = self.declare(
                current,
                part,
                SymbolKind::Namespace,
                Slots::Both,
                decl_node,
                namespace.is_export,
            );
            if index == 0 {
                first_symbol = Some(symbol);
            }
            current = ensure_namespace_scope(self.symbols, symbol, current);
        }
        for item in &namespace.items {
            if let NamespaceItem::Statement(statement) = item {
                self.statement(current, statement, false);
            }
        }
        if let Some(symbol) = first_symbol {
            self.export_if(
                module_level && namespace.is_export,
                first,
                ExportTarget::both(symbol, first.span),
            );
        }
    }

    fn declare(
        &mut self,
        scope: ScopeId,
        name: &Ident,
        kind: SymbolKind,
        slots: Slots,
        decl_node: Option<NodeId>,
        is_exported: bool,
    ) -> SymbolId {
        let spec = DeclareSpec {
            scope,
            name,
            kind,
            slots,
            decl_node,
            is_exported,
        };
        declare_in_scope(self.symbols, self.diagnostics, self.module, spec)
    }

    fn new_symbol(
        &mut self,
        name: &str,
        kind: SymbolKind,
        span: Span,
        decl_node: Option<NodeId>,
        is_exported: bool,
    ) -> SymbolId {
        self.symbols
            .add_symbol(name, kind, self.module, span, decl_node, is_exported)
    }

    fn export_if(&mut self, should_export: bool, name: &Ident, target: ExportTarget) {
        if should_export {
            self.export_named(&name.name, target);
        }
    }

    fn export_named(&mut self, name: &str, target: ExportTarget) {
        record_named_export(self.symbols, self.diagnostics, self.module, name, target);
    }

    fn export_default(&mut self, target: ExportTarget) {
        record_default_export(self.symbols, self.diagnostics, self.module, target);
    }
}

/// Context shared by every binding introduced through a binding pattern.
#[derive(Copy, Clone)]
pub(crate) struct BindingDecl {
    pub module: ModuleId,
    pub kind: SymbolKind,
    pub decl_node: Option<NodeId>,
    pub is_exported: bool,
}

/// Declares a `type Name = ...` alias in `scope`.
pub(crate) fn declare_type_alias(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    module: ModuleId,
    scope: ScopeId,
    name: &Ident,
    is_exported: bool,
    decl_node: Option<NodeId>,
) -> SymbolId {
    let spec = DeclareSpec {
        scope,
        name,
        kind: SymbolKind::TypeAlias,
        slots: Slots::Type,
        decl_node,
        is_exported,
    };
    declare_in_scope(symbols, diagnostics, module, spec)
}

/// Declares all names bound by `pattern` in `scope`.
pub(crate) fn declare_binding_pattern(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    scope: ScopeId,
    pattern: &BindingPattern,
    decl: BindingDecl,
) -> Vec<(String, SymbolId, Span)> {
    let mut bindings = Vec::new();
    declare_pattern_into(symbols, diagnostics, scope, pattern, decl, &mut bindings);
    bindings
}

fn declare_pattern_into(
    symbols: &mut SymbolTable,
    diagnostics: &mut DiagnosticBag,
    scope: ScopeId,
    pattern: &BindingPattern,
    decl: BindingDecl,
    bindings: &mut Vec<(String, SymbolId, Span)>,
) {
    match pattern {
        BindingPattern::Ident { name, span, .. } => {
            if name.name.is_empty() {
                return;
            }
            if let Some(existing) = symbols.lookup_value_in_scope(scope, &name.name) {
                let previous_span = symbols.symbol(existing).decl_span;
                duplicate_declaration(diagnostics, &name.name, name.span, previous_span);
                return;
            }
            let symbol = symbols.add_symbol(
                name.name.clone(),
                decl.kind,
                decl.module,
                name.span,
                decl.decl_node,
                decl.is_exported,
            );
            symbols.bind_value(scope, name.name.clone(), symbol);
            bindings.push((name.name.clone(), symbol, *span));
        }
        BindingPattern::Array { elements, rest, .. } => {
            for element in elements.iter().flatten() {
                declare_pattern_into(symbols, diagnostics, scope, element, decl, bindings);
            }
            if let Some(rest) = rest {
                declare_pattern_into(symbols, diagnostics, scope, rest, decl, bindings);
            }
        }
    }
}
