//! Human-readable dump of a lowered [`CoreProgram`].
//!
//! Input: an immutable Core IR program.
//! Output: a stable textual rendering used for review and `tsp ir <file>`.

use std::fmt::Write;

use tsp_sema::ty::TypeId;

mod float;

use crate::ir::{
    CoreBinaryOp, CoreCapabilityArgument, CoreClass, CoreConst, CoreEnum, CoreExpr, CoreExprKind,
    CoreFunction, CoreGlobal, CoreProgram, CoreUnaryOp, RuntimeTypeDesc,
};
use expr::format_const;
use float::format_float;
use stmts::format_stmts;

/// Formats a whole Core IR program as readable, indented text.
pub fn format_program(program: &CoreProgram) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "CoreProgram entry=module#{} modules={} functions={} classes={} enums={} globals={}",
        program.entry.0,
        program.modules.len(),
        program.functions.len(),
        program.classes.len(),
        program.enums.len(),
        program.globals.len()
    );
    for module in &program.modules {
        let marker = if module.id == program.entry {
            " (entry)"
        } else if module.is_stdlib {
            " (stdlib)"
        } else {
            ""
        };
        let _ = writeln!(out, "\nmodule #{} {:?}{}", module.id.0, module.path, marker);
        if !module.imports.is_empty() {
            let _ = writeln!(out, "  imports:");
            for import in &module.imports {
                let target = import
                    .module
                    .map(|id| format!("module#{}", id.0))
                    .unwrap_or_else(|| "external".to_string());
                let _ = writeln!(
                    out,
                    "    {:?} -> {} names=[{}] type_only={}",
                    import.source,
                    target,
                    import.names.join(", "),
                    import.is_type_only
                );
            }
        }
        if !module.exports.is_empty() {
            let names: Vec<String> = module
                .exports
                .iter()
                .map(|export| {
                    if export.is_type_only {
                        format!("{} (type)", export.name)
                    } else {
                        export.name.clone()
                    }
                })
                .collect();
            let _ = writeln!(out, "  exports: {}", names.join(", "));
        }
        if !module.classes.is_empty() {
            let names: Vec<String> = module
                .classes
                .iter()
                .map(|id| format!("class#{}", id.0))
                .collect();
            let _ = writeln!(out, "  classes: {}", names.join(", "));
        }
        if !module.enums.is_empty() {
            let names: Vec<String> = module
                .enums
                .iter()
                .map(|id| format!("enum#{}", id.0))
                .collect();
            let _ = writeln!(out, "  enums: {}", names.join(", "));
        }
        if !module.globals.is_empty() {
            let names: Vec<String> = module
                .globals
                .iter()
                .map(|id| format!("global#{}", id.0))
                .collect();
            let _ = writeln!(out, "  globals: {}", names.join(", "));
        }
        if !module.functions.is_empty() {
            let names: Vec<String> = module
                .functions
                .iter()
                .map(|id| format!("fn#{}", id.0))
                .collect();
            let _ = writeln!(out, "  functions: {}", names.join(", "));
        }
        if !module.init_stmts.is_empty() {
            let _ = writeln!(out, "  init {{");
            format_stmts(&mut out, &module.init_stmts, 2);
            let _ = writeln!(out, "  }}");
        }
    }
    for enumeration in &program.enums {
        format_enum(&mut out, enumeration);
    }
    for class in &program.classes {
        format_class(program, &mut out, class);
    }
    for global in &program.globals {
        format_global(&mut out, global);
    }
    for function in &program.functions {
        format_function(&mut out, function);
    }
    if !program.diagnostics.is_empty() {
        let _ = writeln!(out, "\ndiagnostics: {}", program.diagnostics.len());
    }
    out
}

fn format_enum(out: &mut String, enumeration: &CoreEnum) {
    let _ = writeln!(
        out,
        "\nenum #{} {} symbol#{} {} {{",
        enumeration.id.0,
        enumeration.name,
        enumeration.symbol.0,
        if enumeration.is_tagged {
            "tagged"
        } else {
            "constant"
        }
    );
    for (index, variant) in enumeration.variants.iter().enumerate() {
        let constant = variant
            .const_value
            .as_ref()
            .map(|value| format!(" = {}", format_const(value)))
            .unwrap_or_default();
        let payload = if enumeration.is_tagged || variant.payload_len > 0 {
            format!(" payload={}", variant.payload_len)
        } else {
            String::new()
        };
        let _ = writeln!(out, "  [{index}] {}{}{}", variant.name, payload, constant);
    }
    let _ = writeln!(out, "}}");
}

