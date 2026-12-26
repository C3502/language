//! Facts from walking IR for declaration and function emission.

use std::collections::HashSet;
use tsp_ir::{
    ClassId, CoreExpr, CoreExprKind, CoreFunction, CoreProgram, CoreStmt, CoreTarget, FuncId,
    GlobalId, LocalId,
};

pub(super) trait FactVisitor {
    fn on_local(&mut self, _local: LocalId) {}
    fn on_closure(&mut self, _func: FuncId, _captures: &[LocalId]) {}
    fn on_global_assign(&mut self, _global: GlobalId) {}
    fn on_new(&mut self, _class: ClassId) {}
}

pub(super) fn visit_stmts<V: FactVisitor + ?Sized>(stmts: &[CoreStmt], visitor: &mut V) {
    for stmt in stmts {
        visit_stmt(stmt, visitor);
    }
}

fn visit_stmt<V: FactVisitor + ?Sized>(stmt: &CoreStmt, visitor: &mut V) {
    match stmt {
        CoreStmt::Let { local, init, .. } => {
            visitor.on_local(*local);
            if let Some(init) = init {
                visit_expr(init, visitor);
            }
        }
        CoreStmt::Assign { target, value } => {
            match target {
                CoreTarget::Local(local) => visitor.on_local(*local),
                CoreTarget::Global(global) => visitor.on_global_assign(*global),
                CoreTarget::Member { object, .. } => visit_expr(object, visitor),
                CoreTarget::Index { object, index } => {
                    visit_expr(object, visitor);
                    visit_expr(index, visitor);
                }
            }
            visit_expr(value, visitor);
        }
        CoreStmt::Expr(expr) => visit_expr(expr, visitor),
        CoreStmt::Block(stmts) => visit_stmts(stmts, visitor),
        CoreStmt::If {
            cond,
            then_branch,
            else_branch,
        } => {
            visit_expr(cond, visitor);
            visit_stmts(then_branch, visitor);
            visit_stmts(else_branch, visitor);
        }
        CoreStmt::Loop {
            cond, body, step, ..
        } => {
            if let Some(cond) = cond {
                visit_expr(cond, visitor);
            }
            visit_stmts(body, visitor);
            visit_stmts(step, visitor);
        }
        CoreStmt::Break(_) | CoreStmt::Continue(_) => {}
        CoreStmt::Try {
            body,
            catch_local,
            catch_body,
            finally_body,
        } => {
            visit_stmts(body, visitor);
            if let Some((local, _)) = catch_local {
                visitor.on_local(*local);
            }
            visit_stmts(catch_body, visitor);
            visit_stmts(finally_body, visitor);
        }
        CoreStmt::Return(value) => {
            if let Some(value) = value {
                visit_expr(value, visitor);
            }
        }
        CoreStmt::Trap { .. } => {}
    }
}

pub(super) fn visit_expr<V: FactVisitor + ?Sized>(expr: &CoreExpr, visitor: &mut V) {
    match &expr.kind {
        CoreExprKind::Const(_)
        | CoreExprKind::Global(_)
        | CoreExprKind::FuncRef(_)
        | CoreExprKind::ClassRef(_)
        | CoreExprKind::This
        | CoreExprKind::Super
        | CoreExprKind::StdBuiltin { .. } => {}
        CoreExprKind::Local(local) => visitor.on_local(*local),
        CoreExprKind::Unary { operand, .. } => visit_expr(operand, visitor),
        CoreExprKind::Binary { left, right, .. } => {
            visit_expr(left, visitor);
            visit_expr(right, visitor);
        }
        CoreExprKind::Call { callee, args } => {
            visit_expr(callee, visitor);
            for arg in args {
                visit_expr(arg, visitor);
            }
        }
        CoreExprKind::CallMethod { object, args, .. } => {
            visit_expr(object, visitor);
            for arg in args {
                visit_expr(arg, visitor);
            }
        }
        CoreExprKind::New { class, args, .. } => {
            visitor.on_new(*class);
            for arg in args {
                visit_expr(arg, visitor);
            }
        }
        CoreExprKind::MemberGet { object, .. } => visit_expr(object, visitor),
        CoreExprKind::IndexGet { object, index, .. } => {
            visit_expr(object, visitor);
            visit_expr(index, visitor);
        }
        CoreExprKind::MakeArray(items) => {
            for item in items {
                visit_expr(item, visitor);
            }
        }
        CoreExprKind::MakeTuple { elements, .. } => {
            for element in elements {
                visit_expr(element, visitor);
            }
        }
        CoreExprKind::MakeClosure { func, captures } => {
            visitor.on_closure(*func, captures);
            for capture in captures {
                visitor.on_local(*capture);
            }
        }
        CoreExprKind::MakeEnum { payload, .. } => {
            for item in payload {
                visit_expr(item, visitor);
            }
        }
        CoreExprKind::EnumTag(value) => visit_expr(value, visitor),
        CoreExprKind::EnumField { value, .. } => visit_expr(value, visitor),
        CoreExprKind::InstanceOf { value, .. } => visit_expr(value, visitor),
        CoreExprKind::CheckedCast { value, .. } => visit_expr(value, visitor),
        CoreExprKind::Await(value) => visit_expr(value, visitor),
        CoreExprKind::Yield { value, .. } => {
            if let Some(value) = value {
                visit_expr(value, visitor);
            }
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            visit_expr(cond, visitor);
            visit_expr(then_expr, visitor);
            visit_expr(else_expr, visitor);
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            visit_stmts(stmts, visitor);
            visit_expr(tail, visitor);
        }
    }
}

