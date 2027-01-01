//! Expression emission for every [`CoreExprKind`] shape.
//!
//! Every expression writes its result into a caller-provided slot (`dest`).
//! Operands are evaluated into fresh temporary slots first so that a local
//! slot used as `dest` can never be overwritten while another operand still
//! needs to read it.  Short-circuiting operators and optional chaining use
//! ordinary `if` statements; no `setjmp`/`longjmp` is ever emitted.

mod builtins;
mod calls;
mod literals;
mod ops;

use super::{c_string_literal, CEmitter};
use tsp_ir::{CoreExpr, CoreExprKind};

fn args_pointer(count: usize, base: usize) -> String {
    if count == 0 {
        "NULL".to_string()
    } else {
        format!("&slots[{base}]")
    }
}

impl CEmitter<'_> {
    /// Emits an expression used as a statement.
    pub(crate) fn emit_expr_statement(&mut self, expr: &CoreExpr) {
        let temp = self.alloc_temp();
        self.emit_expr(expr, temp);
    }

    pub(crate) fn emit_expr(&mut self, expr: &CoreExpr, dest: usize) {
        match &expr.kind {
            CoreExprKind::Const(value) => self.emit_const(value, dest),
            CoreExprKind::Local(local) => {
                let value = self.local_get_expr(*local);
                self.line(&format!("slots[{dest}] = {value};"));
            }
            CoreExprKind::Global(global) => {
                self.line(&format!("slots[{dest}] = tsp_globals[{}];", global.0));
            }
            CoreExprKind::FuncRef(func) => {
                let name = self.func_c_name(*func);
                self.line(&format!(
                    "slots[{dest}] = tsp_closure_new({name}, 0, NULL);"
                ));
            }
            CoreExprKind::ClassRef(class) => {
                self.line(&format!("slots[{dest}] = tsp_class_values[{}];", class.0));
            }
            CoreExprKind::This | CoreExprKind::Super => {
                let receiver = self.current_self_expr();
                self.line(&format!("slots[{dest}] = {receiver};"));
            }
            CoreExprKind::StdBuiltin { module, name } => {
                let entry = builtins::entry(module, name);
                self.line(&format!(
                    "slots[{dest}] = tsp_std_builtin({}, {entry});",
                    c_string_literal(name)
                ));
            }
            CoreExprKind::IsArray(value) => {
                let temp = self.alloc_temp();
                self.emit_expr(value, temp);
                self.line(&format!(
                    "slots[{dest}] = tsp_bool(tsp_is_obj_kind(slots[{temp}], TSP_OBJ_ARRAY));"
                ));
            }
            CoreExprKind::Unary { op, operand } => self.emit_unary(*op, operand, dest),
            CoreExprKind::Binary { op, left, right } => {
                self.emit_binary(*op, left, right, dest);
            }
            CoreExprKind::Call { callee, args } => self.emit_call(callee, args, dest),
            CoreExprKind::CallCap {
                callee,
                args,
                capabilities,
            } => self.emit_call_cap(callee, args, capabilities, dest),
            CoreExprKind::Spread { value, .. } => self.emit_expr(value, dest),
            CoreExprKind::CallMethod {
                object,
                method,
                optional,
                args,
            } => self.emit_call_method(object, method, *optional, args, dest),
            CoreExprKind::CallMethodCap {
                object,
                method,
                optional,
                args,
                capabilities,
            } => {
                self.emit_call_method_cap(object, method, *optional, args, capabilities, dest);
            }
            CoreExprKind::NewValue {
                callee,
                args,
                targets,
            } => {
                self.emit_new_value(callee, args, targets, dest);
            }
            CoreExprKind::NewValueCap {
                callee,
                args,
                targets,
                capabilities,
            } => {
                self.emit_new_value_cap(callee, args, targets, capabilities, dest);
            }
            CoreExprKind::New {
                class,
                ctor,
                is_super,
                args,
            } => {
                if *is_super {
                    self.emit_super_constructor_call(*class, *ctor, args);
                    self.line(&format!("slots[{dest}] = tsp_undefined();"));
                } else {
                    self.emit_new(*class, *ctor, args, dest);
                }
            }
            CoreExprKind::NewCap {
                class,
                ctor,
                is_super,
                args,
                capabilities,
            } => {
                self.emit_new_cap(*class, *ctor, *is_super, args, capabilities, dest);
            }
            CoreExprKind::Capability { key } => {
                self.line(&format!(
                    "slots[{dest}] = tsp_cap_get({});",
                    c_string_literal(&key.runtime_key())
                ));
                self.emit_pending_jump();
            }
            CoreExprKind::MemberGet {
                object,
                member,
                optional,
            } => self.emit_member_get(object, member, *optional, dest),
            CoreExprKind::MethodGroup {
                object,
                slots,
                optional,
            } => {
                self.emit_method_group(object, slots, *optional, dest);
            }
            CoreExprKind::IndexGet {
                object,
                index,
                optional,
            } => self.emit_index_get(object, index, *optional, dest),
            CoreExprKind::MakeArray(items) => {
                self.emit_make_sequence(items, dest, |count, pointer| {
                    format!("tsp_array_new({count}u, {pointer})")
                });
            }
            CoreExprKind::MakeTuple {
                is_readonly,
                elements,
            } => {
                let readonly = if *is_readonly { "true" } else { "false" };
                self.emit_make_sequence(elements, dest, |count, pointer| {
                    format!("tsp_tuple_new({count}u, {pointer}, {readonly})")
                });
            }
            CoreExprKind::MakeClosure { func, captures } => {
                self.emit_make_closure(*func, captures, dest);
            }
            CoreExprKind::MakeEnum {
                enum_id,
                variant,
                payload,
            } => self.emit_make_enum(*enum_id, *variant, payload, dest),
            CoreExprKind::EnumTag(value) => {
                self.emit_expr(value, dest);
                self.line(&format!("slots[{dest}] = tsp_enum_tag(slots[{dest}]);"));
                self.emit_pending_jump();
            }
            CoreExprKind::EnumField { value, index } => {
                self.emit_expr(value, dest);
                self.line(&format!(
                    "slots[{dest}] = tsp_enum_field(slots[{dest}], {}u);",
                    *index as u32
                ));
                self.emit_pending_jump();
            }
            CoreExprKind::InstanceOf { value, target } => {
                let desc = self.intern_type_desc(target);
                self.emit_expr(value, dest);
                self.line(&format!(
                    "slots[{dest}] = tsp_bool(tsp_instanceof(slots[{dest}], &tsp_type_{desc}));"
                ));
            }
            CoreExprKind::CheckedCast { value, target } => {
                let desc = self.intern_type_desc(target);
                self.emit_expr(value, dest);
                self.line(&format!(
                    "slots[{dest}] = tsp_checked_cast(slots[{dest}], &tsp_type_{desc});"
                ));
                self.emit_pending_jump();
            }
            CoreExprKind::Await(value) => {
                if self.current_is_async_sm || self.current_is_async_gen {
                    self.emit_expr(value, dest);
                    self.emit_await_slot(dest);
                } else {
                    self.emit_expr(value, dest);
                    self.line(&format!("slots[{dest}] = tsp_await(slots[{dest}]);"));
                    self.emit_pending_jump();
                }
            }
            CoreExprKind::Yield { delegate, value } => {
                self.emit_yield(*delegate, value.as_deref(), dest);
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                let cond_temp = self.alloc_temp();
                self.emit_expr(cond, cond_temp);
                self.line(&format!("if (tsp_truthy_inline(slots[{cond_temp}])) {{"));
                self.indent += 1;
                self.emit_expr(then_expr, dest);
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                self.emit_expr(else_expr, dest);
                self.indent -= 1;
                self.line("}");
            }
            CoreExprKind::BlockExpr { stmts, tail } => {
                self.line("{");
                self.indent += 1;
                for stmt in stmts {
                    self.emit_stmt(stmt);
                }
                self.emit_expr(tail, dest);
                self.indent -= 1;
                self.line("}");
            }
            CoreExprKind::CallEffect { callee, args, .. } => {
                self.emit_call(callee, args, dest);
            }
            CoreExprKind::PerformEffect {
                effect_id,
                operation,
                args,
            } => self.emit_perform_effect(*effect_id, operation, args, dest),
            CoreExprKind::ResumeEffect {
                value, is_throw, ..
            } => self.emit_resume_effect(value, *is_throw, dest),
            CoreExprKind::EffectControlValue { value } => match value {
                Some(value) => self.emit_expr(value, dest),
                None => self.line(&format!("slots[{dest}] = tsp_undefined();")),
            },
        }
        if matches!(
            &expr.kind,
            CoreExprKind::Call { .. }
                | CoreExprKind::CallCap { .. }
                | CoreExprKind::CallEffect { .. }
                | CoreExprKind::CallMethod { .. }
                | CoreExprKind::CallMethodCap { .. }
        ) {
            self.emit_effect_call_delegate(dest);
        }
    }
}
