//! Expression emission for the JavaScript backend.
//!
//! Every `CoreExprKind` lowers to an explicit JavaScript expression. Operators
//! call the runtime helpers so overflow, equality dispatch, and dynamic
//! indexing stay consistent with TSP semantics; closures are emitted inline so
//! captures keep lexical JavaScript bindings (including mutation).

use tsp_ir::ir::{
    ClassId, CoreBinaryOp, CoreCapabilityArgument, CoreExpr, CoreExprKind, CoreParam, CoreStmt,
    CoreUnaryOp, FuncId, LocalId, RuntimeTypeDesc,
};

use super::names::{const_to_js, js_string_literal, property_access};
use super::stmt::LocalScope;
use tsp_ir::{expr_contains_await, expr_contains_yield, stmts_contain_await, stmts_contain_yield};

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
            CoreExprKind::IsArray(value) => {
                let value_text = self.emit_expr(value);
                format!("Array.isArray({value_text})")
            }
            CoreExprKind::Unary { op, operand } => self.emit_unary(*op, operand),
            CoreExprKind::Binary { op, left, right } => self.emit_binary(*op, left, right),
            CoreExprKind::Call { callee, args } => {
                let call = self.emit_call(callee, args);
                self.emit_effect_call_result(call)
            }
            CoreExprKind::CallCap {
                callee,
                args,
                capabilities,
            } => {
                let call = self.emit_call_cap(callee, args, capabilities);
                self.emit_effect_call_result(call)
            }
            CoreExprKind::CallEffect {
                callee,
                args,
                capabilities,
            } => {
                let _ = capabilities;
                let callee_text = self.emit_expr(callee);
                let args_text = self.emit_args(args);
                let call = format!("__tsp_call({callee_text}, [{args_text}])");
                self.emit_effect_call_result(call)
            }
            CoreExprKind::PerformEffect {
                effect_id,
                operation,
                args,
            } => {
                let args_text = self.emit_args(args);
                format!(
                    "(yield {{ __tsp_effect: 1, effect: {}, op: {}, args: [{}] }})",
                    effect_id.0,
                    js_string_literal(operation),
                    args_text
                )
            }
            CoreExprKind::ResumeEffect {
                value,
                is_throw,
                is_async,
            } => {
                let value_text = self.emit_expr(value);
                match self.effect_drivers.last().cloned() {
                    Some(driver) => {
                        let resumed = driver.resumed.unwrap_or_else(|| "true".into());
                        let body = driver.body;
                        let driver = driver.driver;
                        format!(
                            "(({resumed} = true), (yield* {driver}({body}, true, {value_text}, {is_throw})))"
                        )
                    }
                    None => format!(
                        "(() => {{ throw new Error({}); }})()",
                        js_string_literal(if *is_throw {
                            "throw outside handler"
                        } else if *is_async {
                            "async resume outside handler"
                        } else {
                            "resume outside handler"
                        })
                    ),
                }
            }
            CoreExprKind::EffectControlValue { value } => match value {
                Some(value) => self.emit_expr(value),
                None => "undefined".to_string(),
            },
            CoreExprKind::Spread { value, .. } => format!("...{}", self.emit_expr(value)),
            CoreExprKind::CallMethod {
                object,
                method,
                optional,
                args,
            } => {
                let call = self.emit_call_method(object, method, *optional, args);
                self.emit_effect_call_result(call)
            }
            CoreExprKind::CallMethodCap {
                object,
                method,
                optional,
                args,
                capabilities,
            } => {
                let call = self.emit_call_method_cap(object, method, *optional, args, capabilities);
                self.emit_effect_call_result(call)
            }
            CoreExprKind::NewValue {
                callee,
                args,
                targets,
            } => {
                let callee = self.emit_expr(callee);
                let args = self.emit_args(args);
                let entries = targets
                    .iter()
                    .map(|(class, ctor)| {
                        let constructor = ctor
                            .map_or_else(|| "null".into(), |func| self.function_reference(func));
                        format!("[{}, {constructor}]", class.0)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("__tsp_new_value({callee}, [{args}], [{entries}])")
            }
            CoreExprKind::NewValueCap {
                callee,
                args,
                targets,
                capabilities,
            } => {
                let callee = self.emit_expr(callee);
                let args = self.emit_args(args);
                let entries = targets
                    .iter()
                    .map(|(class, ctor)| {
                        let constructor = ctor
                            .map_or_else(|| "null".into(), |func| self.function_reference(func));
                        format!("[{}, {constructor}]", class.0)
                    })
                    .collect::<Vec<_>>()
                    .join(", ");
                let bag = self.emit_capability_bag(capabilities);
                format!("__tsp_cap_new_value({bag}, {callee}, [{args}], [{entries}])")
            }
            CoreExprKind::New {
                class,
                ctor,
                is_super,
                args,
            } => {
                let class_name = self.class_name(*class);
                let constructor = match ctor {
                    Some(function) => self.function_reference(*function),
                    None => "null".to_string(),
                };
                let args_text = self.emit_args(args);
                if *is_super {
                    let derived = self.current_class_name();
                    format!("__tsp_super_construct(this, {derived}, [{args_text}], {constructor})")
                } else {
                    format!("__tsp_new({class_name}, {constructor}, [{args_text}])")
                }
            }
            CoreExprKind::NewCap {
                class,
                ctor,
                is_super,
                args,
                capabilities,
            } => {
                let class_name = self.class_name(*class);
                let constructor = match ctor {
                    Some(function) => self.function_reference(*function),
                    None => "null".to_string(),
                };
                let args_text = self.emit_args(args);
                let bag = self.emit_capability_bag(capabilities);
                if *is_super {
                    let derived = self.current_class_name();
                    format!(
                        "__tsp_cap_super_construct({bag}, this, {derived}, [{args_text}], {constructor})"
                    )
                } else {
                    format!("__tsp_cap_new({bag}, {class_name}, {constructor}, [{args_text}])")
                }
            }
            CoreExprKind::Capability { key } => {
                let key_text = js_string_literal(&key.runtime_key());
                match &self.cap_source {
                    Some(source) => format!("__tsp_cap_from({source}, {key_text})"),
                    None => format!("__tsp_cap_get({key_text})"),
                }
            }
            CoreExprKind::MemberGet {
                object,
                member,
                optional,
            } => self.emit_member_get(object, member, *optional),
            CoreExprKind::MethodGroup {
                object,
                slots,
                optional,
            } => {
                let slots = slots
                    .iter()
                    .map(|slot| js_string_literal(slot))
                    .collect::<Vec<_>>()
                    .join(", ");
                if matches!(object.kind, CoreExprKind::Super) {
                    let class = self.current_class_name();
                    format!("__tsp_method_group(this, [{slots}], false, {class})")
                } else {
                    let receiver = self.emit_expr(object);
                    format!("__tsp_method_group({receiver}, [{slots}], {optional})")
                }
            }
            CoreExprKind::IndexGet {
                object,
                index,
                optional,
            } => {
                if *optional {
                    let temp = self.declare_optional_temp();
                    let object_text = self.emit_expr(object);
                    let index_text = self.emit_expr(index);
                    format!(
                        "(({temp} = {object_text}), {temp} == null ? undefined : __tsp_index_get({temp}, {index_text}))"
                    )
                } else {
                    let object_text = self.emit_expr(object);
                    let index_text = self.emit_expr(index);
                    format!("__tsp_index_get({object_text}, {index_text})")
                }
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
                    let helper = if self.current_async_generator {
                        "__tsp_delegate_async"
                    } else {
                        "__tsp_delegate"
                    };
                    format!("(yield* {helper}({value_text}))")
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

    fn emit_effect_call_result(&self, call: String) -> String {
        if self.effect_stepper {
            let helper = if self.effect_stepper_async {
                "__tsp_effect_delegate_value_async"
            } else {
                "__tsp_effect_delegate_value_sync"
            };
            format!("(yield* {helper}({call}))")
        } else {
            call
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
                let call = format!("{function_name}({args_text})");
                if !self.effect_stepper
                    && self
                        .program
                        .function(*function)
                        .is_some_and(|f| f.effectful && !f.is_generator)
                {
                    format!(
                        "__tsp_effect_run({call}, {})",
                        self.program.function(*function).is_some_and(|f| f.is_async)
                    )
                } else {
                    call
                }
            }
            CoreExprKind::StdBuiltin { module, name } => {
                if let Some(class) = self.error_super_base(module, name) {
                    let derived = self.class_name(class);
                    let args_text = self.emit_args(args);
                    return format!("__tsp_super_construct(this, {derived}, [{args_text}])");
                }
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

    /// Recognizes `super(...)` inside a constructor of a class extending a
    /// built-in base class. The IR lowers such a call to the base builtin
    /// itself (for example `std.Error`), which must initialize `this` rather
    /// than allocate a fresh error value.
    fn error_super_base(&self, module: &str, name: &str) -> Option<ClassId> {
        if module != "std" || name != "Error" {
            return None;
        }
        let class = self.current_constructor?;
        let builtin = self.program.class(class)?.builtin_base.as_deref()?;
        (builtin == "Error").then_some(class)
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
        let eager_effect_hof = self.effect_stepper
            && matches!(
                method,
                "map"
                    | "filter"
                    | "forEach"
                    | "reduce"
                    | "reduceRight"
                    | "some"
                    | "every"
                    | "find"
                    | "findIndex"
                    | "flatMap"
            );
        if eager_effect_hof && !optional && !args.is_empty() {
            let object_text = self.emit_expr(object);
            let args_text = self.emit_args(args);
            let helper = if self.effect_stepper_async {
                "__tsp_effect_hof_async"
            } else {
                "__tsp_effect_hof_sync"
            };
            return format!(
                "(yield* {helper}({}, {object_text}, [{args_text}]))",
                js_string_literal(method)
            );
        }
        if optional {
            let temp = self.declare_optional_temp();
            let object_text = self.emit_expr(object);
            let args_text = self.emit_args(args);
            format!(
                "(({temp} = {object_text}), {temp} == null ? undefined : __tsp_call_method({temp}, {}, [{args_text}]))",
                js_string_literal(method)
            )
        } else {
            let object_text = self.emit_expr(object);
            let args_text = self.emit_args(args);
            format!(
                "__tsp_call_method({object_text}, {}, [{args_text}])",
                js_string_literal(method)
            )
        }
    }

    pub(crate) fn emit_capability_bag(
        &mut self,
        capabilities: &[CoreCapabilityArgument],
    ) -> String {
        let entries: Vec<String> = capabilities
            .iter()
            .map(|capability| {
                let key = js_string_literal(&capability.key.runtime_key());
                let value = self.emit_expr(&capability.value);
                format!("{key}: {value}")
            })
            .collect();
        format!("{{{}}}", entries.join(", "))
    }

    fn emit_call_cap(
        &mut self,
        callee: &CoreExpr,
        args: &[CoreExpr],
        capabilities: &[CoreCapabilityArgument],
    ) -> String {
        let bag = self.emit_capability_bag(capabilities);
        match &callee.kind {
            CoreExprKind::ClassRef(class) => {
                let class_name = self.class_name(*class);
                let args_text = self.emit_args(args);
                format!("__tsp_cap_new({bag}, {class_name}, null, [{args_text}])")
            }
            CoreExprKind::Super => {
                let class_name = self.current_class_name();
                let args_text = self.emit_args(args);
                format!("__tsp_cap_super_construct({bag}, this, {class_name}, [{args_text}], null)")
            }
            CoreExprKind::FuncRef(function) if self.names.functions.contains_key(function) => {
                let function_name = self.function_reference(*function);
                let args_text = self.emit_args(args);
                let call =
                    format!("__tsp_cap_invoke({bag}, {function_name}, undefined, [{args_text}])");
                if !self.effect_stepper
                    && self
                        .program
                        .function(*function)
                        .is_some_and(|f| f.effectful && !f.is_generator)
                {
                    format!(
                        "__tsp_effect_run({call}, {})",
                        self.program.function(*function).is_some_and(|f| f.is_async)
                    )
                } else {
                    call
                }
            }
            CoreExprKind::StdBuiltin { module, name } => {
                if let Some(class) = self.error_super_base(module, name) {
                    let derived = self.class_name(class);
                    let args_text = self.emit_args(args);
                    return format!(
                        "__tsp_cap_super_construct({bag}, this, {derived}, [{args_text}], null)"
                    );
                }
                let callee_text = self.emit_expr(callee);
                let args_text = self.emit_args(args);
                format!("__tsp_cap_invoke({bag}, {callee_text}, undefined, [{args_text}])")
            }
            _ => {
                let callee_text = self.emit_expr(callee);
                let args_text = self.emit_args(args);
                format!("__tsp_cap_call({bag}, {callee_text}, [{args_text}])")
            }
        }
    }

    fn emit_call_method_cap(
        &mut self,
        object: &CoreExpr,
        method: &str,
        optional: bool,
        args: &[CoreExpr],
        capabilities: &[CoreCapabilityArgument],
    ) -> String {
        let bag = self.emit_capability_bag(capabilities);
        if matches!(object.kind, CoreExprKind::Super) {
            let class_name = self.current_class_name();
            let args_text = self.emit_args(args);
            return format!(
                "__tsp_cap_super_method({bag}, this, {class_name}, {}, [{args_text}])",
                js_string_literal(method)
            );
        }
        if optional {
            let temp = self.declare_optional_temp();
            let object_text = self.emit_expr(object);
            let args_text = self.emit_args(args);
            format!(
                "(({temp} = {object_text}), {temp} == null ? undefined : __tsp_cap_method({bag}, {temp}, {}, [{args_text}]))",
                js_string_literal(method)
            )
        } else {
            let object_text = self.emit_expr(object);
            let args_text = self.emit_args(args);
            format!(
                "__tsp_cap_method({bag}, {object_text}, {}, [{args_text}])",
                js_string_literal(method)
            )
        }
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

        self.extend_function_body(function.id);
        let params = self.emit_params(&function.params);
        let bag_var = format!("$tsp_cap_bag_{}", function.id.0);
        let previous_cap_source = if function.is_generator && !function.capabilities.is_empty() {
            self.cap_source.replace(bag_var.clone())
        } else {
            self.cap_source.clone()
        };
        let indent_before = self.indent;
        self.indent += 1;
        let body = self.capture_function_body(function);
        self.indent = indent_before;
        self.cap_source = previous_cap_source;
        self.pop_scope();

        let closing = "  ".repeat(indent_before);
        if function.effectful && !function.is_generator {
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
            let capture = if function.capabilities.is_empty() {
                String::new()
            } else {
                format!("const {bag_var} = __tsp_cap_current_bag(); ")
            };
            format!(
                "((...args) => {{ {capture}return __tsp_effect_mark(({keyword} ({params}) {{{body}}}).bind(this, ...args)()); }})"
            )
        } else if function.is_generator {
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
            let capture = if function.capabilities.is_empty() {
                String::new()
            } else {
                format!("const {bag_var} = __tsp_cap_current_bag(); ")
            };
            let wrapper = if function.effectful {
                "__tsp_wrap_effect_generator"
            } else {
                "__tsp_wrap_generator"
            };
            format!(
                "((...args) => {{ {capture}return {wrapper}(({keyword} ({params}) {{{body}}}).bind(this, ...args), {}); }})",
                if function.is_async { "true" } else { "false" }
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
        // Inside an effect stepper a block expression must stay in the same
        // generator activation so its handler/resume nodes can suspend.
        let has_yield =
            self.effect_stepper || stmts_contain_yield(stmts) || expr_contains_yield(tail);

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