struct ClosureCollector<'a> {
    found: &'a mut HashSet<FuncId>,
}

impl FactVisitor for ClosureCollector<'_> {
    fn on_closure(&mut self, func: FuncId, _captures: &[LocalId]) {
        self.found.insert(func);
    }
}

pub(crate) fn collect_make_closures_in_stmts(stmts: &[CoreStmt], found: &mut HashSet<FuncId>) {
    visit_stmts(stmts, &mut ClosureCollector { found });
}

pub(crate) fn collect_make_closures_in_expr(expr: &CoreExpr, found: &mut HashSet<FuncId>) {
    visit_expr(expr, &mut ClosureCollector { found });
}

struct SuperCallCollector<'a> {
    program: &'a CoreProgram,
    current_class: ClassId,
    found: bool,
}

impl FactVisitor for SuperCallCollector<'_> {
    fn on_new(&mut self, class: ClassId) {
        let mut base = self
            .program
            .class(self.current_class)
            .and_then(|meta| meta.base);
        while let Some(candidate) = base {
            if candidate == class {
                self.found = true;
                return;
            }
            base = self.program.class(candidate).and_then(|meta| meta.base);
        }
    }
}

pub(super) fn constructor_calls_super(
    program: &CoreProgram,
    class: ClassId,
    func: &CoreFunction,
) -> bool {
    let mut collector = SuperCallCollector {
        program,
        current_class: class,
        found: false,
    };
    visit_stmts(&func.body, &mut collector);
    collector.found
}

pub(super) struct LocalCollector<'a> {
    pub(super) max: &'a mut usize,
}

impl FactVisitor for LocalCollector<'_> {
    fn on_local(&mut self, local: LocalId) {
        let next = local.0 as usize + 1;
        if next > *self.max {
            *self.max = next;
        }
    }
}

struct MutableCaptureCollector<'a> {
    program: &'a CoreProgram,
    boxed: &'a mut HashSet<LocalId>,
}

impl FactVisitor for MutableCaptureCollector<'_> {
    fn on_closure(&mut self, func: FuncId, captures: &[LocalId]) {
        let Some(target) = self.program.function(func) else {
            return;
        };
        for (index, local) in captures.iter().enumerate() {
            if target
                .captures
                .get(index)
                .map(|capture| capture.mutable)
                .unwrap_or(false)
            {
                self.boxed.insert(*local);
            }
        }
    }
}

pub(crate) fn collect_mutable_captures_in_stmts(
    program: &CoreProgram,
    stmts: &[CoreStmt],
    boxed: &mut HashSet<LocalId>,
) {
    visit_stmts(stmts, &mut MutableCaptureCollector { program, boxed });
}

pub(crate) fn collect_mutable_captures_in_expr(
    program: &CoreProgram,
    expr: &CoreExpr,
    boxed: &mut HashSet<LocalId>,
) {
    visit_expr(expr, &mut MutableCaptureCollector { program, boxed });
}

pub(super) struct GlobalAssignCollector<'a> {
    pub(super) assigned: &'a mut HashSet<GlobalId>,
}

impl FactVisitor for GlobalAssignCollector<'_> {
    fn on_global_assign(&mut self, global: GlobalId) {
        self.assigned.insert(global);
    }
}

pub(crate) fn locals_of_function(func: &CoreFunction) -> usize {
    let mut max = 0usize;
    let mut collector = LocalCollector { max: &mut max };
    for param in &func.params {
        collector.on_local(param.local);
        if let Some(default) = &param.default {
            visit_expr(default, &mut collector);
        }
    }
    for capture in &func.captures {
        collector.on_local(capture.local);
    }
    visit_stmts(&func.body, &mut collector);
    max
}
