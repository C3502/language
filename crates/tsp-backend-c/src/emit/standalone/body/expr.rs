//! Expression lowering for the standalone body emitter.

use tsp_ir::{ClassId, CoreBinaryOp, CoreConst, CoreExpr, CoreExprKind, CoreUnaryOp, FuncId};

use super::super::super::c_string_literal;
use super::super::super::scalar::{binary_c, literal_c, unary_c, ScalarBackend};
use super::super::emit_c::{constructor_name, function_name, global_name, method_name};
use super::super::types::{array_elem_kind, array_suffix, FieldInfo, Signature, ValueKind};
use super::BodyEmitter;

impl<'a> BodyEmitter<'a> {
    pub(crate) fn emit_value(&mut self, expr: &CoreExpr) -> Option<String> {
        let kind = self.expr_kind(expr)?;
        if !kind.is_value() {
            return None;
        }
        let target = self.alloc_temp(kind)?;
        self.emit_expr(expr, Some(&target))?;
        Some(target)
    }

    pub(crate) fn emit_expr(&mut self, expr: &CoreExpr, dest: Option<&str>) -> Option<ValueKind> {
        let kind = self.expr_kind(expr)?;
        if !kind.is_value() {
            if dest.is_some() {
                return None;
            }
            self.emit_void_expr(expr)?;
            return Some(ValueKind::Void);
        }
        let target = match dest {
            Some(dest) => dest.to_string(),
            None => self.alloc_temp(kind)?,
        };
        match &expr.kind {
            CoreExprKind::Const(value) => {
                let (_, literal) = literal_c(value, ScalarBackend::Standalone)?;
                self.line(&format!("{target} = {literal};"));
            }
            CoreExprKind::Local(local) => self.line(&format!("{target} = v{};", local.0)),
            CoreExprKind::Global(global) => {
                self.line(&format!("{target} = {};", global_name(*global)));
            }
            CoreExprKind::This => self.line(&format!("{target} = self;")),
            CoreExprKind::Unary { op, operand } => self.emit_unary(*op, operand, &target)?,
            CoreExprKind::Binary { op, left, right } => {
                self.emit_binary(*op, left, right, &target)?
            }
            CoreExprKind::Call { callee, args } => {
                let CoreExprKind::FuncRef(function) = callee.kind else {
                    return None;
                };
                self.emit_direct_call(function, args, Some(&target))?;
            }
            CoreExprKind::CallMethod {
                object,
                method,
                optional: false,
                args,
            } => {
                if matches!(
                    object.kind,
                    CoreExprKind::StdBuiltin {
                        ref module,
                        ref name
                    } if module == "std/process" && name == "Console"
                ) && matches!(method.as_str(), "info" | "warn" | "error")
                {
                    self.emit_console(method, args, Some(&target))?;
                } else {
                    self.emit_method_call(object, method, args, Some(&target))?;
                }
            }
            CoreExprKind::New {
                class, ctor, args, ..
            } => {
                let signature = if let Some(ctor) = ctor {
                    self.solution.signatures.get(ctor)?.clone()
                } else {
                    Signature {
                        params: Vec::new(),
                        result: ValueKind::Class(*class),
                    }
                };
                if signature.params.len() != args.len() {
                    return None;
                }
                let mut values = Vec::with_capacity(args.len());
                for (arg, expected) in args.iter().zip(&signature.params) {
                    if self.expr_kind(arg)? != *expected {
                        return None;
                    }
                    values.push(self.emit_value(arg)?);
                }
                let call = format!("{}({})", constructor_name(*class), values.join(", "));
                self.line(&format!("{target} = {call};"));
            }
            CoreExprKind::MakeArray(items) => {
                let ValueKind::Array(elem) = kind else {
                    return None;
                };
                let suffix = array_suffix(elem);
                let element_kind = array_elem_kind(elem);
                self.line(&format!(
                    "{target} = tsp_sa_arr_{suffix}_new({}u);",
                    items.len()
                ));
                for (index, item) in items.iter().enumerate() {
                    if self.expr_kind(item)? != element_kind {
                        return None;
                    }
                    let value = self.emit_value(item)?;
                    self.line(&format!("{target}->data[{index}u] = {value};"));
                }
            }
            CoreExprKind::MemberGet { object, member, .. } => {
                let object_kind = self.expr_kind(object)?;
                let object = self.emit_value(object)?;
                match object_kind {
                    ValueKind::Class(class) => {
                        let field = self.field_index(class, member)?;
                        self.line(&format!("{target} = {object}->f{field};"));
                    }
                    ValueKind::Array(_) if member == "length" => {
                        self.line(&format!("{target} = (int64_t){object}->len;"));
                    }
                    _ => return None,
                }
            }
            CoreExprKind::IndexGet { object, index, .. } => {
                let ValueKind::Array(elem) = self.expr_kind(object)? else {
                    return None;
                };
                if self.expr_kind(index)? != ValueKind::Int {
                    return None;
                }
                let object = self.emit_value(object)?;
                let index = self.emit_value(index)?;
                self.line(&format!(
                    "{target} = tsp_sa_arr_{}_get({object}, {index});",
                    array_suffix(elem)
                ));
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                let condition = self.emit_value(cond)?;
                let condition_kind = self.expr_kind(cond)?;
                self.line(&format!("if ({}) {{", condition_kind.truthy_c(&condition)?));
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

    pub(crate) fn emit_void_expr(&mut self, expr: &CoreExpr) -> Option<()> {
        match &expr.kind {
            CoreExprKind::Call { callee, args } => {
                let CoreExprKind::FuncRef(function) = callee.kind else {
                    return None;
                };
                self.emit_direct_call(function, args, None)
            }
            CoreExprKind::CallMethod {
                object,
                method,
                optional: false,
                args,
            } => {
                if matches!(
                    object.kind,
                    CoreExprKind::StdBuiltin {
                        ref module,
                        ref name
                    } if module == "std/process" && name == "Console"
                ) && matches!(method.as_str(), "info" | "warn" | "error")
                {
                    return self.emit_console(method, args, None);
                }
                if method == "pop" {
                    let ValueKind::Array(elem) = self.expr_kind(object)? else {
                        return None;
                    };
                    if !args.is_empty() {
                        return None;
                    }
                    let object = self.emit_value(object)?;
                    self.line(&format!(
                        "(void)tsp_sa_arr_{}_pop({object});",
                        array_suffix(elem)
                    ));
                    return Some(());
                }
                self.emit_method_call(object, method, args, None)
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
                let kind = self.expr_kind(cond)?;
                self.line(&format!("if ({}) {{", kind.truthy_c(&condition)?));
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

    pub(crate) fn field_index(&self, class: ClassId, member: &str) -> Option<usize> {
        self.solution
            .classes
            .get(&class)?
            .fields
            .iter()
            .position(|field| field.name == member)
    }

    pub(crate) fn field_info(&self, class: ClassId, member: &str) -> Option<&FieldInfo> {
        self.solution
            .classes
            .get(&class)?
            .fields
            .iter()
            .find(|field| field.name == member)
    }

    pub(crate) fn emit_direct_call(
        &mut self,
        function: FuncId,
        args: &[CoreExpr],
        target: Option<&str>,
    ) -> Option<()> {
        let signature = self.solution.signatures.get(&function)?.clone();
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
        let function = self.program.function(function)?;
        let call = format!("{}({})", function_name(function), arguments.join(", "));
        match signature.result {
            ValueKind::Void => {
                if target.is_some() {
                    return None;
                }
                self.line(&format!("{call};"));
            }
            ValueKind::Undefined => {
                let target = target?;
                self.line(&format!("{call};"));
                self.line(&format!("{target} = UINT8_C(0);"));
            }
            _ => {
                let target = target?;
                self.line(&format!("{target} = {call};"));
            }
        }
        Some(())
    }

    pub(crate) fn emit_method_call(
        &mut self,
        object: &CoreExpr,
        method: &str,
        args: &[CoreExpr],
        target: Option<&str>,
    ) -> Option<()> {
        let object_kind = self.expr_kind(object)?;
        if let ValueKind::Array(elem) = object_kind {
            if method != "push" || args.len() != 1 {
                return None;
            }
            if self.expr_kind(&args[0])? != array_elem_kind(elem) {
                return None;
            }
            let receiver = self.emit_value(object)?;
            let value = self.emit_value(&args[0])?;
            let call = format!(
                "tsp_sa_arr_{}_push({receiver}, {value})",
                array_suffix(elem)
            );
            if let Some(target) = target {
                self.line(&format!("{target} = {call};"));
            } else {
                self.line(&format!("(void){call};"));
            }
            return Some(());
        }
        let ValueKind::Class(class) = object_kind else {
            return None;
        };
        let function_id = *self.solution.classes.get(&class)?.methods.get(method)?;
        let signature = self.solution.signatures.get(&function_id)?.clone();
        if signature.params.len() != args.len() {
            return None;
        }
        let receiver = self.emit_value(object)?;
        let mut arguments = Vec::with_capacity(args.len() + 1);
        arguments.push(receiver);
        for (arg, expected) in args.iter().zip(&signature.params) {
            if self.expr_kind(arg)? != *expected {
                return None;
            }
            arguments.push(self.emit_value(arg)?);
        }
        let function = self.program.function(function_id)?;
        let call = format!("{}({})", method_name(function), arguments.join(", "));
        match signature.result {
            ValueKind::Void => {
                if target.is_some() {
                    return None;
                }
                self.line(&format!("{call};"));
            }
            _ => {
                let target = target?;
                self.line(&format!("{target} = {call};"));
            }
        }
        Some(())
    }

    pub(crate) fn emit_unary(
        &mut self,
        op: CoreUnaryOp,
        operand: &CoreExpr,
        target: &str,
    ) -> Option<()> {
        let kind = self.expr_kind(operand)?;
        let operand = self.emit_value(operand)?;
        let expression = match op {
            CoreUnaryOp::BoolNot => {
                let truthy = kind.truthy_c(&operand)?;
                format!("(!({truthy}))")
            }
            _ => unary_c(op, kind.scalar()?, &operand, ScalarBackend::Standalone)?,
        };
        self.line(&format!("{target} = {expression};"));
        Some(())
    }

    pub(crate) fn emit_binary(
        &mut self,
        op: CoreBinaryOp,
        left: &CoreExpr,
        right: &CoreExpr,
        target: &str,
    ) -> Option<()> {
        if matches!(op, CoreBinaryOp::LogicalAnd | CoreBinaryOp::LogicalOr) {
            let left_kind = self.expr_kind(left)?;
            let left = self.emit_value(left)?;
            let left_truthy = left_kind.truthy_c(&left)?;
            let (branch, shortcut) = if op == CoreBinaryOp::LogicalAnd {
                (format!("if ({left_truthy}) {{"), "false")
            } else {
                (format!("if (!({left_truthy})) {{"), "true")
            };
            self.line(&branch);
            self.indent += 1;
            let right_kind = self.expr_kind(right)?;
            let right = self.emit_value(right)?;
            self.line(&format!("{target} = {};", right_kind.truthy_c(&right)?));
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
        let binary = binary_c(
            op,
            left_kind.scalar()?,
            right_kind.scalar()?,
            &left,
            &right,
            ScalarBackend::Standalone,
        )?;
        self.uses_math |= binary.needs_math;
        self.line(&format!("{target} = {};", binary.code));
        Some(())
    }

    pub(crate) fn emit_console(
        &mut self,
        method: &str,
        args: &[CoreExpr],
        target: Option<&str>,
    ) -> Option<()> {
        let stream = if method == "info" { "stdout" } else { "stderr" };
        let mut printed = Vec::with_capacity(args.len());
        for arg in args {
            match &arg.kind {
                CoreExprKind::Const(CoreConst::String(value)) => {
                    printed.push((ValueKind::String, c_string_literal(value)));
                }
                CoreExprKind::CallMethod {
                    object,
                    method,
                    optional: false,
                    args,
                } if method == "toString" && args.is_empty() => {
                    let kind = self.expr_kind(object)?;
                    if !matches!(
                        kind,
                        ValueKind::Int | ValueKind::Float | ValueKind::Bool | ValueKind::String
                    ) {
                        return None;
                    }
                    let value = self.emit_value(object)?;
                    printed.push((kind, value));
                }
                _ => return None,
            }
        }
        for (index, (kind, value)) in printed.iter().enumerate() {
            if index > 0 {
                self.line(&format!("fputc(' ', {stream});"));
            }
            match kind {
                ValueKind::Int => self.line(&format!("tsp_sa_print_int({stream}, {value});")),
                ValueKind::Float => self.line(&format!("tsp_sa_print_float({stream}, {value});")),
                ValueKind::Bool => self.line(&format!("tsp_sa_print_bool({stream}, {value});")),
                ValueKind::String => self.line(&format!("tsp_sa_print_string({stream}, {value});")),
                _ => return None,
            }
        }
        self.line(&format!("fputc('\\n', {stream});"));
        self.line(&format!("fflush({stream});"));
        if let Some(target) = target {
            self.line(&format!("{target} = UINT8_C(0);"));
        }
        Some(())
    }
}