fn format_class(program: &CoreProgram, out: &mut String, class: &CoreClass) {
    let base = class
        .base
        .map(|base| format!(" extends class#{}", base.0))
        .unwrap_or_default();
    let interfaces: Vec<String> = class
        .interfaces
        .iter()
        .map(|symbol| format!("symbol#{}", symbol.0))
        .collect();
    let implements = if interfaces.is_empty() {
        String::new()
    } else {
        format!(" implements [{}]", interfaces.join(", "))
    };
    let _ = writeln!(
        out,
        "\nclass #{} {}{}{} symbol#{} {{",
        class.id.0, class.name, base, implements, class.symbol.0
    );
    for field in &class.fields {
        let keywords = format!(
            "{}{}",
            if field.is_static { "static " } else { "" },
            if field.is_readonly { "readonly " } else { "" }
        );
        let default = field
            .default
            .as_ref()
            .map(|value| format!(" = {}", format_expr(value)))
            .unwrap_or_default();
        let _ = writeln!(
            out,
            "  field {}{}: {}{}",
            keywords,
            field.name,
            type_name(field.ty),
            default
        );
    }
    for ctor in &class.constructors {
        if let Some(function) = program.function(*ctor) {
            let _ = writeln!(
                out,
                "  constructor fn#{} {} ({})",
                function.id.0,
                function.mangled_name,
                format_params(function)
            );
        }
    }
    for method in &class.methods {
        format_method(out, program, "method", method, "");
    }
    for method in &class.default_methods {
        format_method(out, program, "default", method, " [materialized]");
    }
    for alias in &class.method_aliases {
        let _ = writeln!(
            out,
            "  method_alias {} -> class#{} {} fn#{}{}",
            alias.slot,
            alias.owner.0,
            alias.implementation,
            alias.func.0,
            if alias.is_static { " static" } else { "" }
        );
    }
    for (index, block) in class.static_blocks.iter().enumerate() {
        let _ = writeln!(out, "  static_block #{index} {{");
        format_stmts(out, block, 2);
        let _ = writeln!(out, "  }}");
    }
    let _ = writeln!(out, "}}");
}

fn format_method(
    out: &mut String,
    program: &CoreProgram,
    label: &str,
    method: &crate::ir::CoreMethod,
    suffix: &str,
) {
    let name = program
        .function(method.func)
        .map(|function| function.mangled_name.clone())
        .unwrap_or_else(|| format!("fn#{}", method.func.0));
    let qualifiers = format!(
        "{}{}",
        if method.is_static { "static " } else { "" },
        if method.is_abstract { "abstract " } else { "" }
    );
    let _ = writeln!(
        out,
        "  {label} {}{}{} -> fn#{} {}",
        qualifiers, method.name, suffix, method.func.0, name
    );
    if method.dispatch_name != method.name {
        let _ = writeln!(out, "    dispatch_name: {}", method.dispatch_name);
    }
    if !method.dispatch.is_empty() {
        let dispatch = method
            .dispatch
            .iter()
            .map(format_dispatch_type)
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(out, "    dispatch: [{dispatch}]");
    }
}

fn format_global(out: &mut String, global: &CoreGlobal) {
    let init = global
        .init
        .as_ref()
        .map(|value| format!(" = {}", format_expr(value)))
        .unwrap_or_default();
    let _ = writeln!(
        out,
        "\nglobal #{} {} symbol#{} module#{} {} : {}{}",
        global.id.0,
        global.name,
        global.symbol.0,
        global.module.0,
        if global.mutable { "let" } else { "const" },
        type_name(global.ty),
        init
    );
}

fn format_function(out: &mut String, function: &CoreFunction) {
    let flags = format!(
        "{}{}{}{}{}",
        if function.is_async { " async" } else { "" },
        if function.is_generator {
            " generator"
        } else {
            ""
        },
        function
            .lexical_receiver
            .map(|receiver| {
                format!(
                    " lexical_receiver=class#{}{}",
                    receiver.class.0,
                    if receiver.is_static { " static" } else { "" }
                )
            })
            .unwrap_or_default(),
        if function.calls_super {
            " calls_super"
        } else {
            ""
        },
        if function.is_macro { " macro" } else { "" }
    );
    let _ = writeln!(
        out,
        "\nfunction fn#{} {}{} name={:?} -> {} params=[{}]",
        function.id.0,
        function.mangled_name,
        flags,
        function.name,
        type_name(function.return_type),
        format_params(function)
    );
    if !function.captures.is_empty() {
        let captures: Vec<String> = function
            .captures
            .iter()
            .map(|capture| {
                format!(
                    "{}:{}<={}",
                    capture.name,
                    type_name(capture.ty),
                    local_name(capture.local)
                )
            })
            .collect();
        let _ = writeln!(out, "  captures: {}", captures.join(", "));
    }
    let _ = writeln!(out, "  body {{");
    format_stmts(out, &function.body, 2);
    let _ = writeln!(out, "  }}");
}

