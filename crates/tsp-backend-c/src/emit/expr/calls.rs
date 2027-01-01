//! Function, method, and constructor calls.

use super::super::decl::arity_bounds;
use super::{args_pointer, builtins, c_string_literal, CEmitter};
use tsp_ir::{ClassId, CoreCapabilityArgument, CoreExpr, CoreExprKind, FuncId};

pub(super) struct CallArgs {
    pub(super) count: String,
    pub(super) pointer: String,
}

/// Materialized capability arguments: exact runtime keys beside their values.
/// The value slots are contiguous temporaries so the runtime receives a plain
/// pointer, independent from the source argument slots.
pub(super) struct CapArgs {
    pub(super) count: String,
    pub(super) keys: String,
    pub(super) values: String,
}

fn capability_keys_literal(capabilities: &[CoreCapabilityArgument]) -> String {
    let keys: Vec<String> = capabilities
        .iter()
        .map(|capability| c_string_literal(&capability.key.runtime_key()))
        .collect();
    format!("(const char *[]){{{}}}", keys.join(", "))
}

impl CEmitter<'_> {
    pub(super) fn emit_call_args(&mut self, args: &[CoreExpr]) -> CallArgs {
        if args
            .iter()
            .any(|arg| matches!(arg.kind, CoreExprKind::Spread { length: None, .. }))
        {
            let flat = self.alloc_temp();
            self.line(&format!("slots[{flat}] = tsp_array_new(0u, NULL);"));
            for arg in args {
                let value = self.alloc_temp();
                self.emit_expr(
                    match &arg.kind {
                        CoreExprKind::Spread { value, .. } => value,
                        _ => arg,
                    },
                    value,
                );
                let method = if matches!(arg.kind, CoreExprKind::Spread { .. }) {
                    "concat"
                } else {
                    "push"
                };
                let argument = self.alloc_temp();
                self.line(&format!("slots[{argument}] = slots[{value}];"));
                self.line(&format!(
                    "slots[{flat}] = tsp_call_collection_method(slots[{flat}], \"{method}\", 1u, &slots[{argument}]);"
                ));
                self.emit_pending_jump();
            }
            let length = self.alloc_temp();
            self.line(&format!(
                "slots[{length}] = tsp_member_get(slots[{flat}], \"length\");"
            ));
            self.emit_pending_jump();
            let suffix = flat;
            self.line(&format!(
                "size_t tsp_dyn_count_{suffix} = (size_t)slots[{length}].as.payload;"
            ));
            self.line(&format!(
                "TspValue tsp_dyn_args_{suffix}[tsp_dyn_count_{suffix} ? tsp_dyn_count_{suffix} : 1u];"
            ));
            self.line(&format!(
                "for (size_t i_{suffix} = 0; i_{suffix} < tsp_dyn_count_{suffix}; i_{suffix}++) {{"
            ));
            self.indent += 1;
            self.line(&format!(
                "tsp_dyn_args_{suffix}[i_{suffix}] = tsp_index_get(slots[{flat}], tsp_int((int64_t)i_{suffix}));"
            ));
            self.indent -= 1;
            self.line("}");
            return CallArgs {
                count: format!("tsp_dyn_count_{suffix}"),
                pointer: format!("tsp_dyn_args_{suffix}"),
            };
        }
        let count = args
            .iter()
            .map(|arg| match arg.kind {
                CoreExprKind::Spread {
                    length: Some(length),
                    ..
                } => length,
                _ => 1,
            })
            .sum();
        let base = self.alloc_temps(count);
        let mut offset = 0;
        for arg in args {
            if let CoreExprKind::Spread {
                value,
                length: Some(length),
            } = &arg.kind
            {
                let source = self.alloc_temp();
                self.emit_expr(value, source);
                for index in 0..*length {
                    self.line(&format!(
                        "slots[{}] = tsp_index_get(slots[{source}], tsp_int({index}));",
                        base + offset
                    ));
                    offset += 1;
                }
            } else {
                self.emit_expr(arg, base + offset);
                offset += 1;
            }
        }
        CallArgs {
            count: format!("{count}u"),
            pointer: args_pointer(count, base),
        }
    }

    pub(super) fn emit_call(&mut self, callee: &CoreExpr, args: &[CoreExpr], dest: usize) {
        if let Some((module, name)) = builtin_call_name(callee) {
            self.emit_builtin_call(module, &name, args, dest);
            return;
        }
        if let CoreExprKind::FuncRef(func) = &callee.kind {
            if super::super::fast::emit_direct_call(self, *func, args, dest) {
                return;
            }
            let call_args = self.emit_call_args(args);
            let function = self.func_c_name(*func);
            self.line(&format!(
                "slots[{dest}] = {function}(tsp_undefined(), tsp_undefined(), {}, {});",
                call_args.count, call_args.pointer
            ));
            self.emit_pending_jump();
            return;
        }
        let callee_temp = self.alloc_temp();
        self.emit_expr(callee, callee_temp);
        let call_args = self.emit_call_args(args);
        self.line(&format!(
            "slots[{dest}] = tsp_call_value(slots[{callee_temp}], {}, {});",
            call_args.count, call_args.pointer
        ));
        self.emit_pending_jump();
    }

    pub(super) fn emit_capability_args(
        &mut self,
        capabilities: &[CoreCapabilityArgument],
    ) -> CapArgs {
        if capabilities.is_empty() {
            return CapArgs {
                count: "0u".to_string(),
                keys: "NULL".to_string(),
                values: "NULL".to_string(),
            };
        }
        let base = self.alloc_temps(capabilities.len());
        for (index, capability) in capabilities.iter().enumerate() {
            self.emit_expr(&capability.value, base + index);
        }
        CapArgs {
            count: format!("{}u", capabilities.len()),
            keys: capability_keys_literal(capabilities),
            values: format!("&slots[{base}]"),
        }
    }

    pub(super) fn emit_call_cap(
        &mut self,
        callee: &CoreExpr,
        args: &[CoreExpr],
        capabilities: &[CoreCapabilityArgument],
        dest: usize,
    ) {
        if let Some((module, name)) = builtin_call_name(callee) {
            self.emit_builtin_call_with_caps(module, &name, args, capabilities, dest);
            return;
        }
        match &callee.kind {
            CoreExprKind::FuncRef(func) => {
                let call_args = self.emit_call_args(args);
                let cap_args = self.emit_capability_args(capabilities);
                let function = self.func_c_name(*func);
                self.line(&format!(
                    "slots[{dest}] = tsp_call_fn_caps({function}, tsp_undefined(), tsp_undefined(), {}, {}, {}, {}, {});",
                    call_args.count, call_args.pointer, cap_args.count, cap_args.keys, cap_args.values
                ));
                self.emit_pending_jump();
            }
            CoreExprKind::ClassRef(class) => {
                self.emit_new_cap(*class, None, false, args, capabilities, dest);
            }
            CoreExprKind::Super => {
                let Some(base) = self.super_base() else {
                    self.line(&format!(
                        "tsp_trap({});",
                        c_string_literal("cannot call super constructor without a base class")
                    ));
                    self.line(&format!("slots[{dest}] = tsp_undefined();"));
                    return;
                };
                self.emit_new_cap(base, None, true, args, capabilities, dest);
            }
            _ => {
                let callee_temp = self.alloc_temp();
                self.emit_expr(callee, callee_temp);
                let call_args = self.emit_call_args(args);
                let cap_args = self.emit_capability_args(capabilities);
                self.line(&format!(
                    "slots[{dest}] = tsp_call_value_caps(slots[{callee_temp}], {}, {}, {}, {}, {});",
                    call_args.count, call_args.pointer, cap_args.count, cap_args.keys, cap_args.values
                ));
                self.emit_pending_jump();
            }
        }
    }

    fn emit_builtin_call_with_caps(
        &mut self,
        module: &str,
        name: &str,
        args: &[CoreExpr],
        capabilities: &[CoreCapabilityArgument],
        dest: usize,
    ) {
        if self.try_emit_error_super_init(module, name, args, dest) {
            return;
        }
        let call_args = self.emit_call_args(args);
        let cap_args = self.emit_capability_args(capabilities);
        self.line(&format!(
            "tsp_cap_push({}, {}, {});",
            cap_args.count, cap_args.keys, cap_args.values
        ));
        let call = builtins::call(module, name, &call_args.count, &call_args.pointer);
        self.line(&format!("slots[{dest}] = {call};"));
        self.line("tsp_cap_pop();");
        self.emit_pending_jump();
    }

    pub(super) fn emit_call_method_cap(
        &mut self,
        object: &CoreExpr,
        method: &str,
        optional: bool,
        args: &[CoreExpr],
        capabilities: &[CoreCapabilityArgument],
        dest: usize,
    ) {
        if self.emit_effect_hof(object, method, args, dest) {
            return;
        }
        if let Some((module, name)) = builtin_call_name_from_method(object, method) {
            self.emit_builtin_call_with_caps(module, &name, args, capabilities, dest);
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
            let call_args = self.emit_call_args(args);
            let cap_args = self.emit_capability_args(capabilities);
            let receiver = self.current_self_expr();
            self.line(&format!(
                "slots[{dest}] = tsp_call_super_method_caps({receiver}, &tsp_class_meta_{}, {}, {}, {}, {}, {}, {});",
                base.0,
                c_string_literal(method),
                call_args.count,
                call_args.pointer,
                cap_args.count,
                cap_args.keys,
                cap_args.values
            ));
            self.emit_pending_jump();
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
        let call_args = self.emit_call_args(args);
        let cap_args = self.emit_capability_args(capabilities);
        self.line(&format!(
            "slots[{dest}] = tsp_call_method_caps(slots[{object_temp}], {}, {}, {}, {}, {}, {});",
            c_string_literal(method),
            call_args.count,
            call_args.pointer,
            cap_args.count,
            cap_args.keys,
            cap_args.values
        ));
        if optional {
            self.indent -= 1;
            self.line("}");
        }
        self.emit_pending_jump();
        if method == "next" {
            self.emit_effect_generator_next_delegate(object_temp, dest);
        }
    }

    pub(super) fn emit_new_cap(
        &mut self,
        class: ClassId,
        ctor: Option<FuncId>,
        is_super: bool,
        args: &[CoreExpr],
        capabilities: &[CoreCapabilityArgument],
        dest: usize,
    ) {
        let call_args = self.emit_call_args(args);
        let cap_args = self.emit_capability_args(capabilities);
        self.line(&format!(
            "tsp_cap_push({}, {}, {});",
            cap_args.count, cap_args.keys, cap_args.values
        ));
        if is_super {
            let receiver = self.current_self_expr();
            if let Some(ctor) = ctor {
                let function = self.func_c_name(ctor);
                self.line(&format!(
                    "{function}({receiver}, tsp_undefined(), {}, {});",
                    call_args.count, call_args.pointer
                ));
            } else {
                self.emit_construct_static(class, &receiver, &call_args.count, &call_args.pointer);
            }
            if let Some(current) = self.current_class {
                self.emit_field_initializers(current, &receiver);
            }
            self.line(&format!("slots[{dest}] = tsp_undefined();"));
        } else {
            self.emit_new_from_args(class, ctor, &call_args.count, &call_args.pointer, dest);
        }
        self.line("tsp_cap_pop();");
        self.emit_pending_jump();
    }

    pub(super) fn emit_new_value_cap(
        &mut self,
        callee: &CoreExpr,
        args: &[CoreExpr],
        targets: &[(ClassId, Option<FuncId>)],
        capabilities: &[CoreCapabilityArgument],
        dest: usize,
    ) {
        let receiver = self.alloc_temp();
        self.emit_expr(callee, receiver);
        let call_args = self.emit_call_args(args);
        let cap_args = self.emit_capability_args(capabilities);
        self.line(&format!("if (!tsp_is_obj_kind(slots[{receiver}], TSP_OBJ_CLASS)) tsp_trap(\"value is not constructible\");"));
        self.line(&format!(
            "tsp_cap_push({}, {}, {});",
            cap_args.count, cap_args.keys, cap_args.values
        ));
        self.line(&format!("switch (tsp_obj_type_id(slots[{receiver}])) {{"));
        for (class, ctor) in targets {
            self.line(&format!("case {}u: {{", self.class_type_id(*class)));
            self.indent += 1;
            if ctor.is_some() {
                self.emit_new_from_args(*class, *ctor, &call_args.count, &call_args.pointer, dest);
            } else {
                self.emit_new_from_args(*class, None, "0u", "NULL", dest);
            }
            self.line("break;");
            self.indent -= 1;
            self.line("}");
        }
        self.line("default: tsp_trap(\"no matching constructor for class value\");");
        self.line("}");
        self.line("tsp_cap_pop();");
        self.emit_pending_jump();
    }

    fn emit_builtin_call(&mut self, module: &str, name: &str, args: &[CoreExpr], dest: usize) {
        if self.try_emit_error_super_init(module, name, args, dest) {
            return;
        }
        let call_args = self.emit_call_args(args);
        let call = builtins::call(module, name, &call_args.count, &call_args.pointer);
        self.line(&format!("slots[{dest}] = {call};"));
        self.emit_pending_jump();
    }

    /// Recognizes `super(...)` inside a constructor of a class extending the
    /// built-in `Error`. The IR lowers it to the `Error` builtin call, which
    /// must initialize `this` in place instead of allocating a new error.
    fn try_emit_error_super_init(
        &mut self,
        module: &str,
        name: &str,
        args: &[CoreExpr],
        dest: usize,
    ) -> bool {
        if module != "std" || name != "Error" {
            return false;
        }
        let Some(class) = self.current_constructor else {
            return false;
        };
        if self
            .program
            .class(class)
            .and_then(|meta| meta.builtin_base.as_deref())
            != Some("Error")
        {
            return false;
        }
        let call_args = self.emit_call_args(args);
        let receiver = self.current_self_expr();
        self.line(&format!(
            "tsp_error_init({receiver}, {}, {});",
            call_args.count, call_args.pointer
        ));
        self.emit_pending_jump();
        self.line(&format!("slots[{dest}] = tsp_undefined();"));
        true
    }

    pub(super) fn emit_call_method(
        &mut self,
        object: &CoreExpr,
        method: &str,
        optional: bool,
        args: &[CoreExpr],
        dest: usize,
    ) {
        if self.emit_effect_hof(object, method, args, dest) {
            return;
        }
        if let Some((module, name)) = builtin_call_name_from_method(object, method) {
            self.emit_builtin_call(module, &name, args, dest);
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
            let call_args = self.emit_call_args(args);
            let receiver = self.current_self_expr();
            self.line(&format!(
                "slots[{dest}] = tsp_call_super_method({receiver}, &tsp_class_meta_{}, {}, {}, {pointer});",
                base.0,
                c_string_literal(method),
                call_args.count,
                pointer = call_args.pointer
            ));
            self.emit_pending_jump();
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
        let call_args = self.emit_call_args(args);
        self.line(&format!(
            "slots[{dest}] = tsp_call_method(slots[{object_temp}], {}, {}, {});",
            c_string_literal(method),
            call_args.count,
            call_args.pointer
        ));
        if optional {
            self.indent -= 1;
            self.line("}");
        }
        self.emit_pending_jump();
        if method == "next" {
            self.emit_effect_generator_next_delegate(object_temp, dest);
        }
    }

    pub(super) fn emit_new(
        &mut self,
        class: ClassId,
        ctor: Option<FuncId>,
        args: &[CoreExpr],
        dest: usize,
    ) {
        let call_args = self.emit_call_args(args);
        self.emit_new_from_args(class, ctor, &call_args.count, &call_args.pointer, dest);
    }

    pub(super) fn emit_new_value(
        &mut self,
        callee: &CoreExpr,
        args: &[CoreExpr],
        targets: &[(ClassId, Option<FuncId>)],
        dest: usize,
    ) {
        let receiver = self.alloc_temp();
        self.emit_expr(callee, receiver);
        let call_args = self.emit_call_args(args);
        self.line(&format!("if (!tsp_is_obj_kind(slots[{receiver}], TSP_OBJ_CLASS)) tsp_trap(\"value is not constructible\");"));
        self.line(&format!("switch (tsp_obj_type_id(slots[{receiver}])) {{"));
        for (class, ctor) in targets {
            self.line(&format!("case {}u: {{", self.class_type_id(*class)));
            self.indent += 1;
            // A synthesized zero-parameter constructor ignores extra
            // arguments accepted by the wider interface.
            if ctor.is_some() {
                self.emit_new_from_args(*class, *ctor, &call_args.count, &call_args.pointer, dest);
            } else {
                self.emit_new_from_args(*class, None, "0u", "NULL", dest);
            }
            self.line("break;");
            self.indent -= 1;
            self.line("}");
        }
        self.line("default: tsp_trap(\"no matching constructor for class value\");");
        self.line("}");
    }

    fn emit_new_from_args(
        &mut self,
        class: ClassId,
        ctor: Option<FuncId>,
        count: &str,
        pointer: &str,
        dest: usize,
    ) {
        self.line(&format!(
            "slots[{dest}] = tsp_obj_new(&tsp_class_meta_{});",
            class.0
        ));
        let receiver = format!("slots[{dest}]");
        if let Some(ctor) = ctor {
            let function = self.func_c_name(ctor);
            self.line(&format!(
                "{function}({receiver}, tsp_undefined(), {}, {pointer});",
                count
            ));
            self.emit_pending_jump();
            return;
        }
        self.emit_construct_static(class, &receiver, count, pointer);
        self.emit_pending_jump();
    }

    pub(crate) fn emit_field_initializers(&mut self, class: ClassId, receiver: &str) {
        let fields = self
            .program
            .class(class)
            .map(|meta| {
                meta.fields
                    .iter()
                    .filter(|field| !field.is_static)
                    .map(|field| (field.name.clone(), field.default.clone()))
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let saved = self.self_override.replace(receiver.to_string());
        for (name, default) in fields {
            let field_name = c_string_literal(&name);
            match default {
                Some(default) => {
                    let temp = self.alloc_temp();
                    self.emit_expr(&default, temp);
                    self.line(&format!(
                        "tsp_member_set({receiver}, {field_name}, slots[{temp}]);"
                    ));
                    self.emit_pending_jump();
                }
                None => {
                    self.line(&format!(
                        "tsp_member_set({receiver}, {field_name}, tsp_undefined());"
                    ));
                    self.emit_pending_jump();
                }
            }
        }
        self.self_override = saved;
    }

    pub(crate) fn emit_constructor_implicit_init(&mut self, class: ClassId) {
        let (base, builtin_base) = self
            .program
            .class(class)
            .map(|meta| (meta.base, meta.builtin_base.clone()))
            .unwrap_or((None, None));
        if let Some(base) = base {
            self.emit_construct_dynamic(base, "self", "argc", "args");
        } else if builtin_base.as_deref() == Some("Error") {
            self.line("tsp_error_init(self, argc, args);");
            self.emit_pending_jump();
        }
        self.emit_field_initializers(class, "self");
    }

    pub(crate) fn emit_construct_dynamic(
        &mut self,
        class: ClassId,
        receiver: &str,
        argc_expr: &str,
        args_expr: &str,
    ) {
        let (constructors, base, builtin_base) = self
            .program
            .class(class)
            .map(|meta| {
                (
                    meta.constructors.clone(),
                    meta.base,
                    meta.builtin_base.clone(),
                )
            })
            .unwrap_or_default();
        if constructors.is_empty() {
            if let Some(base) = base {
                self.emit_construct_dynamic(base, receiver, argc_expr, args_expr);
            } else if builtin_base.as_deref() == Some("Error") {
                self.line(&format!(
                    "tsp_error_init({receiver}, {argc_expr}, {args_expr});"
                ));
                self.emit_pending_jump();
            }
            self.emit_field_initializers(class, receiver);
            return;
        }
        let mut entries = Vec::new();
        for constructor in constructors {
            if let Some(function) = self.program.function(constructor) {
                let (minimum, maximum) = arity_bounds(function);
                entries.push((self.func_c_name(constructor), minimum, maximum));
            }
        }
        for (index, (function, minimum, maximum)) in entries.iter().enumerate() {
            if index == 0 {
                self.line(&format!(
                    "if ({argc_expr} >= {minimum}u && {argc_expr} <= {maximum}u) {{"
                ));
            } else {
                self.line(&format!(
                    "}} else if ({argc_expr} >= {minimum}u && {argc_expr} <= {maximum}u) {{"
                ));
            }
            self.indent += 1;
            self.line(&format!(
                "{function}({receiver}, tsp_undefined(), {argc_expr}, {args_expr});"
            ));
            self.emit_pending_jump();
            self.indent -= 1;
        }
        self.line("} else {");
        self.indent += 1;
        let name = self
            .program
            .class(class)
            .map(|meta| meta.name.clone())
            .unwrap_or_else(|| "class".to_string());
        self.line(&format!(
            "tsp_trap({});",
            c_string_literal(&format!("no matching constructor for {name}"))
        ));
        self.indent -= 1;
        self.line("}");
    }

    fn emit_construct_static(
        &mut self,
        class: ClassId,
        receiver: &str,
        count: &str,
        pointer: &str,
    ) {
        self.emit_construct_dynamic(class, receiver, count, pointer);
    }

    pub(super) fn emit_super_constructor_call(
        &mut self,
        class: ClassId,
        ctor: Option<FuncId>,
        args: &[CoreExpr],
    ) {
        let call_args = self.emit_call_args(args);
        let receiver = self.current_self_expr();
        if let Some(ctor) = ctor {
            let function = self.func_c_name(ctor);
            self.line(&format!(
                "{function}({receiver}, tsp_undefined(), {}, {});",
                call_args.count, call_args.pointer
            ));
            self.emit_pending_jump();
        } else {
            self.emit_construct_static(class, &receiver, &call_args.count, &call_args.pointer);
        }
        if let Some(current) = self.current_class {
            self.emit_field_initializers(current, &receiver);
        }
        self.emit_pending_jump();
    }

    pub(crate) fn super_base(&self) -> Option<ClassId> {
        let current = self.current_class?;
        self.program.class(current)?.base
    }
}

fn builtin_call_name(callee: &CoreExpr) -> Option<(&str, String)> {
    match &callee.kind {
        CoreExprKind::StdBuiltin { module, name } => Some((module, name.clone())),
        CoreExprKind::MemberGet {
            object,
            member,
            optional: false,
        } => builtin_call_name_from_method(object, member),
        _ => None,
    }
}

fn builtin_call_name_from_method<'a>(
    object: &'a CoreExpr,
    method: &str,
) -> Option<(&'a str, String)> {
    if let CoreExprKind::StdBuiltin { module, name } = &object.kind {
        Some((module, format!("{name}.{method}")))
    } else {
        None
    }
}
