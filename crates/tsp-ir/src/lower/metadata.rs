//! Module globals, module initialization, and import/export metadata.
//!
//! Input: the analyzed semantic model and lowering state held by [`Lowerer`].
//! Output: desugared Core IR declarations, expressions, or statements.

use super::prelude::*;
use super::{FnCtx, Lowerer};

impl Lowerer<'_> {
    pub(crate) fn lower_module_globals_and_init(&mut self, module: &LoadedModule) {
        let mut ctx = FnCtx::new(module.id, None);
        let mut init_stmts = Vec::new();
        let mut module_usings: Vec<(GlobalId, bool, Span)> = Vec::new();
        for item in &module.ast.items {
            if let ModuleItem::Statement(statement) = item {
                self.lower_module_statement(
                    &mut ctx,
                    &mut init_stmts,
                    &mut module_usings,
                    statement,
                );
            }
        }
        if !module_usings.is_empty() {
            let mut finally_body = Vec::new();
            for (global, is_await, span) in module_usings.into_iter().rev() {
                let read = CoreExpr {
                    kind: CoreExprKind::Global(global),
                    ty: TypeId::UNKNOWN,
                    span,
                };
                finally_body.push(self.dispose_stmt(read, is_await, span));
            }
            init_stmts = vec![CoreStmt::Try {
                body: init_stmts,
                catch_local: None,
                catch_body: Vec::new(),
                finally_body,
            }];
        }
        if let Some(index) = self.module_index(module.id) {
            self.program.modules[index].init_stmts = init_stmts;
        }
    }

    pub(crate) fn lower_module_statement(
        &mut self,
        ctx: &mut FnCtx,
        init_stmts: &mut Vec<CoreStmt>,
        module_usings: &mut Vec<(GlobalId, bool, Span)>,
        statement: &Statement,
    ) {
        match &statement.kind {
            StmtKind::Variable(variable) => {
                let init_value = variable
                    .default
                    .as_ref()
                    .map(|expr| self.lower_expr(ctx, expr));
                match &variable.pattern {
                    BindingPattern::Ident { name, .. } => {
                        if let Some(symbol) = self.symbol_at_span(ctx.module, name.span) {
                            if let Some(global) = self.global_ids.get(&symbol).copied() {
                                if let Some(core) = self.program.globals.get_mut(global.0 as usize)
                                {
                                    core.init = Some(init_value.clone().unwrap_or_else(|| {
                                        CoreExpr::undefined(TypeId::UNKNOWN, name.span)
                                    }));
                                }
                                if variable.kind == VariableKind::Using {
                                    module_usings.push((global, variable.is_await, variable.span));
                                }
                            }
                        }
                    }
                    BindingPattern::Array { .. } => {
                        let value = init_value
                            .unwrap_or_else(|| CoreExpr::undefined(TypeId::UNKNOWN, variable.span));
                        self.lower_binding_pattern_to_globals(ctx, &variable.pattern, value);
                    }
                }
            }
            StmtKind::Expr { expr, .. } => {
                let stmts = self.lower_expr_statement(ctx, expr);
                init_stmts.extend(stmts);
            }
            StmtKind::If(_)
            | StmtKind::While(_)
            | StmtKind::DoWhile(_)
            | StmtKind::For(_)
            | StmtKind::ForIn(_)
            | StmtKind::ForOf(_)
            | StmtKind::Try(_)
            | StmtKind::Break(_)
            | StmtKind::Continue(_)
            | StmtKind::Return(_)
            | StmtKind::Block(_) => {
                let stmts = self.lower_stmt(ctx, statement);
                init_stmts.extend(stmts);
            }
            StmtKind::Decl(declaration) => {
                if let AstDeclaration::Namespace(namespace) = declaration.as_ref() {
                    for item in &namespace.items {
                        if let NamespaceItem::Statement(inner) = item {
                            self.lower_module_statement(ctx, init_stmts, module_usings, inner);
                        }
                    }
                }
            }
            StmtKind::TypeAlias(_) => {}
        }
    }

    pub(crate) fn fill_module_metadata(&mut self, modules: &[&LoadedModule]) {
        for &module in modules {
            let Some(index) = self.module_index(module.id) else {
                continue;
            };
            let mut imports = Vec::new();
            let mut exports = Vec::new();
            for item in &module.ast.items {
                match item {
                    ModuleItem::Import(declaration) => {
                        let mut names = Vec::new();
                        let mut is_type_only = declaration.is_type_only;
                        if let Some(clause) = &declaration.clause {
                            if let Some(default) = &clause.default {
                                names.push(default.name.clone());
                                is_type_only = false;
                            }
                            if let Some(namespace) = &clause.namespace {
                                names.push(namespace.name.clone());
                                is_type_only = false;
                            }
                            if let Some(specifiers) = &clause.named {
                                for specifier in specifiers {
                                    let name = specifier
                                        .alias
                                        .as_ref()
                                        .unwrap_or(&specifier.name)
                                        .name
                                        .clone();
                                    names.push(name);
                                    if !specifier.is_type_only {
                                        is_type_only = false;
                                    }
                                }
                            }
                        }
                        imports.push(CoreImport {
                            source: declaration.source.clone(),
                            module: self
                                .model
                                .modules()
                                .resolve_specifier(module.id, &declaration.source),
                            names,
                            is_type_only,
                        });
                    }
                    ModuleItem::Export(declaration) => {
                        if let tsp_syntax::ast::ExportKind::Named(specifiers, _) = &declaration.kind
                        {
                            for specifier in specifiers {
                                exports.push(CoreExport {
                                    name: specifier.name.name.clone(),
                                    is_type_only: declaration.is_type_only
                                        || specifier.is_type_only,
                                    symbol: self
                                        .value_symbol_named(module.id, &specifier.name.name),
                                });
                            }
                        }
                    }
                    _ => {}
                }
            }
            if let Some(module_exports) = self.model.symbols().module_exports(module.id) {
                for (name, target) in &module_exports.named {
                    if exports.iter().any(|export| export.name == *name) {
                        continue;
                    }
                    exports.push(CoreExport {
                        name: name.clone(),
                        is_type_only: target.is_type_only,
                        symbol: target.value.or(target.ty),
                    });
                }
                if let Some(ExportTarget { value, ty, .. }) = module_exports.default {
                    exports.push(CoreExport {
                        name: "default".to_string(),
                        is_type_only: false,
                        symbol: value.or(ty),
                    });
                }
            }
            let core = &mut self.program.modules[index];
            core.imports = imports;
            core.exports = exports;
        }
    }
}