fn format_dispatch_type(dispatch: &crate::ir::DispatchType) -> String {
    match dispatch {
        crate::ir::DispatchType::Any => "Any".to_string(),
        crate::ir::DispatchType::Int => "Int".to_string(),
        crate::ir::DispatchType::Float => "Float".to_string(),
        crate::ir::DispatchType::String => "String".to_string(),
        crate::ir::DispatchType::Boolean => "Boolean".to_string(),
        crate::ir::DispatchType::Nullish => "Nullish".to_string(),
        crate::ir::DispatchType::Class(id) => format!("class#{}", id.0),
        crate::ir::DispatchType::Interface(symbol) => format!("interface#{}", symbol.0),
        crate::ir::DispatchType::Enum(id) => format!("enum#{}", id.0),
        crate::ir::DispatchType::Union(members) => format!(
            "({})",
            members
                .iter()
                .map(format_dispatch_type)
                .collect::<Vec<_>>()
                .join(" | ")
        ),
        crate::ir::DispatchType::Intersection(members) => format!(
            "({})",
            members
                .iter()
                .map(format_dispatch_type)
                .collect::<Vec<_>>()
                .join(" & ")
        ),
    }
}

fn format_params(function: &CoreFunction) -> String {
    function
        .params
        .iter()
        .map(|param| {
            let rest = if param.is_rest { "..." } else { "" };
            let default = param
                .default
                .as_ref()
                .map(|value| format!(" = {}", format_expr(value)))
                .unwrap_or_default();
            format!(
                "{}{} {}: {}{}",
                rest,
                local_name(param.local),
                param.name,
                type_name(param.ty),
                default
            )
        })
        .collect::<Vec<_>>()
        .join(", ")
}

fn local_name(local: crate::ir::LocalId) -> String {
    format!("local#{}", local.0)
}

fn type_name(ty: TypeId) -> String {
    match ty.0 {
        0 => "Error".to_string(),
        1 => "Unknown".to_string(),
        2 => "Never".to_string(),
        3 => "Void".to_string(),
        4 => "Null".to_string(),
        5 => "Undefined".to_string(),
        6 => "This".to_string(),
        value => format!("type#{value}"),
    }
}

fn unary_name(op: CoreUnaryOp) -> &'static str {
    match op {
        CoreUnaryOp::IntNeg => "int_neg",
        CoreUnaryOp::FloatNeg => "float_neg",
        CoreUnaryOp::BoolNot => "bool_not",
        CoreUnaryOp::IntBitNot => "int_bit_not",
    }
}

fn binary_name(op: CoreBinaryOp) -> &'static str {
    match op {
        CoreBinaryOp::IntAdd => "int_add",
        CoreBinaryOp::IntSub => "int_sub",
        CoreBinaryOp::IntMul => "int_mul",
        CoreBinaryOp::IntDiv => "int_div",
        CoreBinaryOp::IntRem => "int_rem",
        CoreBinaryOp::IntPow => "int_pow",
        CoreBinaryOp::FloatAdd => "float_add",
        CoreBinaryOp::FloatSub => "float_sub",
        CoreBinaryOp::FloatMul => "float_mul",
        CoreBinaryOp::FloatDiv => "float_div",
        CoreBinaryOp::FloatRem => "float_rem",
        CoreBinaryOp::FloatPow => "float_pow",
        CoreBinaryOp::IntBitAnd => "int_bit_and",
        CoreBinaryOp::IntBitOr => "int_bit_or",
        CoreBinaryOp::IntBitXor => "int_bit_xor",
        CoreBinaryOp::IntShl => "int_shl",
        CoreBinaryOp::IntShr => "int_shr",
        CoreBinaryOp::IntUshr => "int_ushr",
        CoreBinaryOp::StringConcat => "string_concat",
        CoreBinaryOp::Eq => "eq",
        CoreBinaryOp::Ne => "ne",
        CoreBinaryOp::Lt => "lt",
        CoreBinaryOp::Le => "le",
        CoreBinaryOp::Gt => "gt",
        CoreBinaryOp::Ge => "ge",
        CoreBinaryOp::LogicalAnd => "logical_and",
        CoreBinaryOp::LogicalOr => "logical_or",
        CoreBinaryOp::NullishCoalesce => "nullish_coalesce",
    }
}

mod expr;
mod stmts;

pub use expr::format_expr;
