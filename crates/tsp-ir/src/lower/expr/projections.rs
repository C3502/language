//! Runtime projections for namespaces and first-class overload sets.
//!
//! Namespace values carry identity; the nominal type determines which live
//! global or declaration a member denotes. Overload values carry a private
//! selector callable: its integer input is chosen by sema, never by inspecting
//! the runtime types of source arguments.

use crate::lower::prelude::*;
use crate::lower::{FnCtx, Lowerer};

pub(super) struct ValueCall {
    pub(super) value: CoreExpr,
    pub(super) projection: Option<usize>,
    pub(super) optional: bool,
    pub(super) args: Vec<CoreExpr>,
    pub(super) ty: TypeId,
    pub(super) span: Span,
}

impl Lowerer<'_> {
    pub(super) fn namespace_value(&mut self, symbol: SymbolId) -> Option<GlobalId> {
        let symbol = self.model.analysis().canonical_namespace(symbol);
        if let Some(&global) = self.namespace_values.get(&symbol) {
            return Some(global);
        }
        let info = self.model.symbols().symbol(symbol);
        let module = self.module_index(info.module)?;
        let id = GlobalId(self.next_global);
        self.next_global += 1;
        self.namespace_values.insert(symbol, id);
        let ty = self.model.type_of_symbol(symbol).unwrap_or(TypeId::UNKNOWN);
        self.program.globals.push(CoreGlobal {
            id,
            symbol,
            module: info.module,
            name: format!("$namespace${}", info.name),
            ty,
            mutable: false,
            // A private singleton reference, initialized before source globals.
            // Members are not snapshots on this object: they are live bindings.
            init: Some(CoreExpr {
                kind: CoreExprKind::MakeArray(Vec::new()),
                ty,
                span: Span::new(info.decl_span.source, 0, 0),
            }),
        });
        self.program.modules[module].globals.insert(0, id);
        Some(id)
    }

    pub(super) fn namespace_member(
        &self,
        ctx: &FnCtx,
        object: &Expr,
        property: &Ident,
    ) -> Option<SymbolId> {
        let namespace = self
            .enum_symbol_of_namespace(ctx, object)
            .or_else(|| self.namespace_type_symbol(self.expr_type(ctx.module, object)))?;
        let namespace = self.implementation_symbol(namespace);
        (self.model.symbols().symbol(namespace).kind == SymbolKind::Namespace
            && self.std_builtin_for(namespace).is_none())
        .then(|| {
            self.model
                .symbols()
                .lookup_member_in_namespace(namespace, &property.name)
        })
        .flatten()
    }

    fn namespace_type_symbol(&self, ty: TypeId) -> Option<SymbolId> {
        match self.model.types().get(ty) {
            Type::Namespace(symbol) => Some(*symbol),
            Type::Union(members) => {
                let mut nonnull = members
                    .iter()
                    .copied()
                    .filter(|ty| !matches!(*ty, TypeId::NULL | TypeId::UNDEFINED));
                let inner = nonnull.next()?;
                if nonnull.next().is_none() {
                    self.namespace_type_symbol(inner)
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    pub(super) fn free_overload_selector(&mut self, symbol: SymbolId) -> Option<FuncId> {
        if let Some(&func) = self.overload_values.get(&symbol) {
            return Some(func);
        }
        let info = self.model.symbols().symbol(symbol);
        let targets: Vec<_> = (0..info.overloads.len())
            .map(|index| self.func_overloads.get(&(symbol, index)).copied())
            .collect::<Option<_>>()?;
        let span = info.decl_span;
        let name = format!("{}$overloads", info.name);
        let module = self.module_index(info.module)?;
        let func = self.alloc_function(name.clone(), name, span);
        self.program.modules[module].functions.push(func);
        self.overload_values.insert(symbol, func);
        let int = self.int_type();
        let local = CoreExpr {
            kind: CoreExprKind::Local(LocalId(0)),
            ty: int,
            span,
        };
        let mut body = Vec::with_capacity(targets.len() + 1);
        for (index, target) in targets.into_iter().enumerate() {
            body.push(CoreStmt::If {
                cond: self.equal(local.clone(), CoreExpr::int(index as i64, int, span)),
                then_branch: vec![CoreStmt::Return(Some(CoreExpr {
                    kind: CoreExprKind::FuncRef(target),
                    ty: TypeId::UNKNOWN,
                    span,
                }))],
                else_branch: Vec::new(),
            });
        }
        body.push(CoreStmt::Trap {
            message: "invalid overload projection".into(),
            span,
        });
        let function = &mut self.program.functions[func.0 as usize];
        function.params.push(CoreParam {
            local: LocalId(0),
            name: "$overload".into(),
            ty: int,
            is_optional: false,
            is_rest: false,
            default: None,
        });
        function.body = body;
        Some(func)
    }

    pub(super) fn project_overload(&self, value: CoreExpr, index: usize, ty: TypeId) -> CoreExpr {
        let span = value.span;
        let kind = match value.kind {
            CoreExprKind::MethodGroup {
                object,
                slots,
                optional,
            } => CoreExprKind::MemberGet {
                object,
                member: slots[index].clone(),
                optional,
            },
            CoreExprKind::FuncRef(func) => {
                if let Some(target) =
                    self.overload_values
                        .iter()
                        .find_map(|(&symbol, &selector)| {
                            (selector == func)
                                .then(|| self.func_overloads.get(&(symbol, index)).copied())
                                .flatten()
                        })
                {
                    CoreExprKind::FuncRef(target)
                } else {
                    self.projection_call(value, index)
                }
            }
            _ => self.projection_call(value, index),
        };
        CoreExpr { kind, ty, span }
    }

    fn projection_call(&self, value: CoreExpr, index: usize) -> CoreExprKind {
        let index = CoreExpr::int(index as i64, self.int_type(), value.span);
        CoreExprKind::Call {
            callee: Box::new(value),
            args: vec![index],
        }
    }

    pub(super) fn with_receiver(
        &self,
        ctx: &mut FnCtx,
        receiver: CoreExpr,
        optional: bool,
        value: CoreExpr,
    ) -> CoreExpr {
        if optional {
            self.with_optional_value(ctx, receiver, |_| value)
        } else {
            CoreExpr {
                ty: value.ty,
                span: value.span,
                kind: CoreExprKind::BlockExpr {
                    stmts: vec![CoreStmt::Expr(receiver)],
                    tail: Box::new(value),
                },
            }
        }
    }

    pub(super) fn call_value(&self, ctx: &mut FnCtx, call: ValueCall) -> CoreExpr {
        let ValueCall {
            value,
            projection,
            optional,
            args,
            ty,
            span,
        } = call;
        let call = |value| {
            let callee = match projection {
                Some(index) => self.project_overload(value, index, TypeId::UNKNOWN),
                None => value,
            };
            CoreExpr {
                kind: CoreExprKind::Call {
                    callee: Box::new(callee),
                    args,
                },
                ty,
                span,
            }
        };
        if optional {
            self.with_optional_value(ctx, value, call)
        } else {
            call(value)
        }
    }

    fn with_optional_value(
        &self,
        ctx: &mut FnCtx,
        value: CoreExpr,
        some: impl FnOnce(CoreExpr) -> CoreExpr,
    ) -> CoreExpr {
        let span = value.span;
        let mut stmts = Vec::new();
        let local = ctx.new_local();
        let temp = CoreExpr {
            kind: CoreExprKind::Local(local),
            ty: value.ty,
            span,
        };
        stmts.push(CoreStmt::Let {
            local,
            name: "$optional".into(),
            mutable: false,
            ty: value.ty,
            init: Some(value),
        });
        let null = CoreExpr {
            kind: CoreExprKind::Const(CoreConst::Null),
            ty: TypeId::NULL,
            span,
        };
        let undefined = CoreExpr::undefined(TypeId::UNDEFINED, span);
        let then_expr = some(temp.clone());
        let ty = then_expr.ty;
        let cond = CoreExpr {
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::LogicalOr,
                left: Box::new(self.equal(temp.clone(), null)),
                right: Box::new(self.equal(temp, undefined.clone())),
            },
            ty: self.bool_type(),
            span,
        };
        let tail = CoreExpr {
            kind: CoreExprKind::Conditional {
                cond: Box::new(cond),
                then_expr: Box::new(undefined),
                else_expr: Box::new(then_expr),
            },
            ty,
            span,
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

    fn equal(&self, left: CoreExpr, right: CoreExpr) -> CoreExpr {
        CoreExpr {
            span: left.span,
            ty: self.bool_type(),
            kind: CoreExprKind::Binary {
                op: CoreBinaryOp::Eq,
                left: Box::new(left),
                right: Box::new(right),
            },
        }
    }
}
