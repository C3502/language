//! Statement lowering: surface statements -> the ten core statements.
//!
//! Input: an analyzed AST statement plus the active [`FnCtx`].
//! Output: a sequence of [`CoreStmt`] values in which `using`, `for...of`,
//! `for...in`, `do...while`, multi-catch, and array destructuring have been
//! desugared into explicit control flow.

use super::prelude::*;
use super::{FnCtx, LoopFrame, Lowerer, TailMode};

impl Lowerer<'_> {
    /// Lowers one statement into zero or more core statements.
    pub(crate) fn lower_stmt(&mut self, ctx: &mut FnCtx, statement: &Statement) -> Vec<CoreStmt> {
        match &statement.kind {
            StmtKind::Block(block) => {
                ctx.push_scope();
                let stmts = self.lower_block(ctx, block, TailMode::Discard);
                ctx.pop_scope();
                vec![CoreStmt::Block(stmts)]
            }
            StmtKind::Variable(variable) => {
                if let Some(injected) = self.lower_injected_binding(ctx, statement, variable) {
                    return injected;
                }
                let mut out = Vec::new();
                let bound = self.lower_variable_binding(
                    ctx,
                    variable.kind,
                    &variable.pattern,
                    variable.default.as_deref(),
                    &variable.span,
                    &mut out,
                );
                if variable.kind == VariableKind::Using {
                    if let Some(bound) = bound {
                        out.push(CoreStmt::Try {
                            body: Vec::new(),
                            catch_local: None,
                            catch_body: Vec::new(),
                            finally_body: vec![self.dispose_stmt(
                                bound,
                                variable.is_await,
                                variable.span,
                            )],
                            disposal: true,
                            effect: None,
                        });
                    }
                }
                out
            }
            StmtKind::TypeAlias(_) => Vec::new(),
            StmtKind::If(if_stmt) => {
                let cond = self.lower_expr(ctx, &if_stmt.condition);
                ctx.push_scope();
                let then_branch = self.lower_stmt(ctx, &if_stmt.then_branch);
                ctx.pop_scope();
                let else_branch = match &if_stmt.else_branch {
                    Some(branch) => {
                        ctx.push_scope();
                        let stmts = self.lower_stmt(ctx, branch);
                        ctx.pop_scope();
                        stmts
                    }
                    None => Vec::new(),
                };
                vec![CoreStmt::If {
                    cond,
                    then_branch,
                    else_branch,
                }]
            }
            StmtKind::While(while_stmt) => {
                let id = self.new_loop_id();
                ctx.loops.push(LoopFrame {
                    id,
                    label: while_stmt.label.as_ref().map(|label| label.name.clone()),
                });
                ctx.loop_nodes.insert(statement.id, id);
                let cond = self.lower_expr(ctx, &while_stmt.condition);
                ctx.push_scope();
                let body = self.lower_stmt(ctx, &while_stmt.body);
                ctx.pop_scope();
                ctx.loops.pop();
                vec![CoreStmt::Loop {
                    id,
                    cond: Some(cond),
                    body,
                    step: Vec::new(),
                }]
            }
            StmtKind::DoWhile(do_while) => {
                let id = self.new_loop_id();
                ctx.loops.push(LoopFrame {
                    id,
                    label: do_while.label.as_ref().map(|label| label.name.clone()),
                });
                ctx.loop_nodes.insert(statement.id, id);
                ctx.push_scope();
                let body = self.lower_stmt(ctx, &do_while.body);
                ctx.pop_scope();
                let condition = self.lower_expr(ctx, &do_while.condition);
                ctx.loops.pop();
                // `continue` must re-check the condition, so the exit test lives
                // in the loop step rather than in the loop header.
                let exit = CoreStmt::If {
                    cond: CoreExpr {
                        kind: CoreExprKind::Unary {
                            op: crate::ir::CoreUnaryOp::BoolNot,
                            operand: Box::new(condition),
                        },
                        ty: self.bool_type(),
                        span: do_while.condition.span,
                    },
                    then_branch: vec![CoreStmt::Break(Some(id))],
                    else_branch: Vec::new(),
                };
                vec![CoreStmt::Loop {
                    id,
                    cond: None,
                    body,
                    step: vec![exit],
                }]
            }
            StmtKind::For(for_stmt) => {
                ctx.push_scope();
                let mut out = Vec::new();
                let mut init_using = None;
                let mut per_iteration = None;
                if let Some(init) = &for_stmt.init {
                    match init.as_ref() {
                        ForTarget::Variable(variable) => {
                            if variable.kind == VariableKind::Let {
                                if let BindingPattern::Ident { name, .. } = &variable.pattern {
                                    let symbol = self.symbol_at_span(ctx.module, name.span);
                                    let init = variable
                                        .default
                                        .as_deref()
                                        .map(|expr| self.lower_expr(ctx, expr));
                                    let carrier = ctx.new_local();
                                    if let Some(symbol) = symbol {
                                        ctx.locals.insert(symbol, carrier);
                                        ctx.bind_name(name.name.clone(), symbol);
                                    }
                                    let ty = symbol
                                        .and_then(|symbol| self.model.type_of_symbol(symbol))
                                        .or_else(|| init.as_ref().map(|expr| expr.ty))
                                        .unwrap_or(TypeId::UNKNOWN);
                                    out.push(CoreStmt::Let {
                                        local: carrier,
                                        name: name.name.clone(),
                                        mutable: true,
                                        ty,
                                        init,
                                    });
                                    per_iteration = symbol.map(|symbol| {
                                        (symbol, name.name.clone(), carrier, ty, name.span)
                                    });
                                } else {
                                    self.lower_variable_binding(
                                        ctx,
                                        variable.kind,
                                        &variable.pattern,
                                        variable.default.as_deref(),
                                        &variable.span,
                                        &mut out,
                                    );
                                }
                            } else {
                                let bound = self.lower_variable_binding(
                                    ctx,
                                    variable.kind,
                                    &variable.pattern,
                                    variable.default.as_deref(),
                                    &variable.span,
                                    &mut out,
                                );
                                if variable.kind == VariableKind::Using {
                                    if let Some(bound) = bound {
                                        init_using =
                                            Some((bound, variable.is_await, variable.span));
                                    }
                                }
                            }
                        }
                        ForTarget::Expr(expr) => {
                            out.push(CoreStmt::Expr(self.lower_expr(ctx, expr)));
                        }
                    }
                }
                let id = self.new_loop_id();
                ctx.loops.push(LoopFrame {
                    id,
                    label: for_stmt.label.as_ref().map(|label| label.name.clone()),
                });
                ctx.loop_nodes.insert(statement.id, id);
                let has_per_iteration = per_iteration.is_some();
                let (cond, body, step) =
                    if let Some((symbol, name, carrier, ty, span)) = per_iteration {
                        let iteration = ctx.new_local();
                        ctx.locals.insert(symbol, iteration);
                        let cond = for_stmt
                            .condition
                            .as_ref()
                            .map(|cond| self.lower_expr(ctx, cond));
                        ctx.push_scope();
                        let mut body = vec![CoreStmt::Let {
                            local: iteration,
                            name,
                            mutable: true,
                            ty,
                            init: Some(CoreExpr {
                                kind: CoreExprKind::Local(carrier),
                                ty,
                                span,
                            }),
                        }];
                        if let Some(cond) = cond {
                            body.push(CoreStmt::If {
                                cond: CoreExpr {
                                    kind: CoreExprKind::Unary {
                                        op: crate::ir::CoreUnaryOp::BoolNot,
                                        operand: Box::new(cond),
                                    },
                                    ty: self.bool_type(),
                                    span: for_stmt
                                        .condition
                                        .as_ref()
                                        .map(|condition| condition.span)
                                        .unwrap_or(span),
                                },
                                then_branch: vec![CoreStmt::Break(Some(id))],
                                else_branch: Vec::new(),
                            });
                        }
                        body.extend(self.lower_stmt(ctx, &for_stmt.body));
                        ctx.pop_scope();
                        ctx.locals.insert(symbol, carrier);
                        let mut step = vec![CoreStmt::Assign {
                            target: CoreTarget::Local(carrier),
                            value: CoreExpr {
                                kind: CoreExprKind::Local(iteration),
                                ty,
                                span,
                            },
                        }];
                        if let Some(update) = &for_stmt.update {
                            step.push(CoreStmt::Expr(self.lower_expr(ctx, update)));
                        }
                        (None, body, step)
                    } else {
                        let cond = for_stmt
                            .condition
                            .as_ref()
                            .map(|cond| self.lower_expr(ctx, cond));
                        ctx.push_scope();
                        let body = self.lower_stmt(ctx, &for_stmt.body);
                        ctx.pop_scope();
                        let step = match &for_stmt.update {
                            Some(update) => vec![CoreStmt::Expr(self.lower_expr(ctx, update))],
                            None => Vec::new(),
                        };
                        (cond, body, step)
                    };
                ctx.loops.pop();
                ctx.pop_scope();
                let loop_stmt = CoreStmt::Loop {
                    id,
                    cond,
                    body,
                    step,
                };
                if let Some((bound, is_await, span)) = init_using {
                    let dispose = self.dispose_stmt(bound, is_await, span);
                    out.push(CoreStmt::Try {
                        body: vec![loop_stmt],
                        catch_local: None,
                        catch_body: Vec::new(),
                        finally_body: vec![dispose],
                        disposal: true,
                        effect: None,
                    });
                } else {
                    out.push(loop_stmt);
                }
                if has_per_iteration {
                    // Keep the carrier declaration and loop together. Module
                    // initialization planning may sort top-level statements
                    // by source span; a `for (let ...)` initializer has a
                    // source span inside the loop and must not be separated
                    // from the loop it initializes.
                    vec![CoreStmt::Block(out)]
                } else {
                    out
                }
            }
            StmtKind::ForOf(for_of) => self.lower_for_of(ctx, statement.id, for_of),
            StmtKind::ForIn(for_in) => self.lower_for_in(ctx, statement.id, for_in),
            StmtKind::Throw(throw_stmt) => {
                vec![CoreStmt::Throw(self.lower_expr(ctx, &throw_stmt.value))]
            }
            StmtKind::Return(return_stmt) => {
                let value = match &return_stmt.value {
                    Some(ReturnValue::Expr(expr)) => Some(self.lower_expr(ctx, expr)),
                    Some(ReturnValue::Type(_)) | None => None,
                };
                if ctx.effect_body_depth > 0 {
                    vec![CoreStmt::Return(Some(CoreExpr {
                        kind: CoreExprKind::EffectControlValue {
                            value: value.map(Box::new),
                        },
                        ty: TypeId::UNKNOWN,
                        span: statement.span,
                    }))]
                } else {
                    vec![CoreStmt::Return(value)]
                }
            }
            StmtKind::Break(break_stmt) => vec![CoreStmt::Break(self.jump_target(
                ctx,
                statement.id,
                break_stmt.label.as_ref().map(|label| label.name.as_str()),
            ))],
            StmtKind::Continue(continue_stmt) => vec![CoreStmt::Continue(
                self.jump_target(
                    ctx,
                    statement.id,
                    continue_stmt
                        .label
                        .as_ref()
                        .map(|label| label.name.as_str()),
                ),
            )],
            StmtKind::Try(try_stmt) => self.lower_try(ctx, try_stmt),
            StmtKind::Expr { expr, .. } => {
                vec![CoreStmt::Expr(self.lower_expr(ctx, expr))]
            }
            StmtKind::Decl(_) => Vec::new(),
        }
    }
}

mod blocks;
mod errors;
mod loops;
