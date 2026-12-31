//! C emission for the runtime-backed scalar fast functions.

use std::collections::{HashMap, HashSet};

use tsp_ir::{CoreBinaryOp, CoreExpr, CoreExprKind, CoreFunction, CoreStmt, CoreUnaryOp, FuncId};

use super::super::c_string_literal;
use super::super::scalar::{binary_c, literal_c, truthy_c, unary_c, ScalarBackend};
use super::super::CEmitter;
use super::analyze::{FastFunction, FastKind, FastSignature};

pub(crate) fn emit_function(emitter: &CEmitter, function: &CoreFunction) -> Option<String> {
    let fast = emitter.fast_functions.get(&function.id)?;
    let signature = &fast.signature;
    let params = function
        .params
        .iter()
        .zip(&signature.params)
        .map(|(param, kind)| {
            kind.c_type()
                .map(|text| format!("{text} v{}", param.local.0))
        })
        .collect::<Option<Vec<_>>>()?
        .join(", ");
    let params = if params.is_empty() {
        "void".to_string()
    } else {
        params
    };
    let mut body = FastBodyEmitter {
        function: fast,
        signature,
        functions: &emitter.fast_functions,
        out: String::new(),
        indent: 1,
        temps: Vec::new(),
        loops: Vec::new(),
        loop_counter: 0,
    };
    body.emit_stmts(&function.body)?;
    match signature.result {
        FastKind::Void => body.line("return;"),
        _ => body.line("tsp_trap(\"missing return value\");"),
    }
    let mut code = format!(
        "static {} {}({}) {{\n",
        signature.result.c_type().unwrap_or("void"),
        fast.name,
        params
    );
    for param in &function.params {
        code.push_str(&format!("  (void)v{};\n", param.local.0));
    }
    let mut local_types = fast.local_types.iter().collect::<Vec<_>>();
    local_types.sort_by_key(|(local, _)| local.0);
    let parameter_ids = function
        .params
        .iter()
        .map(|param| param.local)
        .collect::<HashSet<_>>();
    for (local, kind) in local_types {
        if parameter_ids.contains(local) {
            continue;
        }
        code.push_str(&format!(
            "  {} v{} = {};\n  (void)v{};\n",
            kind.c_type()?,
            local.0,
            kind.zero()?,
            local.0
        ));
    }
    for (index, kind) in body.temps.iter().copied().enumerate() {
        code.push_str(&format!(
            "  {} t{index} = {};\n  (void)t{index};\n",
            kind.c_type()?,
            kind.zero()?
        ));
    }
    code.push_str(&body.out);
    code.push_str("}\n\n");

    let function_name = emitter.func_c_name(function.id);
    code.push_str(&format!(
        "TspValue {function_name}(TspValue self, TspValue closure, uint32_t argc, TspValue *args) {{\n"
    ));
    code.push_str("  (void)self; (void)closure; (void)argc; (void)args;\n");
    let arguments = signature
        .params
        .iter()
        .enumerate()
        .map(|(index, kind)| {
            let value = format!("(argc > {index}u ? args[{index}] : tsp_undefined())");
            kind.unbox(&value)
        })
        .collect::<Option<Vec<_>>>()?;
    let call = format!("{}({})", fast.name, arguments.join(", "));
    match signature.result {
        FastKind::Void => {
            code.push_str(&format!("  {call};\n"));
            code.push_str("  return tsp_undefined();\n");
        }
        kind => {
            code.push_str(&format!("  {} result = {call};\n", kind.c_type()?));
            code.push_str(&format!("  return {};\n", kind.boxed("result")?));
        }
    }
    code.push_str("}\n");
    Some(code)
}

/// Emits a direct call from the runtime-backed emitter.  Arguments are
/// evaluated once in source order, converted at the native boundary, and the
/// result is boxed back into the destination slot.  Returning `false` leaves
/// the caller on the ordinary `TspValue` call path.
pub(crate) fn emit_direct_call(
    emitter: &mut CEmitter,
    function: FuncId,
    args: &[CoreExpr],
    dest: usize,
) -> bool {
    let Some(fast) = emitter.fast_functions.get(&function) else {
        return false;
    };
    if fast.signature.params.len() != args.len()
        || args
            .iter()
            .any(|arg| matches!(arg.kind, CoreExprKind::Spread { .. }))
    {
        return false;
    }
    let name = fast.name.clone();
    let signature = fast.signature.clone();
    let mut argument_slots = Vec::with_capacity(args.len());
    for arg in args {
        let slot = emitter.alloc_temp();
        emitter.emit_expr(arg, slot);
        argument_slots.push(slot);
    }
    let arguments = signature
        .params
        .iter()
        .zip(argument_slots)
        .map(|(kind, slot)| kind.unbox(&format!("slots[{slot}]")))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default();
    if arguments.len() != args.len() {
        return false;
    }
    let call = format!("{name}({})", arguments.join(", "));
    match signature.result {
        FastKind::Void => emitter.line(&format!("{call}; slots[{dest}] = tsp_undefined();")),
        kind => {
            let Some(boxed) = kind.boxed(&call) else {
                return false;
            };
            emitter.line(&format!("slots[{dest}] = {boxed};"));
        }
    }
    true
}

