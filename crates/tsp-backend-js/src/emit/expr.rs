//! Expression emission for the JavaScript backend.
//!
//! Every `CoreExprKind` lowers to an explicit JavaScript expression. Operators
//! call the runtime helpers so overflow, equality dispatch, and dynamic
//! indexing stay consistent with TSP semantics; closures are emitted inline so
//! captures keep lexical JavaScript bindings (including mutation).

use std::collections::HashSet;

use tsp_ir::ir::{
    ClassId, CoreBinaryOp, CoreExpr, CoreExprKind, CoreParam, CoreProgram, CoreStmt, CoreTarget,
    CoreUnaryOp, FuncId, LocalId, RuntimeTypeDesc,
};

use super::names::{const_to_js, js_string_literal, property_access};
use super::stmt::LocalScope;
use super::JsEmitter;

impl JsEmitter<'_> {
    /// Emits one Core expression as a self-contained JavaScript expression.
    pub(crate) fn emit_expr(&mut self, expr: &CoreExpr) -> String {
        match &expr.kind {
            CoreExprKind::Const(value) => const_to_js(value),
            CoreExprKind::Local(local) => self.local_name(*local),
            CoreExprKind::Global(global) => self.global_name(*global),
            CoreExprKind::FuncRef(function) => self.function_reference(*function),
            CoreExprKind::ClassRef(class) => self.class_name(*class),
            CoreExprKind::This => "this".to_string(),
            CoreExprKind::Super => "super".to_string(),
            CoreExprKind::StdBuiltin { name, .. } => std_builtin_path(name),
            CoreExprKind::Unary { op, operand } => self.emit_unary(*op, operand),
            CoreExprKind::Binary { op, left, right } => self.emit_binary(*op, left, right),
            CoreExprKind::Call { callee, args } => self.emit_call(callee, args),
            CoreExprKind::CallMethod {
                object,
                method,
                optional,
                args,
            } => self.emit_call_method(object, method, *optional, args),
            CoreExprKind::New { class, ctor, args } => {
                let class_name = self.class_name(*class);
                let constructor = match ctor {
                    Some(function) => self.function_reference(*function),
                    None => "null".to_string(),
                };
                let args_text = self.emit_args(args);
                format!("__tsp_new({class_name}, {constructor}, [{args_text}])")
            }
            CoreExprKind::MemberGet {
                object,
                member,
                optional,
            } => self.emit_member_get(object, member, *optional),
            CoreExprKind::IndexGet {
                object,
                index,
                optional,
            } => {
                let object_text = self.emit_expr(object);
                let index_text = self.emit_expr(index);
                let helper = if *optional {
                    "__tsp_index_get_optional"
                } else {
                    "__tsp_index_get"
                };
                format!("{helper}({object_text}, {index_text})")
            }
            CoreExprKind::MakeArray(elements) => {
                let elements_text = self.emit_args(elements);
                format!("[{elements_text}]")
            }
            CoreExprKind::MakeTuple { elements, .. } => {
                let elements_text = self.emit_args(elements);
                format!("[{elements_text}]")
            }
            CoreExprKind::MakeClosure { func, captures } => self.emit_closure(*func, captures),
            CoreExprKind::MakeEnum {
                enum_id,
                variant,
                payload,
            } => {
                let mut arguments = vec![format!("{}", enum_id.0), format!("{variant}")];
                for item in payload {
                    arguments.push(self.emit_expr(item));
                }
                format!("__tsp_enum({})", arguments.join(", "))
            }
            CoreExprKind::EnumTag(value) => {
                let value_text = self.emit_expr(value);
                format!("__tsp_enum_tag({value_text})")
            }
            CoreExprKind::EnumField { value, index } => {
                let value_text = self.emit_expr(value);
                format!("__tsp_enum_field({value_text}, {index})")
            }
            CoreExprKind::InstanceOf { value, target } => {
                let value_text = self.emit_expr(value);
                let desc = self.type_desc(target);
                format!("__tsp_is({value_text}, {desc})")
            }
            CoreExprKind::CheckedCast { value, target } => {
                let value_text = self.emit_expr(value);
                let desc = self.type_desc(target);
                format!("__tsp_cast({value_text}, {desc})")
            }
            CoreExprKind::Await(value) => {
                let value_text = self.emit_expr(value);
                format!("(await {value_text})")
            }
            CoreExprKind::Yield { delegate, value } => match (delegate, value) {
                (true, Some(value)) => {
                    let value_text = self.emit_expr(value);
                    format!("(yield* __tsp_delegate({value_text}))")
                }
                (false, Some(value)) => {
                    let value_text = self.emit_expr(value);
                    format!("(yield {value_text})")
                }
                _ => "(yield)".to_string(),
            },
            CoreExprKind::Conditional {
                cond,
                then_expr,
                else_expr,
            } => {
                let cond_text = self.emit_expr(cond);
                let then_text = self.emit_expr(then_expr);
                let else_text = self.emit_expr(else_expr);
                format!("({cond_text} ? {then_text} : {else_text})")
            }
            CoreExprKind::BlockExpr { stmts, tail } => self.emit_block_expr(stmts, tail),
        }
    }

    fn emit_unary(&mut self, op: CoreUnaryOp, operand: &CoreExpr) -> String {
        let operand_text = self.emit_expr(operand);
        match op {
            CoreUnaryOp::IntNeg => format!("__tsp_ineg({operand_text})"),
            CoreUnaryOp::FloatNeg => format!("-({operand_text})"),
            CoreUnaryOp::BoolNot => format!("!({operand_text})"),
            CoreUnaryOp::IntBitNot => format!("__tsp_ibitnot({operand_text})"),
        }
    }

    fn emit_binary(&mut self, op: CoreBinaryOp, left: &CoreExpr, right: &CoreExpr) -> String {
        let left_text = self.emit_expr(left);
        let right_text = self.emit_expr(right);
        match op {
            CoreBinaryOp::IntAdd => format!("__tsp_iadd({left_text}, {right_text})"),
            CoreBinaryOp::IntSub => format!("__tsp_isub({left_text}, {right_text})"),
            CoreBinaryOp::IntMul => format!("__tsp_imul({left_text}, {right_text})"),
            CoreBinaryOp::IntDiv => format!("__tsp_idiv({left_text}, {right_text})"),
            CoreBinaryOp::IntRem => format!("__tsp_irem({left_text}, {right_text})"),
            CoreBinaryOp::IntPow => format!("__tsp_ipow({left_text}, {right_text})"),
            CoreBinaryOp::FloatAdd => format!("({left_text} + {right_text})"),
            CoreBinaryOp::FloatSub => format!("({left_text} - {right_text})"),
            CoreBinaryOp::FloatMul => format!("({left_text} * {right_text})"),
            CoreBinaryOp::FloatDiv => format!("({left_text} / {right_text})"),
            CoreBinaryOp::FloatRem => format!("({left_text} % {right_text})"),
            CoreBinaryOp::FloatPow => format!("Math.pow({left_text}, {right_text})"),
            CoreBinaryOp::IntBitAnd => format!("__tsp_ibitand({left_text}, {right_text})"),
            CoreBinaryOp::IntBitOr => format!("__tsp_ibitor({left_text}, {right_text})"),
            CoreBinaryOp::IntBitXor => format!("__tsp_ibitxor({left_text}, {right_text})"),
            CoreBinaryOp::IntShl => format!("__tsp_ishl({left_text}, {right_text})"),
            CoreBinaryOp::IntShr => format!("__tsp_ishr({left_text}, {right_text})"),
            CoreBinaryOp::IntUshr => format!("__tsp_iushr({left_text}, {right_text})"),
            CoreBinaryOp::StringConcat => format!("__tsp_concat({left_text}, {right_text})"),
            CoreBinaryOp::Eq => format!("__tsp_eq({left_text}, {right_text})"),
            CoreBinaryOp::Ne => format!("!__tsp_eq({left_text}, {right_text})"),
            CoreBinaryOp::Lt => format!("(__tsp_cmp({left_text}, {right_text}) < 0)"),
            CoreBinaryOp::Le => format!("(__tsp_cmp({left_text}, {right_text}) <= 0)"),
            CoreBinaryOp::Gt => format!("(__tsp_cmp({left_text}, {right_text}) > 0)"),
            CoreBinaryOp::Ge => format!("(__tsp_cmp({left_text}, {right_text}) >= 0)"),
            CoreBinaryOp::LogicalAnd => format!("({left_text} && {right_text})"),
            CoreBinaryOp::LogicalOr => format!("({left_text} || {right_text})"),
            CoreBinaryOp::NullishCoalesce => format!("({left_text} ?? {right_text})"),
        }
    }

    fn emit_call(&mut self, callee: &CoreExpr, args: &[CoreExpr]) -> String {
        match &callee.kind {
            CoreExprKind::ClassRef(class) => {
                let class_name = self.class_name(*class);
                let args_text = self.emit_args(args);
                format!("__tsp_new({class_name}, null, [{args_text}])")
            }
            CoreExprKind::Super => {
                let class_name = self.current_class_name();
                let args_text = self.emit_args(args);
                format!("__tsp_super_construct(this, {class_name}, [{args_text}])")
            }
            CoreExprKind::FuncRef(function) if self.names.functions.contains_key(function) => {
                let function_name = self.function_reference(*function);
                let args_text = self.emit_args(args);
                format!("{function_name}({args_text})")
            }
            CoreExprKind::StdBuiltin { .. } => {
                let callee_text = self.emit_expr(callee);
                let args_text = self.emit_args(args);
                format!("{callee_text}({args_text})")
            }
            _ => {
                let callee_text = self.emit_expr(callee);
                let args_text = self.emit_args(args);
                format!("__tsp_call({callee_text}, [{args_text}])")
            }
        }
    }

    fn emit_call_method(
        &mut self,
        object: &CoreExpr,
        method: &str,
        optional: bool,
        args: &[CoreExpr],
    ) -> String {
        if matches!(object.kind, CoreExprKind::Super) {
            let class_name = self.current_class_name();
            let args_text = self.emit_args(args);
            return format!(
                "__tsp_super_method(this, {class_name}, {}, [{args_text}])",
                js_string_literal(method)
            );
        }
        let object_text = self.emit_expr(object);
        let args_text = self.emit_args(args);
        let helper = if optional {
            "__tsp_call_method_optional"
        } else {
            "__tsp_call_method"
        };
        format!(
            "{helper}({object_text}, {}, [{args_text}])",
            js_string_literal(method)
        )
    }

    fn emit_member_get(&mut self, object: &CoreExpr, member: &str, optional: bool) -> String {
        if matches!(object.kind, CoreExprKind::Super) {
            let class_name = self.current_class_name();
            return format!(
                "__tsp_super_get(this, {class_name}, {})",
                js_string_literal(member)
            );
        }
        let object_text = self.emit_expr(object);
        let helper = if optional {
            "__tsp_member_get_optional"
        } else {
            "__tsp_member_get"
        };
        format!("{helper}({object_text}, {})", js_string_literal(member))
    }

    pub(crate) fn emit_args(&mut self, args: &[CoreExpr]) -> String {
        let mut parts = Vec::with_capacity(args.len());
        for arg in args {
            parts.push(self.emit_expr(arg));
        }
        parts.join(", ")
    }

    /// Emits a closure inline so it can read captured outer variables directly.
    fn emit_closure(&mut self, func_id: FuncId, captures: &[LocalId]) -> String {
        let program = self.program;
        let Some(function) = program.function(func_id) else {
            return format!("undefined /* missing closure {} */", func_id.0);
        };
        let outer_names: Vec<String> = captures.iter().map(|id| self.local_name(*id)).collect();
        let scope = match self.scopes.last() {
            Some(parent) => LocalScope::nested(&self.names, parent, parent.current_class),
            None => LocalScope::top_level(&self.names, None),
        };
        self.push_scope(scope);
        for (capture, outer_name) in function.captures.iter().zip(outer_names) {
            self.declare_capture(capture.local, outer_name);
        }

        self.note_body(&function.body);
        let params = self.emit_params(&function.params);
        let indent_before = self.indent;
        self.indent += 1;
        let was_constructor = self.current_is_constructor;
        self.current_is_constructor = false;
        let body = self.capture_lines(|emitter| emitter.emit_stmts(&function.body));
        self.current_is_constructor = was_constructor;
        self.indent = indent_before;
        self.pop_scope();

        let closing = "  ".repeat(indent_before);
        if function.is_generator {
            let keyword = if function.is_async {
                "async function*"
            } else {
                "function*"
            };
            let body = if body.is_empty() {
                String::new()
            } else {
                format!("\n{body}{closing}")
            };
            format!(
                "((...args) => __tsp_wrap_generator(({keyword} ({params}) {{{body}}}).bind(this, ...args)))"
            )
        } else if body.is_empty() {
            let prefix = if function.is_async { "async " } else { "" };
            format!("{prefix}({params}) => {{}}")
        } else {
            let prefix = if function.is_async { "async " } else { "" };
            format!("{prefix}({params}) => {{\n{body}{closing}}}")
        }
    }

    /// Declares parameter locals in the current scope and renders the formal
    /// parameter list (including defaults and rest parameters).
    pub(crate) fn emit_params(&mut self, params: &[CoreParam]) -> String {
        let mut names = Vec::with_capacity(params.len());
        for param in params {
            names.push(self.declare_local(param.local, &param.name));
        }
        let mut parts = Vec::with_capacity(params.len());
        for (param, name) in params.iter().zip(names) {
            if param.is_rest {
                parts.push(format!("...{name}"));
            } else if let Some(default) = &param.default {
                let default_text = self.emit_expr(default);
                parts.push(format!("{name} = {default_text}"));
            } else {
                parts.push(name);
            }
        }
        parts.join(", ")
    }

    fn emit_block_expr(&mut self, stmts: &[CoreStmt], tail: &CoreExpr) -> String {
        let has_await = stmts_contain_await(stmts) || expr_contains_await(tail);
        let has_yield = stmts_contain_yield(stmts) || expr_contains_yield(tail);

        let indent_before = self.indent;
        self.indent += 1;
        let body = self.capture_lines(|emitter| {
            emitter.emit_stmts(stmts);
            let tail_text = emitter.emit_expr(tail);
            emitter.line(&format!("return {tail_text};"));
        });
        self.indent = indent_before;
        let closing = "  ".repeat(indent_before);

        if has_yield {
            let keyword = if has_await {
                "async function*"
            } else {
                "function*"
            };
            format!("(yield* ({keyword} () {{\n{body}{closing}}}).call(this))")
        } else if has_await {
            format!("(await (async () => {{\n{body}{closing}}})())")
        } else {
            format!("(() => {{\n{body}{closing}}})()")
        }
    }

    fn type_desc(&mut self, desc: &RuntimeTypeDesc) -> String {
        match desc {
            RuntimeTypeDesc::Int => "{ kind: \"int\" }".to_string(),
            RuntimeTypeDesc::Float => "{ kind: \"float\" }".to_string(),
            RuntimeTypeDesc::String => "{ kind: \"string\" }".to_string(),
            RuntimeTypeDesc::Bool => "{ kind: \"bool\" }".to_string(),
            RuntimeTypeDesc::Null => "{ kind: \"null\" }".to_string(),
            RuntimeTypeDesc::Undefined => "{ kind: \"undefined\" }".to_string(),
            RuntimeTypeDesc::Unknown => "{ kind: \"unknown\" }".to_string(),
            RuntimeTypeDesc::Class(class, name) => format!(
                "{{ kind: \"class\", id: {}, name: {} }}",
                class.0,
                js_string_literal(name)
            ),
            RuntimeTypeDesc::Enum(enumeration, name) => format!(
                "{{ kind: \"enum\", id: {}, name: {} }}",
                enumeration.0,
                js_string_literal(name)
            ),
            RuntimeTypeDesc::Interface(symbol, name) => {
                let id = self.interface_id(symbol);
                format!(
                    "{{ kind: \"interface\", id: {id}, name: {} }}",
                    js_string_literal(name)
                )
            }
            RuntimeTypeDesc::Union(items) => {
                let rendered: Vec<String> = items.iter().map(|item| self.type_desc(item)).collect();
                format!("{{ kind: \"union\", items: [{}] }}", rendered.join(", "))
            }
            RuntimeTypeDesc::Intersection(items) => {
                let rendered: Vec<String> = items.iter().map(|item| self.type_desc(item)).collect();
                format!(
                    "{{ kind: \"intersection\", items: [{}] }}",
                    rendered.join(", ")
                )
            }
        }
    }
}

