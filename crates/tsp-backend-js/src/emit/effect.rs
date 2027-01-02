//! Algebraic-effect `try ... catch (Eff.op(...), ctx)` emission.
//!
//! The generated handler driver is a nested generator that steps the
//! synthetic try-body stepper, intercepts matching pending operations, and
//! forwards every unmatched operation to the enclosing handler. Resuming the
//! continuation re-enters the same body stepper, which gives deep-handler
//! semantics without allocating a Promise in synchronous code.

use tsp_ir::{effect_clause_is_tail_resumptive, CoreExpr, EffectCatchClause, LocalId};

use super::names::js_string_literal;
use super::stmt::{LocalScope, LoopTarget};
use super::EffectDriverCtx;
use super::JsEmitter;

impl JsEmitter<'_> {
    pub(super) fn emit_try_effect(
        &mut self,
        body: &CoreExpr,
        clauses: &[EffectCatchClause],
        result: LocalId,
        error_local: Option<LocalId>,
        is_async: bool,
    ) {
        // A handler emitted inside an async effect stepper delegates calls
        // through the async effect helpers, so its driver must also be an
        // async generator. A synchronous driver cannot `yield*` an async
        // generator returned by `__tsp_effect_delegate_value_async`.
        let is_async = is_async || self.effect_stepper_async;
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
        let loop_label = format!("$tsp_effect_loop_{seq}");
        self.line(&format!("{loop_label}: while (true) {{"));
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
        self.line("if (__tsp_is_internal_throw($tsp_error)) throw $tsp_error;");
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
                "if (__tsp_effect_is_request($tsp_pending) && $tsp_pending.effect === {} && $tsp_pending.op === {}) {{",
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
            let aborted_name = format!("$tsp_aborted_{seq}_{clause_index}");
            let cleanup_name = format!("$tsp_cleanup_error_{seq}_{clause_index}");
            let retreat = if is_async {
                "(await $tsp_body.return());"
            } else {
                "$tsp_body.return();"
            };
            self.line(&format!("let {resumed_name} = false;"));
            self.line(&format!("let {aborted_name} = false;"));
            let tail_loop = if effect_clause_is_tail_resumptive(clause, result) {
                Some(loop_label.clone())
            } else {
                None
            };
            self.effect_drivers.push(EffectDriverCtx {
                driver: driver.clone(),
                body: "$tsp_body".to_string(),
                resumed: Some(resumed_name.clone()),
                tail_loop,
            });
            self.line("try {");
            self.indent();
            self.line("try {");
            self.indent();
            self.emit_stmts(body);
            self.dedent();
            self.line("} catch ($tsp_handler_error) {");
            self.indent();
            // Preserve the handler error when aborting the suspended
            // continuation: a throwing disposer in the body is chained
            // behind it instead of replacing it, matching the native
            // runtime's `tsp_dispose_chain(handler_error, cleanup_error)`.
            self.line(&format!("if (!{resumed_name}) {{"));
            self.indent();
            self.line(&format!("{aborted_name} = true;"));
            self.line("try {");
            self.indent();
            self.line(retreat);
            self.dedent();
            self.line(&format!("}} catch ({cleanup_name}) {{"));
            self.indent();
            self.line(&format!(
                "throw __tsp_dispose_chain($tsp_handler_error, {cleanup_name});"
            ));
            self.dedent();
            self.line("}");
            self.dedent();
            self.line("}");
            self.line("throw $tsp_handler_error;");
            self.dedent();
            self.line("}");
            self.dedent();
            self.line("} finally {");
            self.indent();
            self.line(&format!("if (!{resumed_name} && !{aborted_name}) {{"));
            self.indent();
            self.line(retreat);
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
        self.line("const $tsp_jump = __tsp_effect_jump_info($tsp_effect_jump);");
        self.line("if ($tsp_jump) {");
        self.indent();
        for target in &loops {
            self.line(&format!(
                "if ($tsp_jump.target === {}) {{",
                target.loop_id.0
            ));
            self.indent();
            self.line(&format!(
                "if ($tsp_jump.value === \"break\") {{ break __loop{}; }}",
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
