//! Block, statement-list, variable binding, and pattern-binding lowering.
//!
//! Input: the active lowering state and surface AST statements.
//! Output: desugared Core IR statements for this responsibility.

use crate::lower::prelude::*;
use crate::lower::{FnCtx, Lowerer, TailMode};

impl Lowerer<'_> {
    /// Lowers a block, applying `tail` to its final expression statement.
    pub(crate) fn lower_block(
        &mut self,
        ctx: &mut FnCtx,
        block: &BlockStmt,
        tail: TailMode,
    ) -> Vec<CoreStmt> {
        self.lower_stmt_list(ctx, &block.statements, tail)
    }

    /// Lowers a statement list, wrapping any `using` binding in a `Try`.
    pub(crate) fn lower_stmt_list(
        &mut self,
        ctx: &mut FnCtx,
        statements: &[Statement],
        tail: TailMode,
    ) -> Vec<CoreStmt> {
        let mut out = Vec::new();
        let mut index = 0usize;
        while index < statements.len() {
            let statement = &statements[index];
            let is_last = index + 1 == statements.len();
            if let StmtKind::Variable(variable) = &statement.kind {
                if variable.kind == VariableKind::Using {
                    let mut bindings = Vec::new();
                    let bound = self.lower_variable_binding(
                        ctx,
                        variable.kind,
                        &variable.pattern,
                        variable.default.as_deref(),
                        &variable.span,
                        &mut bindings,
                    );
                    out.extend(bindings);
                    // Bindings are hoisted out of the protected region so a
                    // failing initializer never disposes an unregistered value.
                    let rest = self.lower_stmt_list(ctx, &statements[index + 1..], tail);
                    let mut finally_body = Vec::new();
                    if let Some(bound) = bound {
                        let dispose = self.dispose_stmt(bound, variable.is_await, variable.span);
                        finally_body.push(dispose);
                    }
                    out.push(CoreStmt::Try {
                        body: rest,
                        catch_local: None,
                        catch_body: Vec::new(),
                        finally_body,
                    });
                    return out;
                }
            }

            let mut lowered = self.lower_stmt(ctx, statement);
            if is_last && tail != TailMode::Discard {
                if let StmtKind::Expr {
                    has_semicolon: false,
                    ..
                } = &statement.kind
                {
                    if let Some(CoreStmt::Expr(expr)) = lowered.pop() {
                        lowered.push(match tail {
                            TailMode::Return => CoreStmt::Return(Some(expr)),
                            TailMode::Assign(local) => CoreStmt::Assign {
                                target: CoreTarget::Local(local),
                                value: expr,
                            },
                            TailMode::Discard => CoreStmt::Expr(expr),
                        });
                    }
                }
            }
            out.extend(lowered);
            index += 1;
        }
        out
    }

    /// Lowers an expression statement (used for module-level expressions).
    pub(crate) fn lower_expr_statement(&mut self, ctx: &mut FnCtx, expr: &Expr) -> Vec<CoreStmt> {
        vec![CoreStmt::Expr(self.lower_expr(ctx, expr))]
    }

    /// Lowers one variable binding statement and returns the bound value when
    /// the declaration is an identifier (used by `using` disposal).
    pub(crate) fn lower_variable_binding(
        &mut self,
        ctx: &mut FnCtx,
        kind: VariableKind,
        pattern: &BindingPattern,
        default: Option<&Expr>,
        span: &Span,
        out: &mut Vec<CoreStmt>,
    ) -> Option<CoreExpr> {
        let init = default.map(|expr| self.lower_expr(ctx, expr));
        match pattern {
            BindingPattern::Ident { name, .. } => {
                let symbol = self.symbol_at_span(ctx.module, name.span);
                let local = match symbol {
                    Some(symbol) => {
                        let local = ctx.alloc_symbol_local(symbol);
                        ctx.bind_name(name.name.clone(), symbol);
                        local
                    }
                    None => ctx.new_local(),
                };
                let ty = symbol
                    .and_then(|symbol| self.model.type_of_symbol(symbol))
                    .or_else(|| init.as_ref().map(|expr| expr.ty))
                    .unwrap_or(TypeId::UNKNOWN);
                let mutable = kind == VariableKind::Let;
                out.push(CoreStmt::Let {
                    local,
                    name: name.name.clone(),
                    mutable,
                    ty,
                    init,
                });
                Some(CoreExpr {
                    kind: CoreExprKind::Local(local),
                    ty,
                    span: *span,
                })
            }
            BindingPattern::Array { .. } => {
                let temp = ctx.new_local();
                let value = init.unwrap_or_else(|| CoreExpr::undefined(TypeId::UNKNOWN, *span));
                let ty = value.ty;
                out.push(CoreStmt::Let {
                    local: temp,
                    name: "$destructure".to_string(),
                    mutable: false,
                    ty,
                    init: Some(value),
                });
                let bound = CoreExpr {
                    kind: CoreExprKind::Local(temp),
                    ty,
                    span: *span,
                };
                let _ =
                    self.lower_binding_pattern(ctx, pattern, bound, kind == VariableKind::Let, out);
                None
            }
        }
    }

    /// Lowers a binding pattern into local bindings.
    ///
    /// Returns the local holding the bound value for an identifier pattern;
    /// destructuring patterns bind several locals and return `None`.
    pub(crate) fn lower_binding_pattern(
        &mut self,
        ctx: &mut FnCtx,
        pattern: &BindingPattern,
        value: CoreExpr,
        mutable: bool,
        out: &mut Vec<CoreStmt>,
    ) -> Option<CoreExpr> {
        match pattern {
            BindingPattern::Ident { name, span, .. } => {
                let symbol = self.symbol_at_span(ctx.module, name.span);
                let local = match symbol {
                    Some(symbol) => {
                        let local = ctx.alloc_symbol_local(symbol);
                        ctx.bind_name(name.name.clone(), symbol);
                        local
                    }
                    None => ctx.new_local(),
                };
                let ty = symbol
                    .and_then(|symbol| self.model.type_of_symbol(symbol))
                    .unwrap_or(value.ty);
                out.push(CoreStmt::Let {
                    local,
                    name: name.name.clone(),
                    mutable,
                    ty,
                    init: Some(value),
                });
                Some(CoreExpr {
                    kind: CoreExprKind::Local(local),
                    ty,
                    span: *span,
                })
            }
            BindingPattern::Array {
                elements,
                rest,
                span,
            } => {
                for (index, element) in elements.iter().enumerate() {
                    let Some(element) = element else {
                        continue;
                    };
                    let element_value = CoreExpr {
                        kind: CoreExprKind::IndexGet {
                            object: Box::new(value.clone()),
                            index: Box::new(CoreExpr::int(index as i64, self.int_type(), *span)),
                            optional: false,
                        },
                        ty: TypeId::UNKNOWN,
                        span: *binding_pattern_span(element),
                    };
                    let _ = self.lower_binding_pattern(ctx, element, element_value, mutable, out);
                }
                if let Some(rest) = rest {
                    let rest_value = CoreExpr {
                        kind: CoreExprKind::CallMethod {
                            object: Box::new(value),
                            method: "slice".to_string(),
                            optional: false,
                            args: vec![CoreExpr::int(
                                elements.len() as i64,
                                self.int_type(),
                                *span,
                            )],
                        },
                        ty: TypeId::UNKNOWN,
                        span: *binding_pattern_span(rest),
                    };
                    let _ = self.lower_binding_pattern(ctx, rest, rest_value, mutable, out);
                }
                None
            }
        }
    }

    /// Lowers a module-level destructuring pattern, assigning each slot to its
    /// global initializer.
    pub(crate) fn lower_binding_pattern_to_globals(
        &mut self,
        ctx: &mut FnCtx,
        pattern: &BindingPattern,
        value: CoreExpr,
    ) {
        match pattern {
            BindingPattern::Ident { name, .. } => {
                if let Some(symbol) = self.symbol_at_span(ctx.module, name.span) {
                    if let Some(global) = self.global_ids.get(&symbol).copied() {
                        if let Some(core) = self.program.globals.get_mut(global.0 as usize) {
                            core.init = Some(value);
                        }
                    }
                }
            }
            BindingPattern::Array {
                elements,
                rest,
                span,
            } => {
                for (index, element) in elements.iter().enumerate() {
                    let Some(element) = element else {
                        continue;
                    };
                    let element_value = CoreExpr {
                        kind: CoreExprKind::IndexGet {
                            object: Box::new(value.clone()),
                            index: Box::new(CoreExpr::int(index as i64, self.int_type(), *span)),
                            optional: false,
                        },
                        ty: TypeId::UNKNOWN,
                        span: *binding_pattern_span(element),
                    };
                    self.lower_binding_pattern_to_globals(ctx, element, element_value);
                }
                if let Some(rest) = rest {
                    let rest_value = CoreExpr {
                        kind: CoreExprKind::CallMethod {
                            object: Box::new(value),
                            method: "slice".to_string(),
                            optional: false,
                            args: vec![CoreExpr::int(
                                elements.len() as i64,
                                self.int_type(),
                                *span,
                            )],
                        },
                        ty: TypeId::UNKNOWN,
                        span: *binding_pattern_span(rest),
                    };
                    self.lower_binding_pattern_to_globals(ctx, rest, rest_value);
                }
            }
        }
    }

    /// Resolves the loop targeted by a `break` or `continue`.
    pub(crate) fn jump_target(
        &self,
        ctx: &FnCtx,
        statement: NodeId,
        label: Option<&str>,
    ) -> Option<LoopId> {
        if let Some(target) = self
            .model
            .analysis()
            .loop_targets
            .get(&(ctx.module, statement))
        {
            if let Some(loop_id) = ctx.loop_nodes.get(target) {
                return Some(*loop_id);
            }
        }
        if let Some(label) = label {
            if let Some(frame) = ctx
                .loops
                .iter()
                .rev()
                .find(|frame| frame.label.as_deref() == Some(label))
            {
                return Some(frame.id);
            }
        }
        ctx.loops.last().map(|frame| frame.id)
    }
}

/// Returns the span of a binding pattern.
fn binding_pattern_span(pattern: &BindingPattern) -> &Span {
    match pattern {
        BindingPattern::Ident { span, .. } | BindingPattern::Array { span, .. } => span,
    }
}