/// Renders `__tsp_std.<name>` with bracket access for dotted or unusual names.
fn std_builtin_path(name: &str) -> String {
    let mut path = String::from("__tsp_std");
    for segment in name.split('.') {
        path = property_access(&path, segment);
    }
    path
}

/// Collects every `FuncId` that is created inline through `MakeClosure`.
pub(crate) fn collect_closures(program: &CoreProgram) -> HashSet<FuncId> {
    let mut closures = HashSet::new();
    let mut visit = |expr: &CoreExpr| {
        if let CoreExprKind::MakeClosure { func, .. } = &expr.kind {
            closures.insert(*func);
        }
    };
    for function in &program.functions {
        for_each_reachable_stmt(&function.body, &mut visit);
    }
    for module in &program.modules {
        for_each_reachable_stmt(&module.init_stmts, &mut visit);
    }
    for global in &program.globals {
        if let Some(init) = &global.init {
            for_each_reachable_expr(init, &mut visit);
        }
    }
    for class in &program.classes {
        for field in &class.fields {
            if let Some(default) = &field.default {
                for_each_reachable_expr(default, &mut visit);
            }
        }
        for block in &class.static_blocks {
            for_each_reachable_stmt(block, &mut visit);
        }
    }
    closures
}

/// Returns whether a constructor body invokes an ancestor constructor through
/// `super(...)`, which the IR lowers to a `New` of an ancestor class.
pub(crate) fn constructor_calls_super(
    program: &CoreProgram,
    class_id: ClassId,
    stmts: &[CoreStmt],
) -> bool {
    let mut found = false;
    let mut visit = |expr: &CoreExpr| {
        if let CoreExprKind::New { class, .. } = &expr.kind {
            if is_ancestor_class(program, class_id, *class) {
                found = true;
            }
        }
    };
    for_each_reachable_stmt(stmts, &mut visit);
    found
}

