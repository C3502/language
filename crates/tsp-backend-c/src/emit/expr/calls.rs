//! Function, method, and constructor calls.

use super::super::decl::arity_bounds;
use super::{args_pointer, builtins, c_string_literal, CEmitter};
use tsp_ir::{ClassId, CoreExpr, CoreExprKind, FuncId};

impl CEmitter<'_> {
    pub(super) fn emit_call(&mut self, callee: &CoreExpr, args: &[CoreExpr], dest: usize) {
        if let Some((module, name)) = builtin_call_name(callee) {
            self.emit_builtin_call(module, &name, args, dest);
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
                "slots[{dest}] = {function}(tsp_undefined(), tsp_undefined(), {}u, {pointer});",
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

    fn emit_builtin_call(&mut self, module: &str, name: &str, args: &[CoreExpr], dest: usize) {
        let count = args.len();
        let base = self.alloc_temps(count);
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg, base + index);
        }
        let pointer = args_pointer(count, base);
        let call = builtins::call(module, name, count, &pointer);
        self.line(&format!("slots[{dest}] = {call};"));
    }

    pub(super) fn emit_call_method(
        &mut self,
        object: &CoreExpr,
        method: &str,
        optional: bool,
        args: &[CoreExpr],
        dest: usize,
    ) {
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
            let count = args.len();
            let base_temp = self.alloc_temps(count);
            for (index, arg) in args.iter().enumerate() {
                self.emit_expr(arg, base_temp + index);
            }
            let pointer = args_pointer(count, base_temp);
            let receiver = self.current_self_expr();
            self.line(&format!(
                "slots[{dest}] = tsp_call_super_method({receiver}, &tsp_class_meta_{}, {}, {}u, {pointer});",
                base.0,
                c_string_literal(method),
                count as u32
            ));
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

    pub(super) fn emit_new(
        &mut self,
        class: ClassId,
        ctor: Option<FuncId>,
        args: &[CoreExpr],
        dest: usize,
    ) {
        let count = args.len();
        let base = self.alloc_temps(count);
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg, base + index);
        }
        self.emit_new_from_args(class, ctor, count, &args_pointer(count, base), dest);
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
        let base = self.alloc_temps(args.len());
        for (index, arg) in args.iter().enumerate() {
            self.emit_expr(arg, base + index);
        }
        let pointer = args_pointer(args.len(), base);
        self.line(&format!("if (!tsp_is_obj_kind(slots[{receiver}], TSP_OBJ_CLASS)) tsp_trap(\"value is not constructible\");"));
        self.line(&format!("switch (tsp_obj_type_id(slots[{receiver}])) {{"));
        for (class, ctor) in targets {
            self.line(&format!("case {}u: {{", self.class_type_id(*class)));
            self.indent += 1;
            // A synthesized zero-parameter constructor ignores extra
            // arguments accepted by the wider interface.
            if ctor.is_some() {
                self.emit_new_from_args(*class, *ctor, args.len(), &pointer, dest);
            } else {
                self.emit_new_from_args(*class, None, 0, "NULL", dest);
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
        count: usize,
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
                "{function}({receiver}, tsp_undefined(), {}u, {pointer});",
                count as u32
            ));
            return;
        }
        self.emit_construct_static(class, &receiver, count, pointer);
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
                }
                None => {
                    self.line(&format!(
                        "tsp_member_set({receiver}, {field_name}, tsp_undefined());"
                    ));
                }
            }
        }
        self.self_override = saved;
    }

    pub(crate) fn emit_constructor_implicit_init(&mut self, class: ClassId) {
        let base = self.program.class(class).and_then(|meta| meta.base);
        if let Some(base) = base {
            self.emit_construct_dynamic(base, "self", "argc", "args");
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
        let constructors = self
            .program
            .class(class)
            .map(|meta| meta.constructors.clone())
            .unwrap_or_default();
        if constructors.is_empty() {
            let base = self.program.class(class).and_then(|meta| meta.base);
            if let Some(base) = base {
                self.emit_construct_dynamic(base, receiver, argc_expr, args_expr);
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
        count: usize,
        pointer: &str,
    ) {
        let constructors = self
            .program
            .class(class)
            .map(|meta| meta.constructors.clone())
            .unwrap_or_default();
        let selected = constructors.iter().copied().find_map(|constructor| {
            let function = self.program.function(constructor)?;
            let (minimum, maximum) = arity_bounds(function);
            if count as u32 >= minimum && count as u32 <= maximum {
                Some(constructor)
            } else {
                None
            }
        });
        if let Some(ctor) = selected {
            let function = self.func_c_name(ctor);
            self.line(&format!(
                "{function}({receiver}, tsp_undefined(), {}u, {pointer});",
                count as u32
            ));
            return;
        }
        if !constructors.is_empty() {
            let name = self
                .program
                .class(class)
                .map(|meta| meta.name.clone())
                .unwrap_or_else(|| "class".to_string());
            self.line(&format!(
                "tsp_trap({});",
                c_string_literal(&format!("no matching constructor for {name}"))
            ));
            return;
        }
        let base = self.program.class(class).and_then(|meta| meta.base);
        if let Some(base) = base {
            self.emit_construct_static(base, receiver, count, pointer);
        } else if count > 0 {
            let name = self
                .program
                .class(class)
                .map(|meta| meta.name.clone())
                .unwrap_or_else(|| "class".to_string());
            self.line(&format!(
                "tsp_trap({});",
                c_string_literal(&format!("no matching constructor for {name}"))
            ));
            return;
        }
        self.emit_field_initializers(class, receiver);
    }

    pub(super) fn emit_super_constructor_call(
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
        let receiver = self.current_self_expr();
        if let Some(ctor) = ctor {
            let function = self.func_c_name(ctor);
            self.line(&format!(
                "{function}({receiver}, tsp_undefined(), {}u, {pointer});",
                count as u32
            ));
        } else {
            self.emit_construct_static(class, &receiver, count, &pointer);
        }
        if let Some(current) = self.current_class {
            self.emit_field_initializers(current, &receiver);
        }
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
