//! Statement emission and lexical scope tracking for the JavaScript backend.
//!
//! Every `CoreStmt` maps to a small, predictable JavaScript construct. Loops
//! gain explicit labels so `break` / `continue` can target the right Core loop
//! even when the loop has a `step` block; `try` blocks rethrow traps so the
//! runtime's unchecked errors can never be swallowed by user `catch` code.

use std::collections::{HashMap, HashSet};

use tsp_ir::ir::{
    ClassId, CoreExpr, CoreExprKind, CoreProgram, CoreStmt, CoreTarget, LocalId, LoopId,
};

use super::expr::is_ancestor_class;
use super::names::{js_string_literal, NameAllocator, ProgramNames};
use super::JsEmitter;

/// One lexical scope of generated JavaScript variables.
///
/// Captured closure bindings are stored in `locals` as redirects from the
/// closure's inner `LocalId` to the enclosing JavaScript variable, which is why
/// inline closures keep lexical mutation semantics for free.
pub(crate) struct LocalScope {
    pub(crate) locals: HashMap<LocalId, String>,
    pub(crate) allocator: NameAllocator,
    pub(crate) current_class: Option<ClassId>,
    pub(crate) loops: Vec<LoopTarget>,
}

/// Label information for one enclosing Core loop.
#[derive(Clone)]
pub(crate) struct LoopTarget {
    pub(crate) loop_id: LoopId,
    pub(crate) continue_label: String,
}

impl LocalScope {
    /// Creates a fresh scope for a top-level declaration body.
    pub(crate) fn top_level(names: &ProgramNames, current_class: Option<ClassId>) -> Self {
        Self {
            locals: HashMap::new(),
            allocator: NameAllocator::from_used(names.reserved.clone()),
            current_class,
            loops: Vec::new(),
        }
    }

    /// Creates a scope for an inline closure, inheriting every name already in
    /// use in the enclosing scope so the closure can lexically read captures
    /// without accidental shadowing.
    pub(crate) fn nested(
        names: &ProgramNames,
        parent: &LocalScope,
        current_class: Option<ClassId>,
    ) -> Self {
        let mut used: HashSet<String> = names.reserved.clone();
        used.extend(parent.allocator.used().iter().cloned());
        Self {
            locals: HashMap::new(),
            allocator: NameAllocator::from_used(used),
            current_class,
            loops: Vec::new(),
        }
    }
}