pub(crate) fn is_ancestor_class(
    program: &CoreProgram,
    class_id: ClassId,
    candidate: ClassId,
) -> bool {
    let mut base = program.class(class_id).and_then(|class| class.base);
    while let Some(current) = base {
        if current == candidate {
            return true;
        }
        base = program.class(current).and_then(|class| class.base);
    }
    false
}

/// Returns whether an expression subtree contains an `Await` outside closures.
fn expr_contains_await(expr: &CoreExpr) -> bool {
    let mut found = false;
    for_each_reachable_expr(expr, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Await(_)) {
            found = true;
        }
    });
    found
}

/// Returns whether any statement expression contains an `Await`.
fn stmts_contain_await(stmts: &[CoreStmt]) -> bool {
    let mut found = false;
    for_each_reachable_stmt(stmts, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Await(_)) {
            found = true;
        }
    });
    found
}

/// Returns whether an expression subtree contains a `Yield` outside closures.
fn expr_contains_yield(expr: &CoreExpr) -> bool {
    let mut found = false;
    for_each_reachable_expr(expr, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Yield { .. }) {
            found = true;
        }
    });
    found
}

/// Returns whether any statement expression contains a `Yield`.
fn stmts_contain_yield(stmts: &[CoreStmt]) -> bool {
    let mut found = false;
    for_each_reachable_stmt(stmts, &mut |candidate| {
        if matches!(candidate.kind, CoreExprKind::Yield { .. }) {
            found = true;
        }
    });
    found
}

