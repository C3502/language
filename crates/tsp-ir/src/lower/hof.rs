//! Inline lowering of eager `Array` / `ReadonlyArray` higher-order methods
//! whose callback participates in the algebraic-effect state machine.
//!
//! Input: a fully lowered program whose effectful functions have already been
//! coloured (and user-defined higher-order functions specialized).
//! Output: every effectful `items.map(cb)`-style call is replaced by an inline
//! suspendable index loop expressed in Core IR, so both backends step the
//! callback through the same effect state machine as any other call and no
//! runtime helper or backend-specific interception is needed.

use crate::ir::function_local_bound;
use crate::lower::mut_visit::walk_stmts_mut;
use crate::lower::prelude::*;
use crate::lower::Lowerer;

/// Eager stdlib array combinators that are rewritten into inline loops when
/// their callback is an effect stepper.
pub(crate) const EAGER_HOF_METHODS: [&str; 10] = [
    "map",
    "filter",
    "forEach",
    "reduce",
    "reduceRight",
    "some",
    "every",
    "find",
    "findIndex",
    "flatMap",
];

/// Whether `method` names one of the eager array combinators.
pub(crate) fn is_eager_hof(method: &str) -> bool {
    EAGER_HOF_METHODS.contains(&method)
}

impl Lowerer<'_> {
    /// Whether `arg` evaluates to a function value emitted as an effect
    /// stepper. Closure literals and function references inspect the callee
    /// directly; a parameter local counts when the enclosing function is an
    /// on-demand specialization whose matching parameter received an
    /// effectful callback.
    pub(crate) fn effectful_callback_arg(
        &self,
        arg: &CoreExpr,
        effectful_locals: &HashSet<LocalId>,
    ) -> bool {
        match &arg.kind {
            CoreExprKind::MakeClosure { func, .. } | CoreExprKind::FuncRef(func) => self
                .program
                .function(*func)
                .is_some_and(|function| function.effectful),
            CoreExprKind::Local(local) => effectful_locals.contains(local),
            _ => false,
        }
    }

    /// Rewrites all eager array HOF calls with effectful callbacks into
    /// inline suspendable loops. Runs after on-demand specialization so the
    /// effectful-callback predicate sees the final function colours.
    pub(crate) fn inline_effectful_hofs(&mut self) {
        for index in 0..self.program.functions.len() {
            if self.program.functions[index].is_macro {
                continue;
            }
            let mut bound = function_local_bound(&self.program.functions[index]);
            let locals = self.effectful_param_locals(self.program.functions[index].id);
            let mut body = std::mem::take(&mut self.program.functions[index].body);
            self.rewrite_hof_stmts(&mut body, &locals, &mut bound);
            self.program.functions[index].body = body;
        }

        let mut modules = std::mem::take(&mut self.program.modules);
        for module in &mut modules {
            let mut stmts = std::mem::take(&mut module.init_stmts);
            let mut bound = 0usize;
            self.rewrite_hof_stmts(&mut stmts, &HashSet::new(), &mut bound);
            module.init_stmts = stmts;
        }
        self.program.modules = modules;

        let mut globals = std::mem::take(&mut self.program.globals);
        for global in &mut globals {
            let Some(init) = &mut global.init else {
                continue;
            };
            let mut bound = 0usize;
            self.rewrite_hof_expr(init, &HashSet::new(), &mut bound);
        }
        self.program.globals = globals;
    }

    fn rewrite_hof_stmts(
        &mut self,
        stmts: &mut [CoreStmt],
        effectful_locals: &HashSet<LocalId>,
        next_local: &mut usize,
    ) {
        let mut callback = |expr: &mut CoreExpr| {
            self.rewrite_hof_expr(expr, effectful_locals, next_local);
        };
        walk_stmts_mut(stmts, &mut callback);
    }

    fn rewrite_hof_expr(
        &mut self,
        expr: &mut CoreExpr,
        effectful_locals: &HashSet<LocalId>,
        next_local: &mut usize,
    ) {
        let eligible = match &expr.kind {
            CoreExprKind::CallMethod {
                method,
                optional,
                args,
                ..
            } => {
                !*optional
                    && is_eager_hof(method)
                    && args
                        .first()
                        .is_some_and(|arg| self.effectful_callback_arg(arg, effectful_locals))
            }
            _ => false,
        };
        if !eligible {
            return;
        }
        let ty = expr.ty;
        let span = expr.span;
        let placeholder = CoreExpr::undefined(ty, span);
        let old = std::mem::replace(expr, placeholder);
        let CoreExprKind::CallMethod {
            object,
            method,
            args,
            ..
        } = old.kind
        else {
            unreachable!("eligibility check matched a method call");
        };
        *expr = self.build_hof_block(ty, span, *object, &method, args, next_local);
    }

    fn build_hof_block(
        &mut self,
        ty: TypeId,
        span: Span,
        object: CoreExpr,
        method: &str,
        args: Vec<CoreExpr>,
        next_local: &mut usize,
    ) -> CoreExpr {
        let int_ty = self.int_type();
        let bool_ty = self.bool_type();
        let unknown = TypeId::UNKNOWN;

        let lref = |id: LocalId| CoreExpr {
            kind: CoreExprKind::Local(id),
            ty: unknown,
            span,
        };
        let int = |value: i64| CoreExpr::int(value, int_ty, span);
        let boolean = |value: bool| CoreExpr::boolean(value, bool_ty, span);
        let add = |left: CoreExpr, right: CoreExpr| CoreExpr {
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::IntAdd,
                left: Box::new(left),
                right: Box::new(right),
            },
            ty: int_ty,
            span,
        };
        let sub = |left: CoreExpr, right: CoreExpr| CoreExpr {
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::IntSub,
                left: Box::new(left),
                right: Box::new(right),
            },
            ty: int_ty,
            span,
        };
        let compare = |op: CoreBinaryOp, left: CoreExpr, right: CoreExpr| CoreExpr {
            kind: CoreExprKind::Binary {
                op,
                left: Box::new(left),
                right: Box::new(right),
            },
            ty: bool_ty,
            span,
        };
        let index_get = |container: LocalId, index: LocalId, elem_ty: TypeId| CoreExpr {
            kind: CoreExprKind::IndexGet {
                object: Box::new(lref(container)),
                index: Box::new(lref(index)),
                optional: false,
            },
            ty: elem_ty,
            span,
        };
        let push = |container: LocalId, value: CoreExpr| CoreExpr {
            kind: CoreExprKind::CallMethod {
                object: Box::new(lref(container)),
                method: "push".to_string(),
                optional: false,
                args: vec![value],
            },
            ty: unknown,
            span,
        };

        let mut alloc = || {
            let id = LocalId(*next_local as u32);
            *next_local += 1;
            id
        };
        let let_local =
            |local: LocalId, name: &str, mutable: bool, ty: TypeId, init: Option<CoreExpr>| {
                CoreStmt::Let {
                    local,
                    name: name.to_string(),
                    mutable,
                    ty,
                    init,
                }
            };

        let mut stmts: Vec<CoreStmt> = Vec::new();

        let recv = alloc();
        stmts.push(let_local(recv, "$hof_recv", false, unknown, Some(object)));

        let mut arg_iter = args.into_iter();
        let callback_expr = arg_iter
            .next()
            .expect("eager HOF eligibility requires a callback argument");
        let mut rest: Vec<CoreExpr> = arg_iter.collect();
        if method != "reduce" && method != "reduceRight" {
            // Extra arguments (for example `thisArg`) have no meaning once the
            // combinator is inlined, but must still be evaluated for effects.
            for extra in rest.drain(..) {
                stmts.push(CoreStmt::Expr(extra));
            }
        }

        let cb = alloc();
        stmts.push(let_local(
            cb,
            "$hof_cb",
            false,
            unknown,
            Some(callback_expr),
        ));

        let len = alloc();
        stmts.push(let_local(
            len,
            "$hof_len",
            false,
            int_ty,
            Some(CoreExpr {
                kind: CoreExprKind::MemberGet {
                    object: Box::new(lref(recv)),
                    member: "length".to_string(),
                    optional: false,
                },
                ty: int_ty,
                span,
            }),
        ));

        let call_callback = |callback_args: Vec<CoreExpr>| CoreExpr {
            kind: CoreExprKind::CallEffect {
                callee: Box::new(lref(cb)),
                args: callback_args,
                capabilities: Vec::new(),
            },
            ty: unknown,
            span,
        };

        let tail = match method {
            "map" | "filter" | "flatMap" => {
                let result = alloc();
                stmts.push(let_local(
                    result,
                    "$hof_result",
                    true,
                    ty,
                    Some(CoreExpr {
                        kind: CoreExprKind::MakeArray(Vec::new()),
                        ty,
                        span,
                    }),
                ));
                let idx = alloc();
                stmts.push(let_local(idx, "$hof_i", true, int_ty, Some(int(0))));
                let item = alloc();
                let value = alloc();
                let loop_id = self.new_loop_id();
                let mut body: Vec<CoreStmt> = vec![
                    let_local(
                        item,
                        "$hof_item",
                        false,
                        unknown,
                        Some(index_get(recv, idx, unknown)),
                    ),
                    let_local(
                        value,
                        "$hof_value",
                        false,
                        unknown,
                        Some(call_callback(vec![lref(item), lref(idx), lref(recv)])),
                    ),
                ];
                match method {
                    "map" => body.push(CoreStmt::Expr(push(result, lref(value)))),
                    "filter" => body.push(CoreStmt::If {
                        cond: lref(value),
                        then_branch: vec![CoreStmt::Expr(push(result, lref(item)))],
                        else_branch: Vec::new(),
                    }),
                    _ /* flatMap */ => {
                        let inner_len = alloc();
                        let j = alloc();
                        let inner_loop_id = self.new_loop_id();
                        body.push(CoreStmt::If {
                            cond: CoreExpr {
                                kind: CoreExprKind::IsArray(Box::new(lref(value))),
                                ty: bool_ty,
                                span,
                            },
                            then_branch: vec![
                                let_local(
                                    inner_len,
                                    "$hof_inner_len",
                                    false,
                                    int_ty,
                                    Some(CoreExpr {
                                        kind: CoreExprKind::MemberGet {
                                            object: Box::new(lref(value)),
                                            member: "length".to_string(),
                                            optional: false,
                                        },
                                        ty: int_ty,
                                        span,
                                    }),
                                ),
                                let_local(j, "$hof_j", true, int_ty, Some(int(0))),
                                CoreStmt::Loop {
                                    id: inner_loop_id,
                                    cond: Some(compare(
                                        CoreBinaryOp::Lt,
                                        lref(j),
                                        lref(inner_len),
                                    )),
                                    body: vec![
                                        CoreStmt::Expr(push(
                                            result,
                                            index_get(value, j, unknown),
                                        )),
                                        CoreStmt::Assign {
                                            target: CoreTarget::Local(j),
                                            value: add(lref(j), int(1)),
                                        },
                                    ],
                                    step: Vec::new(),
                                },
                            ],
                            else_branch: vec![CoreStmt::Expr(push(result, lref(value)))],
                        });
                    }
                }
                body.push(CoreStmt::Assign {
                    target: CoreTarget::Local(idx),
                    value: add(lref(idx), int(1)),
                });
                stmts.push(CoreStmt::Loop {
                    id: loop_id,
                    cond: Some(compare(CoreBinaryOp::Lt, lref(idx), lref(len))),
                    body,
                    step: Vec::new(),
                });
                lref(result)
            }
            "forEach" => {
                let idx = alloc();
                stmts.push(let_local(idx, "$hof_i", true, int_ty, Some(int(0))));
                let item = alloc();
                let loop_id = self.new_loop_id();
                let body = vec![
                    let_local(
                        item,
                        "$hof_item",
                        false,
                        unknown,
                        Some(index_get(recv, idx, unknown)),
                    ),
                    CoreStmt::Expr(call_callback(vec![lref(item), lref(idx), lref(recv)])),
                    CoreStmt::Assign {
                        target: CoreTarget::Local(idx),
                        value: add(lref(idx), int(1)),
                    },
                ];
                stmts.push(CoreStmt::Loop {
                    id: loop_id,
                    cond: Some(compare(CoreBinaryOp::Lt, lref(idx), lref(len))),
                    body,
                    step: Vec::new(),
                });
                CoreExpr::undefined(ty, span)
            }
            "some" | "every" | "find" | "findIndex" => {
                let result = alloc();
                let initial = match method {
                    "some" => boolean(false),
                    "every" => boolean(true),
                    "find" => CoreExpr::undefined(ty, span),
                    _ => int(-1),
                };
                stmts.push(let_local(result, "$hof_result", true, ty, Some(initial)));
                let idx = alloc();
                stmts.push(let_local(idx, "$hof_i", true, int_ty, Some(int(0))));
                let item = alloc();
                let value = alloc();
                let loop_id = self.new_loop_id();
                let (test, outcome) = match method {
                    "some" => (lref(value), boolean(true)),
                    "every" => (
                        CoreExpr {
                            kind: CoreExprKind::Unary {
                                op: CoreUnaryOp::BoolNot,
                                operand: Box::new(lref(value)),
                            },
                            ty: bool_ty,
                            span,
                        },
                        boolean(false),
                    ),
                    "find" => (lref(value), lref(item)),
                    _ /* findIndex */ => (lref(value), lref(idx)),
                };
                let body = vec![
                    let_local(
                        item,
                        "$hof_item",
                        false,
                        unknown,
                        Some(index_get(recv, idx, unknown)),
                    ),
                    let_local(
                        value,
                        "$hof_value",
                        false,
                        unknown,
                        Some(call_callback(vec![lref(item), lref(idx), lref(recv)])),
                    ),
                    CoreStmt::If {
                        cond: test,
                        then_branch: vec![
                            CoreStmt::Assign {
                                target: CoreTarget::Local(result),
                                value: outcome,
                            },
                            CoreStmt::Break(Some(loop_id)),
                        ],
                        else_branch: Vec::new(),
                    },
                    CoreStmt::Assign {
                        target: CoreTarget::Local(idx),
                        value: add(lref(idx), int(1)),
                    },
                ];
                stmts.push(CoreStmt::Loop {
                    id: loop_id,
                    cond: Some(compare(CoreBinaryOp::Lt, lref(idx), lref(len))),
                    body,
                    step: Vec::new(),
                });
                lref(result)
            }
            "reduce" | "reduceRight" => {
                let reverse = method == "reduceRight";
                let init_expr = rest.into_iter().next();
                let acc = alloc();
                let idx = alloc();
                match init_expr {
                    Some(initial) => {
                        stmts.push(let_local(acc, "$hof_acc", true, ty, Some(initial)));
                        let start = if reverse {
                            sub(lref(len), int(1))
                        } else {
                            int(0)
                        };
                        stmts.push(let_local(idx, "$hof_i", true, int_ty, Some(start)));
                    }
                    None => {
                        let first_index = if reverse {
                            sub(lref(len), int(1))
                        } else {
                            int(0)
                        };
                        let first = CoreExpr {
                            kind: CoreExprKind::IndexGet {
                                object: Box::new(lref(recv)),
                                index: Box::new(first_index),
                                optional: false,
                            },
                            ty: unknown,
                            span,
                        };
                        stmts.push(let_local(acc, "$hof_acc", true, ty, Some(first)));
                        let start = if reverse {
                            sub(lref(len), int(2))
                        } else {
                            int(1)
                        };
                        stmts.push(let_local(idx, "$hof_i", true, int_ty, Some(start)));
                        stmts.push(CoreStmt::If {
                            cond: compare(CoreBinaryOp::Eq, lref(len), int(0)),
                            then_branch: vec![CoreStmt::Trap {
                                message: "reduce of empty array without an initial value"
                                    .to_string(),
                                span,
                            }],
                            else_branch: Vec::new(),
                        });
                    }
                }
                let item = alloc();
                let loop_id = self.new_loop_id();
                let cond = if reverse {
                    compare(CoreBinaryOp::Ge, lref(idx), int(0))
                } else {
                    compare(CoreBinaryOp::Lt, lref(idx), lref(len))
                };
                let advance = if reverse {
                    sub(lref(idx), int(1))
                } else {
                    add(lref(idx), int(1))
                };
                let body = vec![
                    let_local(
                        item,
                        "$hof_item",
                        false,
                        unknown,
                        Some(index_get(recv, idx, unknown)),
                    ),
                    CoreStmt::Assign {
                        target: CoreTarget::Local(acc),
                        value: call_callback(vec![lref(acc), lref(item), lref(idx), lref(recv)]),
                    },
                    CoreStmt::Assign {
                        target: CoreTarget::Local(idx),
                        value: advance,
                    },
                ];
                stmts.push(CoreStmt::Loop {
                    id: loop_id,
                    cond: Some(cond),
                    body,
                    step: Vec::new(),
                });
                lref(acc)
            }
            _ => unreachable!("eager HOF method set is exhaustive"),
        };

        CoreExpr {
            kind: CoreExprKind::BlockExpr {
                stmts,
                tail: Box::new(tail),
            },
            ty,
            span,
        }
    }
}