struct LoopEmit {
    id: tsp_ir::LoopId,
    break_label: String,
    continue_label: String,
    break_used: bool,
    continue_used: bool,
}

struct FastBodyEmitter<'a> {
    function: &'a FastFunction,
    signature: &'a FastSignature,
    functions: &'a HashMap<FuncId, FastFunction>,
    out: String,
    indent: usize,
    temps: Vec<FastKind>,
    loops: Vec<LoopEmit>,
    loop_counter: u32,
}

impl FastBodyEmitter<'_> {
    fn line(&mut self, text: &str) {
        for _ in 0..self.indent {
            self.out.push_str("  ");
        }
        self.out.push_str(text);
        self.out.push('\n');
    }

    fn alloc_temp(&mut self, kind: FastKind) -> Option<String> {
        let index = self.temps.len();
        self.temps.push(kind);
        Some(format!("t{index}"))
    }

    fn expr_kind(&self, expr: &CoreExpr) -> Option<FastKind> {
        self.function.expression_types.get(&expr.ty).copied()
    }

    fn emit_value(&mut self, expr: &CoreExpr) -> Option<String> {
        let kind = self.expr_kind(expr)?;
        if !kind.is_value() {
            return None;
        }
        let target = self.alloc_temp(kind)?;
        self.emit_expr(expr, Some(&target))?;
        Some(target)
    }

    fn emit_expr(&mut self, expr: &CoreExpr, target: Option<&str>) -> Option<FastKind> {
        let kind = self.expr_kind(expr)?;
        if !kind.is_value() {
            if target.is_some() {
                return None;
            }
            self.emit_void(expr)?;
            return Some(FastKind::Void);
        }
        let target = match target {
            Some(target) => target.to_string(),
            None => self.alloc_temp(kind)?,
        };
        match &expr.kind {
            CoreExprKind::Const(value) => {
                let (_, literal) = literal_c(value, ScalarBackend::Fast)?;
                self.line(&format!("{target} = {literal};"));
            }
            CoreExprKind::Local(local) => self.line(&format!("{target} = v{};", local.0)),
            CoreExprKind::Unary { op, operand } => self.emit_unary(*op, operand, &target)?,
            CoreExprKind::Binary { op, left, right } => {
                self.emit_binary(*op, left, right, &target)?
            }
            CoreExprKind::Call { callee, args } => {
                let CoreExprKind::FuncRef(function) = callee.kind else {
                    return None;
                };
                self.emit_call(function, args, Some(&target))?;
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                let condition = self.emit_value(cond)?;
                let condition_kind = self.expr_kind(cond)?;
                self.line(&format!(
                    "if ({}) {{",
                    truthy_c(condition_kind, &condition, ScalarBackend::Fast)?
                ));
                self.indent += 1;
                self.emit_expr(then_expr, Some(&target))?;
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                self.emit_expr(else_expr, Some(&target))?;
                self.indent -= 1;
                self.line("}");
            }
            CoreExprKind::BlockExpr { stmts, tail } => {
                self.line("{");
                self.indent += 1;
                self.emit_stmts(stmts)?;
                self.emit_expr(tail, Some(&target))?;
                self.indent -= 1;
                self.line("}");
            }
            _ => return None,
        }
        Some(kind)
    }

    fn emit_void(&mut self, expr: &CoreExpr) -> Option<()> {
        match &expr.kind {
            CoreExprKind::Call { callee, args } => {
                let CoreExprKind::FuncRef(function) = callee.kind else {
                    return None;
                };
                self.emit_call(function, args, None)
            }
            CoreExprKind::BlockExpr { stmts, tail } => {
                self.line("{");
                self.indent += 1;
                self.emit_stmts(stmts)?;
                self.emit_expr(tail, None)?;
                self.indent -= 1;
                self.line("}");
                Some(())
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                let condition = self.emit_value(cond)?;
                let condition_kind = self.expr_kind(cond)?;
                self.line(&format!(
                    "if ({}) {{",
                    truthy_c(condition_kind, &condition, ScalarBackend::Fast)?
                ));
                self.indent += 1;
                self.emit_expr(then_expr, None)?;
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                self.emit_expr(else_expr, None)?;
                self.indent -= 1;
                self.line("}");
                Some(())
            }
            _ => None,
        }
    }

    fn emit_call(
        &mut self,
        function: FuncId,
        args: &[CoreExpr],
        target: Option<&str>,
    ) -> Option<()> {
        let signature = self.function_signature(function)?.clone();
        if signature.params.len() != args.len() {
            return None;
        }
        let mut arguments = Vec::with_capacity(args.len());
        for (arg, expected) in args.iter().zip(&signature.params) {
            if self.expr_kind(arg)? != *expected {
                return None;
            }
            arguments.push(self.emit_value(arg)?);
        }
        let callee = self.fast_name(function)?;
        let call = format!("{callee}({})", arguments.join(", "));
        if signature.result == FastKind::Void {
            if target.is_some() {
                return None;
            }
            self.line(&format!("{call};"));
        } else {
            let target = target?;
            self.line(&format!("{target} = {call};"));
        }
        Some(())
    }

    fn function_signature(&self, function: FuncId) -> Option<&FastSignature> {
        self.functions.get(&function).map(|item| &item.signature)
    }

    fn fast_name(&self, function: FuncId) -> Option<&str> {
        self.functions.get(&function).map(|item| item.name.as_str())
    }

    fn emit_unary(&mut self, op: CoreUnaryOp, operand: &CoreExpr, target: &str) -> Option<()> {
        let kind = self.expr_kind(operand)?;
        let operand = self.emit_value(operand)?;
        let expression = if op == CoreUnaryOp::BoolNot {
            format!("(!({}))", truthy_c(kind, &operand, ScalarBackend::Fast)?)
        } else {
            unary_c(op, kind, &operand, ScalarBackend::Fast)?
        };
        self.line(&format!("{target} = {expression};"));
        Some(())
    }

    fn emit_binary(
        &mut self,
        op: CoreBinaryOp,
        left: &CoreExpr,
        right: &CoreExpr,
        target: &str,
    ) -> Option<()> {
        if matches!(op, CoreBinaryOp::LogicalAnd | CoreBinaryOp::LogicalOr) {
            let left_kind = self.expr_kind(left)?;
            let left = self.emit_value(left)?;
            let left_truthy = truthy_c(left_kind, &left, ScalarBackend::Fast)?;
            let (branch, shortcut) = if op == CoreBinaryOp::LogicalAnd {
                (format!("if ({left_truthy}) {{"), "false")
            } else {
                (format!("if (!({left_truthy})) {{"), "true")
            };
            self.line(&branch);
            self.indent += 1;
            let right_kind = self.expr_kind(right)?;
            let right = self.emit_value(right)?;
            let right_truthy = truthy_c(right_kind, &right, ScalarBackend::Fast)?;
            self.line(&format!("{target} = {right_truthy};"));
            self.indent -= 1;
            self.line("} else {");
            self.indent += 1;
            self.line(&format!("{target} = {shortcut};"));
            self.indent -= 1;
            self.line("}");
            return Some(());
        }
        let left_kind = self.expr_kind(left)?;
        let right_kind = self.expr_kind(right)?;
        let left = self.emit_value(left)?;
        let right = self.emit_value(right)?;
        let expression = binary_c(
            op,
            left_kind,
            right_kind,
            &left,
            &right,
            ScalarBackend::Fast,
        )?;
        self.line(&format!("{target} = {};", expression.code));
        Some(())
    }

    fn emit_stmts(&mut self, stmts: &[CoreStmt]) -> Option<()> {
        stmts.iter().try_for_each(|stmt| self.emit_stmt(stmt))
    }

    fn emit_stmt(&mut self, stmt: &CoreStmt) -> Option<()> {
        match stmt {
            CoreStmt::Let { local, init, .. } => {
                let init = init.as_ref()?;
                let kind = self.function.local_types.get(local).copied()?;
                if self.expr_kind(init)? != kind {
                    return None;
                }
                self.emit_expr(init, Some(&format!("v{}", local.0)))?;
            }
            CoreStmt::Assign { target, value } => {
                let tsp_ir::CoreTarget::Local(local) = target else {
                    return None;
                };
                let kind = self.function.local_types.get(local).copied()?;
                if self.expr_kind(value)? != kind {
                    return None;
                }
                self.emit_expr(value, Some(&format!("v{}", local.0)))?;
            }
            CoreStmt::Expr(expr) => {
                self.emit_expr(expr, None)?;
            }
            CoreStmt::Block(stmts) => {
                self.line("{");
                self.indent += 1;
                self.emit_stmts(stmts)?;
                self.indent -= 1;
                self.line("}");
            }
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                let condition = self.emit_value(cond)?;
                let kind = self.expr_kind(cond)?;
                self.line(&format!(
                    "if ({}) {{",
                    truthy_c(kind, &condition, ScalarBackend::Fast)?
                ));
                self.indent += 1;
                self.emit_stmts(then_branch)?;
                self.indent -= 1;
                if else_branch.is_empty() {
                    self.line("}");
                } else {
                    self.line("} else {");
                    self.indent += 1;
                    self.emit_stmts(else_branch)?;
                    self.indent -= 1;
                    self.line("}");
                }
            }
            CoreStmt::Loop {
                id,
                cond,
                body,
                step,
            } => self.emit_loop(*id, cond.as_ref(), body, step)?,
            CoreStmt::Break(target) => self.emit_loop_control(*target, true)?,
            CoreStmt::Continue(target) => self.emit_loop_control(*target, false)?,
            CoreStmt::Return(value) => self.emit_return(value.as_ref())?,
            CoreStmt::Trap { message, .. } => {
                self.line(&format!("tsp_trap({});", c_string_literal(message)));
            }
            CoreStmt::Try { .. } | CoreStmt::Throw(_) => return None,
        }
        Some(())
    }

    fn emit_return(&mut self, value: Option<&CoreExpr>) -> Option<()> {
        match self.signature.result {
            FastKind::Void => {
                if let Some(value) = value {
                    if self.expr_kind(value)?.is_value() {
                        return None;
                    }
                    self.emit_expr(value, None)?;
                }
                self.line("return;");
            }
            expected => {
                let value = value?;
                if self.expr_kind(value)? != expected {
                    return None;
                }
                let value = self.emit_value(value)?;
                self.line(&format!("return {value};"));
            }
        }
        Some(())
    }

    fn emit_loop_control(&mut self, target: Option<tsp_ir::LoopId>, is_break: bool) -> Option<()> {
        let Some(index) = self
            .loops
            .iter()
            .rposition(|loop_emit| target.is_none() || target == Some(loop_emit.id))
        else {
            let message = if is_break {
                "break outside loop"
            } else {
                "continue outside loop"
            };
            self.line(&format!("tsp_trap(\"{message}\");"));
            return Some(());
        };
        let label = if is_break {
            let loop_emit = &mut self.loops[index];
            loop_emit.break_used = true;
            loop_emit.break_label.clone()
        } else {
            let loop_emit = &mut self.loops[index];
            loop_emit.continue_used = true;
            loop_emit.continue_label.clone()
        };
        self.line(&format!("goto {label};"));
        Some(())
    }

    fn emit_loop(
        &mut self,
        id: tsp_ir::LoopId,
        cond: Option<&CoreExpr>,
        body: &[CoreStmt],
        step: &[CoreStmt],
    ) -> Option<()> {
        let uid = self.loop_counter;
        self.loop_counter += 1;
        let condition_label = format!("tsp_fast_loop_{uid}_condition");
        let break_label = format!("tsp_fast_loop_{uid}_break");
        let continue_label = format!("tsp_fast_loop_{uid}_continue");
        self.loops.push(LoopEmit {
            id,
            break_label: break_label.clone(),
            continue_label: continue_label.clone(),
            break_used: false,
            continue_used: false,
        });
        let head = self.capture_output(|this| {
            if let Some(cond) = cond {
                let condition = this.emit_value(cond)?;
                let kind = this.expr_kind(cond)?;
                this.line(&format!(
                    "if (!({})) {{",
                    truthy_c(kind, &condition, ScalarBackend::Fast)?
                ));
                this.indent += 1;
                this.line(&format!("goto {break_label};"));
                this.indent -= 1;
                this.line("}");
            }
            Some(())
        })?;
        let body = self.capture_output(|this| this.emit_stmts(body))?;
        let step = self.capture_output(|this| this.emit_stmts(step))?;
        let loop_emit = self.loops.pop()?;
        self.line(&format!("{condition_label}: ;"));
        self.out.push_str(&head);
        self.out.push_str(&body);
        if loop_emit.continue_used {
            self.line(&format!("{continue_label}: ;"));
        }
        self.out.push_str(&step);
        self.line(&format!("goto {condition_label};"));
        if cond.is_some() || loop_emit.break_used {
            self.line(&format!("{break_label}: ;"));
        }
        Some(())
    }

    fn capture_output(&mut self, emit: impl FnOnce(&mut Self) -> Option<()>) -> Option<String> {
        let saved_output = std::mem::take(&mut self.out);
        let saved_indent = self.indent;
        let result = emit(self);
        let generated = std::mem::replace(&mut self.out, saved_output);
        self.indent = saved_indent;
        result.map(|()| generated)
    }
}