/// Visits every expression reachable from `expr` without entering closures.
fn for_each_reachable_expr(expr: &CoreExpr, visit: &mut dyn FnMut(&CoreExpr)) {
    visit(expr);
    match &expr.kind {
        CoreExprKind::Const(_)
        | CoreExprKind::Local(_)
        | CoreExprKind::Global(_)
        | CoreExprKind::FuncRef(_)
        | CoreExprKind::ClassRef(_)
        | CoreExprKind::This
        | CoreExprKind::Super
        | CoreExprKind::StdBuiltin { .. } => {}
        CoreExprKind::Unary { operand, .. } => for_each_reachable_expr(operand, visit),
        CoreExprKind::Binary { left, right, .. } => {
            for_each_reachable_expr(left, visit);
            for_each_reachable_expr(right, visit);
        }
        CoreExprKind::Call { callee, args } => {
            for_each_reachable_expr(callee, visit);
            for arg in args {
                for_each_reachable_expr(arg, visit);
            }
        }
        CoreExprKind::CallMethod { object, args, .. } => {
            for_each_reachable_expr(object, visit);
            for arg in args {
                for_each_reachable_expr(arg, visit);
            }
        }
        CoreExprKind::New { args, .. } => {
            for arg in args {
                for_each_reachable_expr(arg, visit);
            }
        }
        CoreExprKind::MemberGet { object, .. } => for_each_reachable_expr(object, visit),
        CoreExprKind::IndexGet { object, index, .. } => {
            for_each_reachable_expr(object, visit);
            for_each_reachable_expr(index, visit);
        }
        CoreExprKind::MakeArray(elements) => {
            for element in elements {
                for_each_reachable_expr(element, visit);
            }
        }
        CoreExprKind::MakeTuple { elements, .. } => {
            for element in elements {
                for_each_reachable_expr(element, visit);
            }
        }
        CoreExprKind::MakeClosure { .. } => {}
        CoreExprKind::MakeEnum { payload, .. } => {
            for item in payload {
                for_each_reachable_expr(item, visit);
            }
        }
        CoreExprKind::EnumTag(value) => for_each_reachable_expr(value, visit),
        CoreExprKind::EnumField { value, .. } => for_each_reachable_expr(value, visit),
        CoreExprKind::InstanceOf { value, .. } | CoreExprKind::CheckedCast { value, .. } => {
            for_each_reachable_expr(value, visit);
        }
        CoreExprKind::Await(value) => for_each_reachable_expr(value, visit),
        CoreExprKind::Yield { value, .. } => {
            if let Some(value) = value {
                for_each_reachable_expr(value, visit);
            }
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            for_each_reachable_expr(cond, visit);
            for_each_reachable_expr(then_expr, visit);
            for_each_reachable_expr(else_expr, visit);
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            for_each_reachable_stmt(stmts, visit);
            for_each_reachable_expr(tail, visit);
        }
    }
}