impl JsEmitter<'_> {
    pub(crate) fn push_scope(&mut self, scope: LocalScope) {
        self.scopes.push(scope);
    }

    /// Pops the innermost scope, never removing the synthetic root scope.
    pub(crate) fn pop_scope(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
        }
    }

    /// Returns the innermost scope, reinstating a root scope if the stack was
    /// emptied externally.
    pub(crate) fn current_scope_mut(&mut self) -> &mut LocalScope {
        if self.scopes.is_empty() {
            let scope = LocalScope::top_level(&self.names, None);
            self.scopes.push(scope);
        }
        let index = self.scopes.len().saturating_sub(1);
        &mut self.scopes[index]
    }

    /// The class that owns the innermost constructor, method, or static block.
    pub(crate) fn current_class(&self) -> Option<ClassId> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.current_class)
    }

    /// Looks up the JavaScript name bound to a Core local, innermost first.
    pub(crate) fn resolve_local(&self, id: LocalId) -> Option<String> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.locals.get(&id).cloned())
    }

    /// Returns a local's name, or a stable placeholder if it was never declared.
    pub(crate) fn local_name(&self, id: LocalId) -> String {
        self.resolve_local(id)
            .unwrap_or_else(|| format!("__tsp_missing_local_{}", id.0))
    }

    /// Declares `id` in the innermost scope and returns its unique JS name.
    pub(crate) fn declare_local(&mut self, id: LocalId, hint: &str) -> String {
        let scope = self.current_scope_mut();
        if let Some(name) = scope.locals.get(&id) {
            return name.clone();
        }
        let name = scope.allocator.allocate(hint);
        scope.locals.insert(id, name.clone());
        name
    }

    /// Binds a closure's inner capture slot to an already-named outer variable.
    pub(crate) fn declare_capture(&mut self, inner: LocalId, outer_name: String) {
        self.current_scope_mut().locals.insert(inner, outer_name);
    }

    fn push_loop(&mut self, target: LoopTarget) {
        self.current_scope_mut().loops.push(target);
    }

    fn pop_loop(&mut self) {
        self.current_scope_mut().loops.pop();
    }

    /// Emits a list of statements at the current indentation level.
    pub(crate) fn emit_stmts(&mut self, stmts: &[CoreStmt]) {
        for stmt in stmts {
            self.emit_stmt(stmt);
        }
    }

    /// Emits one statement, including its trailing newline.
    pub(crate) fn emit_stmt(&mut self, stmt: &CoreStmt) {
        match stmt {
            CoreStmt::Let {
                local,
                name,
                mutable,
                init,
                ..
            } => self.emit_let(*local, name, *mutable, init.as_ref()),
            CoreStmt::Assign { target, value } => self.emit_assign(target, value),
            CoreStmt::Expr(expr) => {
                if self.current_is_constructor {
                    if let Some(class_id) = self.current_class() {
                        if let CoreExprKind::New { class, args, .. } = &expr.kind {
                            if is_ancestor_class(self.program, class_id, *class) {
                                let class_name = self.class_name(class_id);
                                let args_text = self.emit_args(args);
                                self.line(&format!(
                                    "__tsp_super_construct(this, {class_name}, [{args_text}]);"
                                ));
                                return;
                            }
                        }
                    }
                }
                if let CoreExprKind::BlockExpr { stmts, tail } = &expr.kind {
                    // A block used as a statement has its value discarded, so
                    // emit it inline instead of wrapping it in an IIFE.
                    self.emit_stmts(stmts);
                    let tail_text = self.emit_expr(tail);
                    self.line(&format!("{tail_text};"));
                } else {
                    let text = self.emit_expr(expr);
                    self.line(&format!("{text};"));
                }
            }
            CoreStmt::Block(stmts) => {
                self.line("{");
                self.indent();
                self.emit_stmts(stmts);
                self.dedent();
                self.line("}");
            }
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => self.emit_if(cond, then_branch, else_branch),
            CoreStmt::Loop {
                id,
                cond,
                body,
                step,
            } => self.emit_loop(*id, cond.as_ref(), body, step),
            CoreStmt::Break(target) => {
                let line = self.break_or_continue(*target, true);
                self.line(&line);
            }
            CoreStmt::Continue(target) => {
                let line = self.break_or_continue(*target, false);
                self.line(&line);
            }
            CoreStmt::Try {
                body,
                catch_local,
                catch_body,
                finally_body,
            } => self.emit_try(body, catch_local.as_ref(), catch_body, finally_body),
            CoreStmt::Return(value) => match value {
                Some(expr) => {
                    let text = self.emit_expr(expr);
                    self.line(&format!("return {text};"));
                }
                None => self.line("return;"),
            },
            CoreStmt::Trap { message, .. } => {
                self.line(&format!("__tsp_trap({});", js_string_literal(message)));
            }
        }
    }

    fn emit_let(&mut self, local: LocalId, name: &str, mutable: bool, init: Option<&CoreExpr>) {
        let js_name = self.declare_local(local, name);
        let reassigned = mutable || self.local_is_assigned(local);
        match init {
            Some(expr) => {
                let value = self.emit_expr(expr);
                let keyword = if reassigned { "let" } else { "const" };
                self.line(&format!("{keyword} {js_name} = {value};"));
            }
            None => self.line(&format!("let {js_name};")),
        }
    }

    fn emit_assign(&mut self, target: &CoreTarget, value: &CoreExpr) {
        match target {
            CoreTarget::Local(local) => {
                let target_name = self.local_name(*local);
                let value_text = self.emit_expr(value);
                self.line(&format!("{target_name} = {value_text};"));
            }
            CoreTarget::Global(global) => {
                let target_name = self.global_name(*global);
                let value_text = self.emit_expr(value);
                self.line(&format!("{target_name} = {value_text};"));
            }
            CoreTarget::Member { object, member } => {
                let object_text = self.emit_expr(object);
                let value_text = self.emit_expr(value);
                self.line(&format!(
                    "__tsp_member_set({object_text}, {}, {value_text});",
                    js_string_literal(member)
                ));
            }
            CoreTarget::Index { object, index } => {
                let object_text = self.emit_expr(object);
                let index_text = self.emit_expr(index);
                let value_text = self.emit_expr(value);
                self.line(&format!(
                    "__tsp_index_set({object_text}, {index_text}, {value_text});"
                ));
            }
        }
    }

    fn emit_if(&mut self, cond: &CoreExpr, then_branch: &[CoreStmt], else_branch: &[CoreStmt]) {
        let cond_text = self.emit_expr(cond);
        self.line(&format!("if ({cond_text}) {{"));
        self.indent();
        self.emit_stmts(then_branch);
        self.dedent();
        if else_branch.is_empty() {
            self.line("}");
            return;
        }
        self.line("} else {");
        self.indent();
        self.emit_stmts(else_branch);
        self.dedent();
        self.line("}");
    }

    fn emit_loop(
        &mut self,
        id: LoopId,
        cond: Option<&CoreExpr>,
        body: &[CoreStmt],
        step: &[CoreStmt],
    ) {
        let loop_label = format!("__loop{}", id.0);
        let step_label = format!("__step{}", id.0);
        let has_step = !step.is_empty();

        self.line(&format!("{loop_label}: while (true) {{"));
        self.indent();
        if let Some(cond) = cond {
            let cond_text = self.emit_expr(cond);
            self.line(&format!("if (!({cond_text})) {{"));
            self.indent();
            self.line(&format!("break {loop_label};"));
            self.dedent();
            self.line("}");
        }

        let continue_label = if has_step {
            step_label.clone()
        } else {
            loop_label.clone()
        };
        self.push_loop(LoopTarget {
            loop_id: id,
            continue_label: continue_label.clone(),
        });

        if has_step {
            // A one-shot `do { ... } while (false)` gives `continue` a jump
            // target whose end leads straight into the step statements.
            self.line(&format!("{step_label}: do {{"));
            self.indent();
            self.emit_stmts(body);
            self.dedent();
            self.line("} while (false);");
            if let Some(scope) = self.scopes.last_mut() {
                if let Some(target) = scope.loops.last_mut() {
                    target.continue_label = loop_label.clone();
                }
            }
            self.emit_stmts(step);
        } else {
            self.emit_stmts(body);
        }

        self.pop_loop();
        self.dedent();
        self.line("}");
    }

    fn break_or_continue(&self, target: Option<LoopId>, is_break: bool) -> String {
        let keyword = if is_break { "break" } else { "continue" };
        let Some(scope) = self.scopes.last() else {
            return format!("{keyword};");
        };
        let loop_target = match target {
            Some(id) => scope
                .loops
                .iter()
                .rev()
                .find(|candidate| candidate.loop_id == id),
            None => scope.loops.last(),
        };
        match loop_target {
            Some(loop_target) => {
                let label = if is_break {
                    format!("__loop{}", loop_target.loop_id.0)
                } else {
                    loop_target.continue_label.clone()
                };
                format!("{keyword} {label};")
            }
            None => format!("{keyword};"),
        }
    }

    fn emit_try(
        &mut self,
        body: &[CoreStmt],
        catch_local: Option<&(LocalId, String)>,
        catch_body: &[CoreStmt],
        finally_body: &[CoreStmt],
    ) {
        let has_catch = catch_local.is_some() || !catch_body.is_empty();

        self.line("try {");
        self.indent();
        self.emit_stmts(body);
        self.dedent();

        if has_catch {
            let catch_name = match catch_local {
                Some((local, name)) => self.declare_local(*local, name),
                None => self.current_scope_mut().allocator.allocate("error"),
            };
            self.line(&format!("}} catch ({catch_name}) {{"));
            self.indent();
            // Traps are interpreter-level aborts; user `catch` must never see
            // them, so they are rethrown before the catch body runs.
            self.line(&format!("if ({catch_name} && {catch_name}.__tsp_trap) {{"));
            self.indent();
            self.line(&format!("throw {catch_name};"));
            self.dedent();
            self.line("}");
            self.emit_stmts(catch_body);
            self.dedent();
        }

        if !finally_body.is_empty() {
            self.line("} finally {");
            self.indent();
            self.emit_stmts(finally_body);
            self.dedent();
        }

        self.line("}");
    }
}

