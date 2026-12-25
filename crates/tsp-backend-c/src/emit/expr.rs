//! Expression emission for every [`CoreExprKind`] shape.
//!
//! Every expression writes its result into a caller-provided slot (`dest`).
//! Operands are evaluated into fresh temporary slots first so that a local
//! slot used as `dest` can never be overwritten while another operand still
//! needs to read it.  Short-circuiting operators and optional chaining use
//! ordinary `if` statements; no `setjmp`/`longjmp` is ever emitted.

use tsp_ir::{
    ClassId, CoreBinaryOp, CoreConst, CoreExpr, CoreExprKind, CoreUnaryOp, FuncId,
    ITERATOR_RESULT_ENUM,
};

use super::decl::arity_bounds;
use super::{c_float_literal, c_int_literal, c_string_literal, CEmitter};

fn args_pointer(count: usize, base: usize) -> String {
    if count == 0 {
        "NULL".to_string()
    } else {
        format!("&slots[{base}]")
    }
}

impl CEmitter<'_> {
    /// Emits an expression used as a statement.  The IR lowers `super(...)`
    /// to a bare `New` of an ancestor class inside a constructor; that shape
    /// must dispatch the ancestor constructor on the current `this` rather
    /// than allocate a second object.
    pub(crate) fn emit_expr_statement(&mut self, expr: &CoreExpr) {
        if let CoreExprKind::New { class, ctor, args } = &expr.kind {
            if self.is_super_constructor_call(*class) {
                self.emit_super_constructor_call(*class, *ctor, args);
                return;
            }
        }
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
                self.line(&format!(
                    "slots[{dest}] = tsp_std_builtin({}, {});",
                    c_string_literal(module),
                    c_string_literal(name)
                ));
            }
            CoreExprKind::Unary { op, operand } => self.emit_unary(*op, operand, dest),
            CoreExprKind::Binary { op, left, right } => {
                self.emit_binary(*op, left, right, dest);
            }
            CoreExprKind::Call { callee, args } => self.emit_call(callee, args, dest),
            CoreExprKind::CallMethod {
                object,
                method,
                optional,
                args,
            } => self.emit_call_method(object, method, *optional, args, dest),
            CoreExprKind::New { class, ctor, args } => self.emit_new(*class, *ctor, args, dest),
            CoreExprKind::MemberGet {
                object,
                member,
                optional,
            } => self.emit_member_get(object, member, *optional, dest),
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
            }
            CoreExprKind::EnumField { value, index } => {
                self.emit_expr(value, dest);
                self.line(&format!(
                    "slots[{dest}] = tsp_enum_field(slots[{dest}], {}u);",
                    *index as u32
                ));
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
            }
            CoreExprKind::Await(value) => {
                self.emit_expr(value, dest);
                self.line(&format!("slots[{dest}] = tsp_await(slots[{dest}]);"));
            }
            CoreExprKind::Yield { value, .. } => {
                if let Some(value) = value {
                    let temp = self.alloc_temp();
                    self.emit_expr(value, temp);
                }
                self.line(&format!("slots[{dest}] = tsp_unsupported(\"yield\");"));
            }
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                let cond_temp = self.alloc_temp();
                self.emit_expr(cond, cond_temp);
                self.line(&format!("if (tsp_truthy(slots[{cond_temp}])) {{"));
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
        }
    }

    fn emit_const(&mut self, value: &CoreConst, dest: usize) {
        let rendered = match value {
            CoreConst::Int(number) => format!("tsp_int({})", c_int_literal(*number)),
            CoreConst::Float(bits) => {
                format!("tsp_float({})", c_float_literal(f64::from_bits(*bits)))
            }
            CoreConst::String(text) => format!(
                "tsp_str_from_literal({}, {}u)",
                c_string_literal(text),
                text.len()
            ),
            CoreConst::Bool(true) => "tsp_bool(true)".to_string(),
            CoreConst::Bool(false) => "tsp_bool(false)".to_string(),
            CoreConst::Null => "tsp_null()".to_string(),
            CoreConst::Undefined => "tsp_undefined()".to_string(),
            CoreConst::RegExp { .. } => "tsp_unsupported(\"RegExp\")".to_string(),
        };
        self.line(&format!("slots[{dest}] = {rendered};"));
    }

    fn emit_unary(&mut self, op: CoreUnaryOp, operand: &CoreExpr, dest: usize) {
        let operand_temp = self.alloc_temp();
        self.emit_expr(operand, operand_temp);
        let expression = match op {
            CoreUnaryOp::IntNeg => format!("tsp_ineg(slots[{operand_temp}])"),
            CoreUnaryOp::FloatNeg => format!("tsp_fneg(slots[{operand_temp}])"),
            CoreUnaryOp::BoolNot => {
                format!("tsp_bool(!tsp_truthy(slots[{operand_temp}]))")
            }
            CoreUnaryOp::IntBitNot => format!("tsp_bitnot(slots[{operand_temp}])"),
        };
        self.line(&format!("slots[{dest}] = {expression};"));
    }

    fn emit_binary(&mut self, op: CoreBinaryOp, left: &CoreExpr, right: &CoreExpr, dest: usize) {
        match op {
            CoreBinaryOp::LogicalAnd => {
                let left_temp = self.alloc_temp();
                self.emit_expr(left, left_temp);
                self.line(&format!("if (!tsp_truthy(slots[{left_temp}])) {{"));
                self.indent += 1;
                self.line(&format!("slots[{dest}] = tsp_bool(false);"));
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                let right_temp = self.alloc_temp();
                self.emit_expr(right, right_temp);
                self.line(&format!(
                    "slots[{dest}] = tsp_bool(tsp_truthy(slots[{right_temp}]));"
                ));
                self.indent -= 1;
                self.line("}");
                return;
            }
            CoreBinaryOp::LogicalOr => {
                let left_temp = self.alloc_temp();
                self.emit_expr(left, left_temp);
                self.line(&format!("if (tsp_truthy(slots[{left_temp}])) {{"));
                self.indent += 1;
                self.line(&format!("slots[{dest}] = tsp_bool(true);"));
                self.indent -= 1;
                self.line("} else {");
                self.indent += 1;
                let right_temp = self.alloc_temp();
                self.emit_expr(right, right_temp);
                self.line(&format!(
                    "slots[{dest}] = tsp_bool(tsp_truthy(slots[{right_temp}]));"
                ));
                self.indent -= 1;
                self.line("}");
                return;
            }
            CoreBinaryOp::NullishCoalesce => {
                self.emit_expr(left, dest);
                self.line(&format!("if (tsp_is_nullish(slots[{dest}])) {{"));
                self.indent += 1;
                self.emit_expr(right, dest);
                self.indent -= 1;
                self.line("}");
                return;
            }
            _ => {}
        }

        let left_temp = self.alloc_temp();
        let right_temp = self.alloc_temp();
        self.emit_expr(left, left_temp);
        self.emit_expr(right, right_temp);
        let expression = match op {
            CoreBinaryOp::IntAdd => format!("tsp_iadd(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::IntSub => format!("tsp_isub(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::IntMul => format!("tsp_imul(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::IntDiv => format!("tsp_idiv(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::IntRem => format!("tsp_irem(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::IntPow => format!("tsp_ipow(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::FloatAdd => format!("tsp_fadd(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::FloatSub => format!("tsp_fsub(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::FloatMul => format!("tsp_fmul(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::FloatDiv => format!("tsp_fdiv(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::FloatRem => format!("tsp_frem(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::FloatPow => format!("tsp_fpow(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::IntBitAnd => {
                format!("tsp_bitand(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntBitOr => format!("tsp_bitor(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::IntBitXor => {
                format!("tsp_bitxor(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::IntShl => format!("tsp_shl(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::IntShr => format!("tsp_shr(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::IntUshr => format!("tsp_ushr(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::StringConcat => {
                format!("tsp_str_concat(slots[{left_temp}], slots[{right_temp}])")
            }
            CoreBinaryOp::Eq => {
                format!("tsp_bool(tsp_eq(slots[{left_temp}], slots[{right_temp}]))")
            }
            CoreBinaryOp::Ne => {
                format!("tsp_bool(!tsp_eq(slots[{left_temp}], slots[{right_temp}]))")
            }
            CoreBinaryOp::Lt => format!("tsp_lt(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::Le => format!("tsp_le(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::Gt => format!("tsp_gt(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::Ge => format!("tsp_ge(slots[{left_temp}], slots[{right_temp}])"),
            CoreBinaryOp::LogicalAnd | CoreBinaryOp::LogicalOr | CoreBinaryOp::NullishCoalesce => {
                unreachable!("handled above")
            }
        };
        self.line(&format!("slots[{dest}] = {expression};"));
    }

    fn emit_call(&mut self, callee: &CoreExpr, args: &[CoreExpr], dest: usize) {
        if let Some(name) = builtin_call_name(callee) {
            self.emit_builtin_call(&name, args, dest);
            return;
        }
        if let CoreExprKind::FuncRef(func) = &callee.kind {
            let count = args.len();
            let base = self.alloc_temps(count);
            for (index, arg) in args.iter().enumerate() {
                self.emit_expr(arg, base + index);
            }
            let pointer = args_pointer(count, base);
            let function = self.func_c_name(*func);
            self.line(&format!(
                "slots[{dest}] = {function}(tsp_undefined(), NULL, {}u, {pointer});",
                count as u32
            ));
            return;
        }
        let callee_temp = self.alloc_temp();
        self.emit_expr(callee, callee_temp);
        let count = args.len();
        let base = self.alloc_temps(count);
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg, base + index);
        }
        let pointer = args_pointer(count, base);
        self.line(&format!(
            "slots[{dest}] = tsp_call_value(slots[{callee_temp}], {}u, {pointer});",
            count as u32
        ));
    }

    fn emit_builtin_call(&mut self, name: &str, args: &[CoreExpr], dest: usize) {
        let count = args.len();
        let base = self.alloc_temps(count);
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg, base + index);
        }
        let pointer = args_pointer(count, base);
        self.line(&format!(
            "slots[{dest}] = tsp_call_builtin_name({}, {}u, {pointer});",
            c_string_literal(name),
            count as u32
        ));
    }

    fn emit_call_method(
        &mut self,
        object: &CoreExpr,
        method: &str,
        optional: bool,
        args: &[CoreExpr],
        dest: usize,
    ) {
        if let Some(name) = builtin_call_name_from_method(object, method) {
            self.emit_builtin_call(&name, args, dest);
            return;
        }
        if matches!(object.kind, CoreExprKind::Super) {
            let Some(base) = self.super_base() else {
                self.line(&format!(
                    "tsp_trap({});",
                    c_string_literal(&format!(
                        "cannot call super method `{method}` without a base class"
                    ))
                ));
                self.line(&format!("slots[{dest}] = tsp_undefined();"));
                return;
            };
            let count = args.len();
            let base_temp = self.alloc_temps(count);
            for (index, arg) in args.iter().enumerate() {
                self.emit_expr(arg, base_temp + index);
            }
            let pointer = args_pointer(count, base_temp);
            if self.current_is_static {
                self.line(&format!(
                    "slots[{dest}] = tsp_call_method(tsp_class_values[{}], {}, {}u, {pointer});",
                    base.0,
                    c_string_literal(method),
                    count as u32
                ));
            } else {
                let receiver = self.current_self_expr();
                self.line(&format!(
                    "slots[{dest}] = tsp_call_super_method({receiver}, &tsp_class_meta_{}, {}, {}u, {pointer});",
                    base.0,
                    c_string_literal(method),
                    count as u32
                ));
            }
            return;
        }

        let object_temp = self.alloc_temp();
        self.emit_expr(object, object_temp);
        if optional {
            self.line(&format!("if (tsp_is_nullish(slots[{object_temp}])) {{"));
            self.indent += 1;
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            self.indent -= 1;
            self.line("} else {");
            self.indent += 1;
        }
        let count = args.len();
        let base = self.alloc_temps(count);
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg, base + index);
        }
        let pointer = args_pointer(count, base);
        self.line(&format!(
            "slots[{dest}] = tsp_call_method(slots[{object_temp}], {}, {}u, {pointer});",
            c_string_literal(method),
            count as u32
        ));
        if optional {
            self.indent -= 1;
            self.line("}");
        }
    }

    fn emit_new(&mut self, class: ClassId, ctor: Option<FuncId>, args: &[CoreExpr], dest: usize) {
        let count = args.len();
        let base = self.alloc_temps(count);
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg, base + index);
        }
        self.line(&format!(
            "slots[{dest}] = tsp_obj_new(&tsp_class_meta_{});",
            class.0
        ));

        let chain = self.class_chain(class);
        for class_id in chain.iter().rev() {
            let program = self.program;
            let Some(class_meta) = program.class(*class_id) else {
                continue;
            };
            for field in class_meta.fields.iter().filter(|field| !field.is_static) {
                let field_name = c_string_literal(&field.name);
                match &field.default {
                    Some(default) => {
                        let saved = self.self_override.replace(format!("slots[{dest}]"));
                        let temp = self.alloc_temp();
                        self.emit_expr(default, temp);
                        self.self_override = saved;
                        self.line(&format!(
                            "tsp_member_set(slots[{dest}], {field_name}, slots[{temp}]);"
                        ));
                    }
                    None => {
                        self.line(&format!(
                            "tsp_member_set(slots[{dest}], {field_name}, tsp_undefined());"
                        ));
                    }
                }
            }
        }

        let pointer = args_pointer(count, base);
        if let Some(ctor) = ctor {
            let function = self.func_c_name(ctor);
            self.line(&format!(
                "{function}(slots[{dest}], NULL, {}u, {pointer});",
                count as u32
            ));
            return;
        }

        let mut selected = None;
        let program = self.program;
        'search: for class_id in &chain {
            let Some(class_meta) = program.class(*class_id) else {
                continue;
            };
            for &constructor in &class_meta.constructors {
                let Some(function) = program.function(constructor) else {
                    continue;
                };
                let (minimum, maximum) = arity_bounds(function);
                if (count as u32) >= minimum && (count as u32) <= maximum {
                    selected = Some(constructor);
                    break 'search;
                }
            }
        }
        if let Some(ctor) = selected {
            let function = self.func_c_name(ctor);
            self.line(&format!(
                "{function}(slots[{dest}], NULL, {}u, {pointer});",
                count as u32
            ));
        } else {
            let has_constructor = chain.iter().any(|class_id| {
                program
                    .class(*class_id)
                    .map(|class_meta| !class_meta.constructors.is_empty())
                    .unwrap_or(false)
            });
            if has_constructor || count > 0 {
                let name = program
                    .class(class)
                    .map(|class_meta| class_meta.name.clone())
                    .unwrap_or_else(|| "class".to_string());
                self.line(&format!(
                    "tsp_trap({});",
                    c_string_literal(&format!("no matching constructor for {name}"))
                ));
            }
        }
    }

    fn is_super_constructor_call(&self, class: ClassId) -> bool {
        if !self.current_is_constructor {
            return false;
        }
        let Some(current) = self.current_class else {
            return false;
        };
        if current == class {
            return false;
        }
        let mut base = self.program.class(current).and_then(|meta| meta.base);
        while let Some(candidate) = base {
            if candidate == class {
                return true;
            }
            base = self.program.class(candidate).and_then(|meta| meta.base);
        }
        false
    }

    fn emit_super_constructor_call(
        &mut self,
        class: ClassId,
        ctor: Option<FuncId>,
        args: &[CoreExpr],
    ) {
        let count = args.len();
        let base = self.alloc_temps(count);
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg, base + index);
        }
        let pointer = args_pointer(count, base);
        let selected = ctor.or_else(|| self.find_constructor(class, count));
        if let Some(ctor) = selected {
            let function = self.func_c_name(ctor);
            let receiver = self.current_self_expr();
            self.line(&format!(
                "{function}({receiver}, NULL, {}u, {pointer});",
                count as u32
            ));
            return;
        }
        let has_constructor = self.class_chain(class).iter().any(|class_id| {
            self.program
                .class(*class_id)
                .map(|meta| !meta.constructors.is_empty())
                .unwrap_or(false)
        });
        if has_constructor || count > 0 {
            let name = self
                .program
                .class(class)
                .map(|meta| meta.name.clone())
                .unwrap_or_else(|| "class".to_string());
            self.line(&format!(
                "tsp_trap({});",
                c_string_literal(&format!("no matching constructor for {name}"))
            ));
        }
    }

    fn find_constructor(&self, class: ClassId, count: usize) -> Option<FuncId> {
        let chain = self.class_chain(class);
        for class_id in &chain {
            let Some(meta) = self.program.class(*class_id) else {
                continue;
            };
            for &constructor in &meta.constructors {
                let Some(function) = self.program.function(constructor) else {
                    continue;
                };
                let (minimum, maximum) = arity_bounds(function);
                if (count as u32) >= minimum && (count as u32) <= maximum {
                    return Some(constructor);
                }
            }
        }
        None
    }

    fn emit_member_get(&mut self, object: &CoreExpr, member: &str, optional: bool, dest: usize) {
        if let CoreExprKind::StdBuiltin { module, name } = &object.kind {
            let builtin = self.alloc_temp();
            self.line(&format!(
                "slots[{builtin}] = tsp_std_builtin({}, {});",
                c_string_literal(module),
                c_string_literal(name)
            ));
            self.line(&format!(
                "slots[{dest}] = tsp_builtin_member(slots[{builtin}], {});",
                c_string_literal(member)
            ));
            return;
        }
        if matches!(object.kind, CoreExprKind::Super) {
            let Some(base) = self.super_base() else {
                self.line(&format!("slots[{dest}] = tsp_undefined();"));
                return;
            };
            if self.current_is_static {
                self.line(&format!(
                    "slots[{dest}] = tsp_member_get(tsp_class_values[{}], {});",
                    base.0,
                    c_string_literal(member)
                ));
            } else {
                let receiver = self.current_self_expr();
                self.line(&format!(
                    "slots[{dest}] = tsp_member_get_super({receiver}, &tsp_class_meta_{}, {});",
                    base.0,
                    c_string_literal(member)
                ));
            }
            return;
        }
        let object_temp = self.alloc_temp();
        self.emit_expr(object, object_temp);
        if optional {
            self.line(&format!("if (tsp_is_nullish(slots[{object_temp}])) {{"));
            self.indent += 1;
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            self.indent -= 1;
            self.line("} else {");
            self.indent += 1;
        }
        self.line(&format!(
            "slots[{dest}] = tsp_member_get(slots[{object_temp}], {});",
            c_string_literal(member)
        ));
        if optional {
            self.indent -= 1;
            self.line("}");
        }
    }

    fn emit_index_get(&mut self, object: &CoreExpr, index: &CoreExpr, optional: bool, dest: usize) {
        let object_temp = self.alloc_temp();
        self.emit_expr(object, object_temp);
        if optional {
            self.line(&format!("if (tsp_is_nullish(slots[{object_temp}])) {{"));
            self.indent += 1;
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
            self.indent -= 1;
            self.line("} else {");
            self.indent += 1;
        }
        let index_temp = self.alloc_temp();
        self.emit_expr(index, index_temp);
        self.line(&format!(
            "slots[{dest}] = tsp_index_get(slots[{object_temp}], slots[{index_temp}]);"
        ));
        if optional {
            self.indent -= 1;
            self.line("}");
        }
    }

    fn emit_make_sequence(
        &mut self,
        items: &[CoreExpr],
        dest: usize,
        build: impl FnOnce(u32, &str) -> String,
    ) {
        let count = items.len();
        let base = self.alloc_temps(count);
        for (index, item) in items.iter().enumerate() {
            self.emit_expr(item, base + index);
        }
        let pointer = args_pointer(count, base);
        let expression = build(count as u32, &pointer);
        self.line(&format!("slots[{dest}] = {expression};"));
    }

    fn emit_make_closure(&mut self, func: FuncId, captures: &[tsp_ir::LocalId], dest: usize) {
        let count = captures.len();
        let base = self.alloc_temps(count);
        let program = self.program;
        let target = program.function(func);
        for (index, capture) in captures.iter().enumerate() {
            let mutable = target
                .and_then(|function| function.captures.get(index))
                .map(|capture| capture.mutable)
                .unwrap_or(false);
            if mutable {
                self.line(&format!("slots[{}] = slots[{}];", base + index, capture.0));
            } else {
                let value = self.local_get_expr(*capture);
                self.line(&format!("slots[{}] = {value};", base + index));
            }
        }
        let pointer = args_pointer(count, base);
        let name = self.func_c_name(func);
        self.line(&format!(
            "slots[{dest}] = tsp_closure_new({name}, {}u, {pointer});",
            count as u32
        ));
    }

    fn emit_make_enum(
        &mut self,
        enum_id: tsp_ir::EnumId,
        variant: usize,
        payload: &[CoreExpr],
        dest: usize,
    ) {
        let count = payload.len();
        let base = self.alloc_temps(count);
        for (index, item) in payload.iter().enumerate() {
            self.emit_expr(item, base + index);
        }
        let pointer = args_pointer(count, base);
        let meta = if enum_id == ITERATOR_RESULT_ENUM {
            "&tsp_iterator_result_meta".to_string()
        } else {
            format!("&tsp_enum_meta_{}", enum_id.0)
        };
        self.line(&format!(
            "slots[{dest}] = tsp_enum_new({meta}, {}u, {}u, {pointer});",
            variant as u32, count as u32
        ));
    }

    fn class_chain(&self, class: ClassId) -> Vec<ClassId> {
        let mut chain = Vec::new();
        let mut current = Some(class);
        while let Some(id) = current {
            let Some(class_meta) = self.program.class(id) else {
                break;
            };
            chain.push(id);
            current = class_meta.base;
        }
        chain
    }

    fn super_base(&self) -> Option<ClassId> {
        let current = self.current_class?;
        self.program.class(current)?.base
    }
}

fn builtin_call_name(callee: &CoreExpr) -> Option<String> {
    match &callee.kind {
        CoreExprKind::StdBuiltin { name, .. } => Some(name.clone()),
        CoreExprKind::MemberGet {
            object,
            member,
            optional: false,
        } => builtin_call_name_from_method(object, member),
        _ => None,
    }
}

fn builtin_call_name_from_method(object: &CoreExpr, method: &str) -> Option<String> {
    if let CoreExprKind::StdBuiltin { name, .. } = &object.kind {
        Some(format!("{name}.{method}"))
    } else {
        None
    }
}
