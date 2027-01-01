//! Module globals, module initialization, and import/export metadata.
//!
//! Input: the analyzed semantic model and lowering state held by [`Lowerer`].
//! Output: desugared Core IR declarations, expressions, or statements.

use super::prelude::*;
use super::{FnCtx, Lowerer};

impl Lowerer<'_> {
    pub(crate) fn lower_module_globals_and_init(&mut self, module: &LoadedModule) {
        let mut ctx = FnCtx::new(module.id, None);
        let ordered = !self.for_expansion
            && module.ast.items.iter().any(|item| {
                matches!(
                    item,
                    ModuleItem::Statement(statement)
                        if has_module_using(statement) || has_module_array_pattern(statement)
                )
            });
        let mut init = ModuleInit {
            ordered,
            ..ModuleInit::default()
        };
        for item in &module.ast.items {
            match item {
                ModuleItem::Statement(statement) => {
                    self.lower_module_statement(&mut ctx, &mut init, statement)
                }
                ModuleItem::ExportDefault(default) => {
                    let Some(symbol) = self.symbol_at_span(module.id, default.span) else {
                        continue;
                    };
                    let Some(global) = self.global_ids.get(&symbol).copied() else {
                        continue;
                    };
                    let value = self.lower_expr(&mut ctx, &default.expr);
                    self.init_global(global, value, &mut init);
                }
                _ => {}
            }
        }
        // Protect only the suffix after each successful acquisition. A failing
        // later initializer still disposes earlier resources in reverse order.
        // Group each acquisition with its cleanup: a backend that sorts
        // module items by source span must not move a try/finally (whose
        // finally refers to the declaration span) before the acquisition.
        for (after, dispose) in init.cleanups.into_iter().rev() {
            let body = init.stmts.split_off(after);
            let acquisition = init.stmts.pop().expect("using acquisition");
            init.stmts.push(CoreStmt::Block(vec![
                acquisition,
                CoreStmt::Try {
                    body,
                    catch_local: None,
                    catch_body: Vec::new(),
                    finally_body: vec![dispose],
                    disposal: true,
                    effect: None,
                },
            ]));
        }
        if let Some(index) = self.module_index(module.id) {
            self.program.modules[index].init_stmts = init.stmts;
        }
    }

    fn lower_module_statement(
        &mut self,
        ctx: &mut FnCtx,
        init: &mut ModuleInit,
        statement: &Statement,
    ) {
        match &statement.kind {
            StmtKind::Variable(variable) => {
                let value = variable
                    .default
                    .as_ref()
                    .map(|expr| self.lower_expr(ctx, expr))
                    .unwrap_or_else(|| CoreExpr::undefined(TypeId::UNKNOWN, variable.span));
                match &variable.pattern {
                    BindingPattern::Ident { name, .. } => {
                        if let Some(global) = self
                            .symbol_at_span(ctx.module, name.span)
                            .and_then(|symbol| self.global_ids.get(&symbol).copied())
                        {
                            let value = if variable.is_await {
                                CoreExpr {
                                    span: value.span,
                                    ty: self.program.globals[global.0 as usize].ty,
                                    kind: CoreExprKind::Await(Box::new(value)),
                                }
                            } else {
                                value
                            };
                            self.init_global(global, value, init);
                            if init.ordered && variable.kind == VariableKind::Using {
                                let read = CoreExpr {
                                    kind: CoreExprKind::Global(global),
                                    ty: TypeId::UNKNOWN,
                                    span: variable.span,
                                };
                                init.cleanups.push((
                                    init.stmts.len(),
                                    self.dispose_stmt(read, variable.is_await, variable.span),
                                ));
                            }
                        }
                    }
                    BindingPattern::Array { .. } if init.ordered => {
                        self.lower_ordered_global_pattern(ctx, &variable.pattern, value, init);
                    }
                    BindingPattern::Array { .. } => {
                        self.lower_binding_pattern_to_globals(ctx, &variable.pattern, value);
                    }
                }
            }
            StmtKind::Decl(declaration) => {
                if let AstDeclaration::Namespace(namespace) = declaration.as_ref() {
                    for item in &namespace.items {
                        if let NamespaceItem::Statement(inner) = item {
                            self.lower_module_statement(ctx, init, inner);
                        }
                    }
                }
            }
            StmtKind::TypeAlias(_) => {}
            _ => init.stmts.extend(self.lower_stmt(ctx, statement)),
        }
    }

    fn init_global(&mut self, global: GlobalId, value: CoreExpr, init: &mut ModuleInit) {
        if init.ordered {
            init.stmts.push(CoreStmt::Assign {
                target: CoreTarget::Global(global),
                value,
            });
        } else {
            self.program.globals[global.0 as usize].init = Some(value);
        }
    }

    fn lower_ordered_global_pattern(
        &mut self,
        ctx: &mut FnCtx,
        pattern: &BindingPattern,
        value: CoreExpr,
        init: &mut ModuleInit,
    ) {
        // Temporaries ensure each initializer and nested destructuring read is evaluated once.
        match pattern {
            BindingPattern::Ident { name, .. } => {
                if let Some(global) = self
                    .symbol_at_span(ctx.module, name.span)
                    .and_then(|symbol| self.global_ids.get(&symbol).copied())
                {
                    self.init_global(global, value, init);
                }
            }
            BindingPattern::Array {
                elements,
                rest,
                span,
            } => {
                let local = ctx.new_local();
                let object = CoreExpr {
                    kind: CoreExprKind::Local(local),
                    ty: value.ty,
                    span: *span,
                };
                init.stmts.push(CoreStmt::Let {
                    local,
                    name: "$destructure".into(),
                    mutable: false,
                    ty: value.ty,
                    init: Some(value),
                });
                for (index, pattern) in elements
                    .iter()
                    .enumerate()
                    .filter_map(|(i, e)| e.as_ref().map(|p| (i, p)))
                {
                    let element = CoreExpr {
                        kind: CoreExprKind::IndexGet {
                            object: Box::new(object.clone()),
                            index: Box::new(CoreExpr::int(index as i64, self.int_type(), *span)),
                            optional: false,
                        },
                        ty: TypeId::UNKNOWN,
                        span: *span,
                    };
                    self.lower_ordered_global_pattern(ctx, pattern, element, init);
                }
                if let Some(rest) = rest {
                    let rest_expr = CoreExpr {
                        kind: CoreExprKind::CallMethod {
                            object: Box::new(object),
                            method: "slice".into(),
                            optional: false,
                            args: vec![CoreExpr::int(
                                elements.len() as i64,
                                self.int_type(),
                                *span,
                            )],
                        },
                        ty: TypeId::UNKNOWN,
                        span: *span,
                    };
                    self.lower_ordered_global_pattern(ctx, rest, rest_expr, init);
                }
            }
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
                        let is_type_only = declaration.is_type_only
                            || declaration.clause.as_ref().is_some_and(|clause| {
                                clause.default.is_none()
                                    && clause.namespace.is_none()
                                    && clause.named.as_ref().is_some_and(|named| {
                                        !named.is_empty()
                                            && named.iter().all(|spec| spec.is_type_only)
                                    })
                            });
                        if let Some(clause) = &declaration.clause {
                            if let Some(default) = &clause.default {
                                names.push(default.name.clone());
                            }
                            if let Some(namespace) = &clause.namespace {
                                names.push(namespace.name.clone());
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
                                }
                            }
                        }
                        let resolved = self
                            .model
                            .modules()
                            .resolve_specifier(module.id, &declaration.source);
                        imports.push(CoreImport {
                            source: declaration.source.clone(),
                            module: resolved,
                            names,
                            is_type_only,
                        });
                        if !is_type_only {
                            if let Some(declaration_module) = resolved.filter(|module_id| {
                                self.model.modules().module(*module_id).is_declaration_file
                            }) {
                                for implementation in self
                                    .model
                                    .declaration_implementation_modules(declaration_module)
                                {
                                    imports.push(CoreImport {
                                        source: self
                                            .model
                                            .modules()
                                            .module(implementation)
                                            .path
                                            .clone(),
                                        module: Some(implementation),
                                        names: Vec::new(),
                                        is_type_only: false,
                                    });
                                }
                            }
                        }
                    }
                    ModuleItem::Export(declaration) => {
                        use tsp_syntax::ast::ExportKind;
                        let (source, is_type_only) = match &declaration.kind {
                            ExportKind::Named(specifiers, Some(source)) => (
                                source,
                                declaration.is_type_only
                                    || specifiers.iter().all(|spec| spec.is_type_only),
                            ),
                            ExportKind::All(_, source) => (source, declaration.is_type_only),
                            ExportKind::Named(_, None) => continue,
                        };
                        // Re-exporting runtime bindings also initializes the source module.
                        imports.push(CoreImport {
                            source: source.clone(),
                            module: self.model.modules().resolve_specifier(module.id, source),
                            names: Vec::new(),
                            is_type_only,
                        });
                    }
                    _ => {}
                }
            }
            if let Some(module_exports) = self.model.symbols().module_exports(module.id) {
                for (name, target) in &module_exports.named {
                    exports.push(CoreExport {
                        name: name.clone(),
                        is_type_only: target.is_type_only,
                        symbol: target
                            .value
                            .or(target.ty)
                            .map(|symbol| self.implementation_symbol(symbol)),
                    });
                }
                exports.sort_by(|left, right| left.name.cmp(&right.name));
                if let Some(ExportTarget {
                    value,
                    ty,
                    is_type_only,
                    ..
                }) = module_exports.default
                {
                    exports.push(CoreExport {
                        name: "default".to_string(),
                        is_type_only,
                        symbol: value
                            .or(ty)
                            .map(|symbol| self.implementation_symbol(symbol)),
                    });
                }
            }
            let core = &mut self.program.modules[index];
            core.imports = imports;
            core.exports = exports;
        }
    }
}

#[derive(Default)]
struct ModuleInit {
    ordered: bool,
    stmts: Vec<CoreStmt>,
    cleanups: Vec<(usize, CoreStmt)>,
}

fn has_module_using(statement: &Statement) -> bool {
    match &statement.kind {
        StmtKind::Variable(variable) => variable.kind == VariableKind::Using,
        StmtKind::Decl(declaration) => match declaration.as_ref() {
            AstDeclaration::Namespace(namespace) => namespace.items.iter().any(|item| {
                matches!(item, NamespaceItem::Statement(statement) if has_module_using(statement))
            }),
            _ => false,
        },
        _ => false,
    }
}

fn has_module_array_pattern(statement: &Statement) -> bool {
    match &statement.kind {
        StmtKind::Variable(variable) => {
            matches!(variable.pattern, BindingPattern::Array { .. })
        }
        StmtKind::Decl(declaration) => match declaration.as_ref() {
            AstDeclaration::Namespace(namespace) => namespace.items.iter().any(|item| {
                matches!(
                    item,
                    NamespaceItem::Statement(statement) if has_module_array_pattern(statement)
                )
            }),
            _ => false,
        },
        _ => false,
    }
}