/// Collects every local slot that a statement list assigns, including
/// assignments inside inline closures.
///
/// The walker follows closure captures back to the enclosing binding so a
/// variable mutated only from a closure is still widened to `let`.
pub(crate) fn collect_assigned_locals(
    program: &CoreProgram,
    stmts: &[CoreStmt],
) -> HashSet<LocalId> {
    let mut assigned = HashSet::new();
    let aliases = HashMap::new();
    let mut scan = AssignmentScan {
        program,
        assigned: &mut assigned,
    };
    scan.stmts(stmts, &aliases);
    assigned
}

struct AssignmentScan<'a> {
    program: &'a CoreProgram,
    assigned: &'a mut HashSet<LocalId>,
}

impl AssignmentScan<'_> {
    fn stmts(&mut self, stmts: &[CoreStmt], aliases: &HashMap<LocalId, LocalId>) {
        for stmt in stmts {
            self.stmt(stmt, aliases);
        }
    }

    fn stmt(&mut self, stmt: &CoreStmt, aliases: &HashMap<LocalId, LocalId>) {
        match stmt {
            CoreStmt::Let { init, .. } => {
                if let Some(init) = init {
                    self.expr(init, aliases);
                }
            }
            CoreStmt::Assign { target, value } => {
                match target {
                    CoreTarget::Local(local) => {
                        let resolved = aliases.get(local).copied().unwrap_or(*local);
                        self.assigned.insert(resolved);
                    }
                    CoreTarget::Global(_) => {}
                    CoreTarget::Member { object, .. } => self.expr(object, aliases),
                    CoreTarget::Index { object, index } => {
                        self.expr(object, aliases);
                        self.expr(index, aliases);
                    }
                }
                self.expr(value, aliases);
            }
            CoreStmt::Expr(expr) => self.expr(expr, aliases),
            CoreStmt::Block(inner) => self.stmts(inner, aliases),
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                self.expr(cond, aliases);
                self.stmts(then_branch, aliases);
                self.stmts(else_branch, aliases);
            }
            CoreStmt::Loop {
                cond, body, step, ..
            } => {
                if let Some(cond) = cond {
                    self.expr(cond, aliases);
                }
                self.stmts(body, aliases);
                self.stmts(step, aliases);
            }
            CoreStmt::Break(_) | CoreStmt::Continue(_) => {}
            CoreStmt::Try {
                body,
                catch_body,
                finally_body,
                ..
            } => {
                self.stmts(body, aliases);
                self.stmts(catch_body, aliases);
                self.stmts(finally_body, aliases);
            }
            CoreStmt::Return(value) => {
                if let Some(value) = value {
                    self.expr(value, aliases);
                }
            }
            CoreStmt::Trap { .. } => {}
        }
    }

    fn expr(&mut self, expr: &CoreExpr, aliases: &HashMap<LocalId, LocalId>) {
        match &expr.kind {
            CoreExprKind::Const(_)
            | CoreExprKind::Local(_)
            | CoreExprKind::Global(_)
            | CoreExprKind::FuncRef(_)
            | CoreExprKind::ClassRef(_)
            | CoreExprKind::This
            | CoreExprKind::Super
            | CoreExprKind::StdBuiltin { .. } => {}
            CoreExprKind::Unary { operand, .. } => self.expr(operand, aliases),
            CoreExprKind::Binary { left, right, .. } => {
                self.expr(left, aliases);
                self.expr(right, aliases);
            }
            CoreExprKind::Call { callee, args } => {
                self.expr(callee, aliases);
                for arg in args {
                    self.expr(arg, aliases);
                }
            }
            CoreExprKind::CallMethod { object, args, .. } => {
                self.expr(object, aliases);
                for arg in args {
                    self.expr(arg, aliases);
                }
            }
            CoreExprKind::New { args, .. } => {
                for arg in args {
                    self.expr(arg, aliases);
                }
            }
            CoreExprKind::MemberGet { object, .. } => self.expr(object, aliases),
            CoreExprKind::IndexGet { object, index, .. } => {
                self.expr(object, aliases);
                self.expr(index, aliases);
            }
            CoreExprKind::MakeArray(elements) | CoreExprKind::MakeTuple { elements, .. } => {
                for element in elements {
                    self.expr(element, aliases);
                }
            }
            CoreExprKind::MakeClosure { func, captures } => {
                if let Some(function) = self.program.function(*func) {
                    let mut inner_aliases = HashMap::new();
                    for (capture, outer) in function.captures.iter().zip(captures.iter()) {
                        let resolved = aliases.get(outer).copied().unwrap_or(*outer);
                        inner_aliases.insert(capture.local, resolved);
                    }
                    self.stmts(&function.body, &inner_aliases);
                }
            }
            CoreExprKind::MakeEnum { payload, .. } => {
                for item in payload {
                    self.expr(item, aliases);
                }
            }
            CoreExprKind::EnumTag(value)
            | CoreExprKind::EnumField { value, .. }
            | CoreExprKind::InstanceOf { value, .. }
            | CoreExprKind::CheckedCast { value, .. }
            | CoreExprKind::Await(value) => self.expr(value, aliases),
            CoreExprKind::Yield { value, .. } => {
                if let Some(value) = value {
                    self.expr(value, aliases);
                }
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                self.expr(cond, aliases);
                self.expr(then_expr, aliases);
                self.expr(else_expr, aliases);
            }
            CoreExprKind::BlockExpr { stmts, tail } => {
                self.stmts(stmts, aliases);
                self.expr(tail, aliases);
            }
        }
    }
}
