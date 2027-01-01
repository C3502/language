//! Statement emission and lexical scope tracking for the JavaScript backend.
//!
//! Every `CoreStmt` maps to a small, predictable JavaScript construct. Loops
//! gain explicit labels so `break` / `continue` can target the right Core loop
//! even when the loop has a `step` block; `try` blocks rethrow traps so the
//! runtime's unchecked errors can never be swallowed by user `catch` code.

use std::collections::{HashMap, HashSet};

use super::EffectDriverCtx;
use tsp_ir::ir::{
    ClassId, CoreExpr, CoreExprKind, CoreStmt, CoreTarget, EffectCatchClause, LocalId, LoopId,
};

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
    pub(crate) optional_temps: Vec<String>,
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
            optional_temps: Vec::new(),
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
            optional_temps: Vec::new(),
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

    pub(crate) fn declare_optional_temp(&mut self) -> String {
        let scope = self.current_scope_mut();
        let name = scope.allocator.allocate("__tsp_optional_receiver");
        scope.optional_temps.push(name.clone());
        name
    }

    pub(crate) fn take_optional_temps(&mut self) -> Vec<String> {
        std::mem::take(&mut self.current_scope_mut().optional_temps)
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
                disposal,
                effect,
            } => {
                if let Some(effect) = effect {
                    self.emit_try_effect(
                        &effect.body,
                        &effect.clauses,
                        effect.result,
                        effect.error_local,
                        effect.is_async,
                    );
                } else {
                    self.emit_try(
                        body,
                        catch_local.as_ref(),
                        catch_body,
                        finally_body,
                        *disposal,
                    );
                }
            }
            CoreStmt::Return(value) => match value {
                Some(expr) => {
                    if let CoreExprKind::EffectControlValue { value } = &expr.kind {
                        let text = value
                            .as_ref()
                            .map(|value| self.emit_expr(value))
                            .unwrap_or_else(|| "undefined".to_string());
                        self.line(&format!("throw __tsp_effect_return({text});"));
                    } else {
                        let text = self.emit_expr(expr);
                        self.line(&format!("return {text};"));
                    }
                }
                None => self.line("return;"),
            },
            CoreStmt::Throw(value) => {
                let text = self.emit_expr(value);
                self.line(&format!("throw {text};"));
            }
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
                let value_text = self.emit_expr(value);
                if matches!(object.kind, CoreExprKind::Super) {
                    let class_name = self.current_class_name();
                    self.line(&format!(
                        "__tsp_super_set(this, {class_name}, {}, {value_text});",
                        js_string_literal(member)
                    ));
                } else {
                    let object_text = self.emit_expr(object);
                    self.line(&format!(
                        "__tsp_member_set({object_text}, {}, {value_text});",
                        js_string_literal(member)
                    ));
                }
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
        let has_step = !step.is_empty();
        // A `for`-style step is lowered to one or more expression statements.
        // When every step statement is an expression we can place the step in
        // the condition of a labelled `do ... while`, which gives `continue`
        // (local or non-local from an effect handler) a valid iteration label
        // that still runs the step before the loop condition is re-checked.
        let inline_step = has_step;
        let continue_label = if inline_step {
            format!("__cont{}", id.0)
        } else {
            loop_label.clone()
        };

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

        self.push_loop(LoopTarget {
            loop_id: id,
            continue_label: continue_label.clone(),
        });

        if inline_step {
            // Per-iteration `let` bindings declared at the top of the body are
            // visible to the step. Since the body is wrapped in a labelled
            // `do ... while`, hoist those declarations so the step (emitted in
            // the `while` condition) can still read them.
            let mut hoisted: Vec<(LocalId, String)> = Vec::new();
            for stmt in body {
                if let CoreStmt::Let { local, name, .. } = stmt {
                    if !hoisted.iter().any(|(candidate, _)| *candidate == *local) {
                        let js_name = self.declare_local(*local, name);
                        hoisted.push((*local, js_name));
                    }
                }
            }
            for (_, js_name) in &hoisted {
                self.line(&format!("let {js_name};"));
            }
            self.line(&format!("{continue_label}: do {{"));
            self.indent();
            for stmt in body {
                if let CoreStmt::Let { local, init, .. } = stmt {
                    if let Some((_, js_name)) = hoisted.iter().find(|(id, _)| *id == *local) {
                        if let Some(init) = init {
                            let value = self.emit_expr(init);
                            self.line(&format!("{js_name} = {value};"));
                        }
                        continue;
                    }
                }
                self.emit_stmt(stmt);
            }
            let step_is_async = tsp_ir::stmts_contain_await(step);
            if step_is_async {
                self.line("} while ((await (async () => {");
            } else {
                self.line("} while ((() => {");
            }
            self.indent();
            self.emit_stmts(step);
            self.line("return false;");
            self.dedent();
            if step_is_async {
                self.line("})()));");
            } else {
                self.line("})());");
            }
        } else if has_step {
            let step_label = format!("__step{}", id.0);
            self.line("do {");
            self.indent();
            self.emit_stmts(body);
            self.line(&format!("{step_label}: ;"));
            self.emit_stmts(step);
            self.dedent();
            self.line("} while (false);");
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
            // The target loop lives outside this generated function (a
            // synthetic try body or an effect handler driver). Raise a
            // non-local control marker that the enclosing try-effect boundary
            // turns back into a real break/continue.
            None => match target {
                Some(id) => format!(
                    "throw __tsp_effect_jump({}, {});",
                    js_string_literal(keyword),
                    id.0
                ),
                None => format!("{keyword};"),
            },
        }
    }

    fn emit_try(
        &mut self,
        body: &[CoreStmt],
        catch_local: Option<&(LocalId, String)>,
        catch_body: &[CoreStmt],
        finally_body: &[CoreStmt],
        disposal: bool,
    ) {
        if disposal {
            self.emit_disposal_try(body, catch_local, catch_body, finally_body);
            return;
        }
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
            self.line(&format!(
                "if ({catch_name} && ({catch_name}.__tsp_trap || {catch_name}.__tsp_effect_return || {catch_name}.__tsp_effect_jump)) {{"
            ));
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

    fn emit_disposal_try(
        &mut self,
        body: &[CoreStmt],
        catch_local: Option<&(LocalId, String)>,
        catch_body: &[CoreStmt],
        finally_body: &[CoreStmt],
    ) {
        let saved_error = self
            .current_scope_mut()
            .allocator
            .allocate("__tsp_disposal_error");
        let has_saved_error = self
            .current_scope_mut()
            .allocator
            .allocate("__tsp_disposal_has_error");
        let caught_error = self
            .current_scope_mut()
            .allocator
            .allocate("__tsp_disposal_caught");
        let cleanup_error = self
            .current_scope_mut()
            .allocator
            .allocate("__tsp_disposal_failure");
        self.line(&format!("let {saved_error};"));
        self.line(&format!("let {has_saved_error} = false;"));
        self.line("try {");
        self.indent();

        let has_catch = catch_local.is_some() || !catch_body.is_empty();
        if has_catch {
            self.line("try {");
            self.indent();
            self.emit_stmts(body);
            self.dedent();
            let catch_name = match catch_local {
                Some((local, name)) => self.declare_local(*local, name),
                None => self
                    .current_scope_mut()
                    .allocator
                    .allocate("__tsp_disposal_body_error"),
            };
            self.line(&format!("}} catch ({catch_name}) {{"));
            self.indent();
            self.line(&format!(
                "if ({catch_name} && ({catch_name}.__tsp_trap || {catch_name}.__tsp_effect_return || {catch_name}.__tsp_effect_jump)) {{"
            ));
            self.indent();
            self.line(&format!("throw {catch_name};"));
            self.indent -= 1;
            self.line("}");
            self.emit_stmts(catch_body);
            self.dedent();
            self.line("}");
        } else {
            self.emit_stmts(body);
        }

        self.dedent();
        self.line(&format!("}} catch ({caught_error}) {{"));
        self.indent();
        // A trap is an interpreter abort, not a user error which may take part
        // in disposal chaining. Rethrowing here still enters `finally`, as an
        // ordinary JavaScript `try/finally` would.
        self.line(&format!(
            "if ({caught_error} && ({caught_error}.__tsp_trap || {caught_error}.__tsp_effect_return || {caught_error}.__tsp_effect_jump)) {{"
        ));
        self.indent();
        self.line(&format!("throw {caught_error};"));
        self.dedent();
        self.line("}");
        self.line(&format!("{saved_error} = {caught_error};"));
        self.line(&format!("{has_saved_error} = true;"));
        self.dedent();
        self.line("} finally {");
        self.indent();
        self.line("try {");
        self.indent();
        self.emit_stmts(finally_body);
        self.dedent();
        self.line(&format!("}} catch ({cleanup_error}) {{"));
        self.indent();
        self.line(&format!(
            "if ({cleanup_error} && ({cleanup_error}.__tsp_trap || {cleanup_error}.__tsp_effect_return || {cleanup_error}.__tsp_effect_jump)) {{"
        ));
        self.indent();
        self.line(&format!("throw {cleanup_error};"));
        self.dedent();
        self.line("}");
        self.line(&format!("if ({has_saved_error}) {{"));
        self.indent();
        // Throwing from the finally block is essential: it overrides a pending
        // return/break/continue instead of allowing that completion to resume.
        self.line(&format!(
            "throw __tsp_dispose_chain({saved_error}, {cleanup_error});"
        ));
        self.dedent();
        self.line("}");
        self.line(&format!("throw {cleanup_error};"));
        self.dedent();
        self.line("}");
        self.dedent();
        self.line("}");
        self.line(&format!("if ({has_saved_error}) {{"));
        self.indent();
        self.line(&format!("throw {saved_error};"));
        self.dedent();
        self.line("}");
    }
    fn emit_try_effect(
        &mut self,
        body: &CoreExpr,
        clauses: &[EffectCatchClause],
        result: LocalId,
        error_local: Option<LocalId>,
        is_async: bool,
    ) {
        self.emit_serial += 1;
        let seq = self.emit_serial;
        let body_fn = format!("$tsp_effect_body_{seq}");
        let driver = format!("$tsp_effect_drive_{seq}");
        let result_name = self.declare_local(result, "$tsp_try_result");
        self.line(&format!("let {result_name};"));
        let body_value = self.emit_expr(body);
        self.line(&format!("const {body_fn} = ({body_value})();"));

        // The driver is a nested generator. Each recursive invocation resumes
        // the same body stepper with a resume value, which implements the
        // deep-handler semantics without allocating a Promise in sync code.
        let keyword = if is_async {
            "async function*"
        } else {
            "function*"
        };
        self.line(&format!(
            "{keyword} {driver}($tsp_body, $tsp_has_resume, $tsp_resume_value, $tsp_resume_throw) {{"
        ));
        self.indent();
        let scope = match self.scopes.last() {
            Some(parent) => LocalScope::nested(&self.names, parent, parent.current_class),
            None => LocalScope::top_level(&self.names, None),
        };
        self.push_scope(scope);
        self.line("let $tsp_has = $tsp_has_resume;");
        self.line("let $tsp_value = $tsp_resume_value;");
        self.line("let $tsp_throw = $tsp_resume_throw;");
        // Reserve driver-level slots for effect arguments and the error value
        // so recursive invocations never overwrite an outer handler's bindings.
        let mut arg_names = Vec::new();
        for clause in clauses {
            if let EffectCatchClause::Effect { arg_locals, .. } = clause {
                for local in arg_locals {
                    arg_names.push(self.declare_local(*local, "$tsp_effect_arg"));
                }
            }
        }
        if !arg_names.is_empty() {
            self.line(&format!("let {};", arg_names.join(", ")));
        }
        let error_name = error_local.map(|local| self.declare_local(local, "$tsp_effect_error"));
        if let Some(name) = &error_name {
            self.line(&format!("let {name};"));
        }
        self.line("while (true) {");
        self.indent();
        self.line("let $tsp_step;");
        self.line("try {");
        self.indent();
        let pull = |value: &str| {
            if is_async {
                format!("await $tsp_body.next({value})")
            } else {
                format!("$tsp_body.next({value})")
            }
        };
        let pull_throw = |value: &str| {
            if is_async {
                format!("await $tsp_body.throw({value})")
            } else {
                format!("$tsp_body.throw({value})")
            }
        };
        self.line(&format!(
            "$tsp_step = $tsp_has ? ($tsp_throw ? {} : {}) : {};",
            pull_throw("$tsp_value"),
            pull("$tsp_value"),
            pull("")
        ));
        self.line("$tsp_has = false;");
        self.line("$tsp_throw = false;");
        self.dedent();
        self.line("} catch ($tsp_error) {");
        self.indent();
        self.line("if ($tsp_error && ($tsp_error.__tsp_effect_return || $tsp_error.__tsp_effect_control)) throw $tsp_error;");
        if let Some(name) = &error_name {
            self.line(&format!("{name} = $tsp_error;"));
        }
        for clause in clauses {
            let EffectCatchClause::Error {
                bindings,
                test,
                body,
            } = clause
            else {
                continue;
            };
            self.line("{");
            self.indent();
            self.emit_stmts(bindings);
            let test_text = self.emit_expr(test);
            self.line(&format!("if ({test_text}) {{"));
            self.indent();
            self.emit_stmts(body);
            self.line(&format!("return {result_name};"));
            self.dedent();
            self.line("}");
            self.dedent();
            self.line("}");
        }
        self.line("throw $tsp_error;");
        self.dedent();
        self.line("}");
        self.line("if ($tsp_step.done) return $tsp_step.value;");
        self.line("const $tsp_pending = $tsp_step.value;");
        for (clause_index, clause) in clauses.iter().enumerate() {
            let EffectCatchClause::Effect {
                effect_id,
                operation,
                arg_locals,
                bindings,
                test,
                body,
            } = clause
            else {
                continue;
            };
            self.line("{");
            self.indent();
            self.line(&format!(
                "if ($tsp_pending && $tsp_pending.__tsp_effect === 1 && $tsp_pending.effect === {} && $tsp_pending.op === {}) {{",
                effect_id.0,
                js_string_literal(operation)
            ));
            self.indent();
            for (index, local) in arg_locals.iter().enumerate() {
                let name = self.declare_local(*local, "$tsp_effect_arg");
                self.line(&format!("{name} = $tsp_pending.args[{index}];"));
            }
            self.emit_stmts(bindings);
            let test_text = self.emit_expr(test);
            self.line(&format!("if ({test_text}) {{"));
            self.indent();
            let resumed_name = format!("$tsp_resumed_{seq}_{clause_index}");
            self.line(&format!("let {resumed_name} = false;"));
            self.effect_drivers.push(EffectDriverCtx {
                driver: driver.clone(),
                body: "$tsp_body".to_string(),
                resumed: Some(resumed_name.clone()),
            });
            self.line("try {");
            self.indent();
            self.line("try {");
            self.indent();
            self.emit_stmts(body);
            self.dedent();
            self.line("} catch ($tsp_handler_error) {");
            self.indent();
            self.line(if is_async {
                "(await $tsp_body.return());"
            } else {
                "$tsp_body.return();"
            });
            self.line("throw $tsp_handler_error;");
            self.dedent();
            self.line("}");
            self.dedent();
            self.line("} finally {");
            self.indent();
            self.line(&format!("if (!{resumed_name}) {{"));
            self.indent();
            self.line(if is_async {
                "(await $tsp_body.return());"
            } else {
                "$tsp_body.return();"
            });
            self.dedent();
            self.line("}");
            self.dedent();
            self.line("}");
            self.effect_drivers.pop();
            self.line(&format!("return {result_name};"));
            self.dedent();
            self.line("}");
            self.dedent();
            self.line("}");
            self.dedent();
            self.line("}");
        }
        self.line("$tsp_value = yield $tsp_pending;");
        self.line("$tsp_has = true;");
        self.dedent();
        self.line("}");
        self.pop_scope();
        self.dedent();
        self.line("}");
        let loops: Vec<LoopTarget> = self
            .scopes
            .last()
            .map(|scope| scope.loops.clone())
            .unwrap_or_default();
        if loops.is_empty() {
            self.line(&format!(
                "{result_name} = yield* {driver}({body_fn}, false, undefined, false);"
            ));
            return;
        }
        // A handler (or resumed try body) may raise a non-local break/continue
        // targeting a loop that encloses this try. Convert the marker back into
        // a real break/continue here, where that loop label is lexically visible.
        self.line("try {");
        self.indent();
        self.line(&format!(
            "{result_name} = yield* {driver}({body_fn}, false, undefined, false);"
        ));
        self.dedent();
        self.line("} catch ($tsp_effect_jump) {");
        self.indent();
        self.line("if ($tsp_effect_jump && $tsp_effect_jump.__tsp_effect_jump) {");
        self.indent();
        for target in &loops {
            self.line(&format!(
                "if ($tsp_effect_jump.target === {}) {{",
                target.loop_id.0
            ));
            self.indent();
            self.line(&format!(
                "if ($tsp_effect_jump.__tsp_effect_jump === \"break\") {{ break __loop{}; }}",
                target.loop_id.0
            ));
            self.line(&format!("continue {};", target.continue_label));
            self.dedent();
            self.line("}");
        }
        self.dedent();
        self.line("}");
        self.line("throw $tsp_effect_jump;");
        self.dedent();
        self.line("}");
    }
}