/// Visits every expression reachable from a statement list without entering
/// closures (closure bodies are separate `CoreFunction`s).
fn for_each_reachable_stmt(stmts: &[CoreStmt], visit: &mut dyn FnMut(&CoreExpr)) {
    for stmt in stmts {
        match stmt {
            CoreStmt::Let { init, .. } => {
                if let Some(init) = init {
                    for_each_reachable_expr(init, visit);
                }
            }
            CoreStmt::Assign { target, value } => {
                match target {
                    CoreTarget::Local(_) | CoreTarget::Global(_) => {}
                    CoreTarget::Member { object, .. } => for_each_reachable_expr(object, visit),
                    CoreTarget::Index { object, index } => {
                        for_each_reachable_expr(object, visit);
                        for_each_reachable_expr(index, visit);
                    }
                }
                for_each_reachable_expr(value, visit);
            }
            CoreStmt::Expr(expr) => for_each_reachable_expr(expr, visit),
            CoreStmt::Block(inner) => for_each_reachable_stmt(inner, visit),
            CoreStmt::If {
                cond,
                then_branch,
                else_branch,
            } => {
                for_each_reachable_expr(cond, visit);
                for_each_reachable_stmt(then_branch, visit);
                for_each_reachable_stmt(else_branch, visit);
            }
            CoreStmt::Loop {
                cond, body, step, ..
            } => {
                if let Some(cond) = cond {
                    for_each_reachable_expr(cond, visit);
                }
                for_each_reachable_stmt(body, visit);
                for_each_reachable_stmt(step, visit);
            }
            CoreStmt::Break(_) | CoreStmt::Continue(_) => {}
            CoreStmt::Try {
                body,
                catch_body,
                finally_body,
                ..
            } => {
                for_each_reachable_stmt(body, visit);
                for_each_reachable_stmt(catch_body, visit);
                for_each_reachable_stmt(finally_body, visit);
            }
            CoreStmt::Return(value) => {
                if let Some(value) = value {
                    for_each_reachable_expr(value, visit);
                }
            }
            CoreStmt::Trap { .. } => {}
        }
    }
}
