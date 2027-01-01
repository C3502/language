//! Expression formatting for the Core IR dump.
//!
//! Input: a typed core expression, optional indentation, and the shared output
//! buffer.
//! Output: readable expression text covering every [`CoreExprKind`] variant.

use super::stmts::format_stmts;
use super::*;

/// Formats one Core IR expression. Blocks are expanded with indentation.
pub fn format_expr(expr: &CoreExpr) -> String {
    let mut out = String::new();
    format_expr_into(&mut out, expr, 0);
    out
}

pub(super) fn format_expr_into(out: &mut String, expr: &CoreExpr, indent: usize) {
    match &expr.kind {
        CoreExprKind::Const(value) => out.push_str(&format_const(value)),
        CoreExprKind::Local(local) => {
            let _ = write!(out, "{}", local_name(*local));
        }
        CoreExprKind::Global(global) => {
            let _ = write!(out, "global#{}", global.0);
        }
        CoreExprKind::FuncRef(func) => {
            let _ = write!(out, "fn#{}", func.0);
        }
        CoreExprKind::ClassRef(class) => {
            let _ = write!(out, "class#{}", class.0);
        }
        CoreExprKind::This => out.push_str("this"),
        CoreExprKind::Super => out.push_str("super"),
        CoreExprKind::StdBuiltin { module, name } => {
            let _ = write!(out, "std::{module}.{name}");
        }
        CoreExprKind::Unary { op, operand } => {
            let _ = write!(out, "{}({})", unary_name(*op), format_expr(operand));
        }
        CoreExprKind::Binary { op, left, right } => {
            let _ = write!(
                out,
                "{} {} {}",
                format_expr(left),
                binary_name(*op),
                format_expr(right)
            );
        }
        CoreExprKind::Call { callee, args } => {
            format_expr_into(out, callee, indent);
            format_args_into(out, args, indent);
        }
        CoreExprKind::CallCap {
            callee,
            args,
            capabilities,
        } => {
            format_expr_into(out, callee, indent);
            format_args_into(out, args, indent);
            format_capabilities_into(out, capabilities, indent);
        }
        CoreExprKind::Spread { value, .. } => {
            let _ = write!(out, "...{}", format_expr(value));
        }
        CoreExprKind::NewValue { callee, args, .. } => {
            let _ = write!(out, "new ({})", format_expr(callee));
            format_args_into(out, args, indent);
        }
        CoreExprKind::NewValueCap {
            callee,
            args,
            capabilities,
            ..
        } => {
            let _ = write!(out, "new ({})", format_expr(callee));
            format_args_into(out, args, indent);
            format_capabilities_into(out, capabilities, indent);
        }
        CoreExprKind::CallMethod {
            object,
            method,
            optional,
            args,
        } => {
            let _ = write!(out, "({})", format_expr(object));
            let _ = write!(out, "{}method {method}", if *optional { "?." } else { "." });
            format_args_into(out, args, indent);
        }
        CoreExprKind::CallMethodCap {
            object,
            method,
            optional,
            args,
            capabilities,
        } => {
            let _ = write!(out, "({})", format_expr(object));
            let _ = write!(out, "{}method {method}", if *optional { "?." } else { "." });
            format_args_into(out, args, indent);
            format_capabilities_into(out, capabilities, indent);
        }
        CoreExprKind::New {
            class,
            ctor,
            is_super,
            args,
        } => {
            let op = if *is_super { "super" } else { "new" };
            let _ = write!(out, "{op} class#{}", class.0);
            if let Some(ctor) = ctor {
                let _ = write!(out, "(ctor fn#{})", ctor.0);
            }
            format_args_into(out, args, indent);
        }
        CoreExprKind::NewCap {
            class,
            ctor,
            is_super,
            args,
            capabilities,
        } => {
            let op = if *is_super { "super" } else { "new" };
            let _ = write!(out, "{op} class#{}", class.0);
            if let Some(ctor) = ctor {
                let _ = write!(out, "(ctor fn#{})", ctor.0);
            }
            format_args_into(out, args, indent);
            format_capabilities_into(out, capabilities, indent);
        }
        CoreExprKind::Capability { key } => {
            let tag = key.tag.as_deref().unwrap_or("");
            let _ = write!(out, "$cap[{}:{tag}]", key.ty.0);
        }
        CoreExprKind::MemberGet {
            object,
            member,
            optional,
        } => {
            let _ = write!(
                out,
                "({}){}{member}",
                format_expr(object),
                if *optional { "?." } else { "." }
            );
        }
        CoreExprKind::MethodGroup {
            object,
            slots,
            optional,
        } => {
            let _ = write!(
                out,
                "({}){}overloads[{}]",
                format_expr(object),
                if *optional { "?." } else { "." },
                slots.join(", ")
            );
        }
        CoreExprKind::IndexGet {
            object,
            index,
            optional,
        } => {
            let _ = write!(
                out,
                "({}){}[{}]",
                format_expr(object),
                if *optional { "?." } else { "" },
                format_expr(index)
            );
        }
        CoreExprKind::MakeArray(elements) => {
            out.push_str("array");
            format_args_into(out, elements, indent);
        }
        CoreExprKind::MakeTuple {
            is_readonly,
            elements,
        } => {
            let _ = write!(out, "tuple{}", if *is_readonly { "<readonly>" } else { "" });
            format_args_into(out, elements, indent);
        }
        CoreExprKind::MakeClosure { func, captures } => {
            let captures: Vec<String> = captures.iter().map(|local| local_name(*local)).collect();
            let _ = write!(
                out,
                "closure fn#{} captures=[{}]",
                func.0,
                captures.join(", ")
            );
        }
        CoreExprKind::MakeEnum {
            enum_id,
            variant,
            payload,
        } => {
            let _ = write!(out, "enum#{}::variant[{}]", enum_id.0, variant);
            format_args_into(out, payload, indent);
        }
        CoreExprKind::EnumTag(value) => {
            let _ = write!(out, "enum_tag({})", format_expr(value));
        }
        CoreExprKind::EnumField { value, index } => {
            let _ = write!(out, "enum_field({}, {index})", format_expr(value));
        }
        CoreExprKind::InstanceOf { value, target } => {
            let _ = write!(
                out,
                "({}) instanceof {}",
                format_expr(value),
                format_runtime_type(target)
            );
        }
        CoreExprKind::CheckedCast { value, target } => {
            let _ = write!(
                out,
                "({}) as {}",
                format_expr(value),
                format_runtime_type(target)
            );
        }
        CoreExprKind::Await(value) => {
            let _ = write!(out, "await({})", format_expr(value));
        }
        CoreExprKind::Yield { delegate, value } => {
            let keyword = if *delegate { "yield*" } else { "yield" };
            match value {
                Some(value) => {
                    let _ = write!(out, "{keyword}({})", format_expr(value));
                }
                None => out.push_str(keyword),
            }
        }
        CoreExprKind::Conditional {
            cond,
            then_expr,
            else_expr,
        } => {
            let _ = write!(
                out,
                "({} ? {} : {})",
                format_expr(cond),
                format_expr(then_expr),
                format_expr(else_expr)
            );
        }
        CoreExprKind::BlockExpr { stmts, tail } => {
            out.push_str("block {\n");
            let mut nested = String::new();
            format_stmts(&mut nested, stmts, indent + 1);
            out.push_str(&nested);
            let _ = writeln!(out, "{}  tail {}", "  ".repeat(indent), format_expr(tail));
            let _ = write!(out, "{}}}", "  ".repeat(indent));
        }
        CoreExprKind::CallEffect {
            callee,
            args,
            capabilities,
        } => {
            let _ = write!(out, "effect-call {}", format_expr(callee));
            format_args_into(out, args, indent);
            format_capabilities_into(out, capabilities, indent);
        }
        CoreExprKind::PerformEffect {
            effect_id,
            operation,
            args,
        } => {
            let _ = write!(out, "perform<{}>.{}", effect_id.0, operation);
            format_args_into(out, args, indent);
        }
        CoreExprKind::ResumeEffect {
            value,
            is_throw,
            is_async,
        } => {
            let _ = write!(
                out,
                "{}{}({})",
                if *is_async { "await " } else { "" },
                if *is_throw { "throw" } else { "resume" },
                format_expr(value)
            );
        }
        CoreExprKind::EffectControlValue { value } => match value {
            Some(value) => {
                let _ = write!(out, "effect-return({})", format_expr(value));
            }
            None => out.push_str("effect-return"),
        },
        CoreExprKind::IsArray(value) => {
            let _ = write!(out, "is-array({})", format_expr(value));
        }
    }
}

pub(super) fn format_args_into(out: &mut String, args: &[CoreExpr], indent: usize) {
    out.push('(');
    for (index, arg) in args.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        format_expr_into(out, arg, indent);
    }
    out.push(')');
}

fn format_capabilities_into(
    out: &mut String,
    capabilities: &[CoreCapabilityArgument],
    indent: usize,
) {
    out.push_str(" caps[");
    for (index, capability) in capabilities.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        let tag = capability.key.tag.as_deref().unwrap_or("");
        let _ = write!(out, "{}:{tag}=", capability.key.ty.0);
        format_expr_into(out, &capability.value, indent);
    }
    out.push(']');
}
pub(super) fn format_const(value: &CoreConst) -> String {
    match value {
        CoreConst::Int(value) => format!("Int({value})"),
        CoreConst::Float(bits) => format!("Float({})", format_float(f64::from_bits(*bits))),
        CoreConst::String(value) => format!("String({value:?})"),
        CoreConst::Bool(value) => format!("Bool({value})"),
        CoreConst::Null => "Null".to_string(),
        CoreConst::Undefined => "Undefined".to_string(),
        CoreConst::RegExp { pattern, flags } => {
            format!("RegExp({pattern:?}, {flags:?})")
        }
    }
}

pub(super) fn format_runtime_type(target: &RuntimeTypeDesc) -> String {
    match target {
        RuntimeTypeDesc::Int => "Int".to_string(),
        RuntimeTypeDesc::Float => "Float".to_string(),
        RuntimeTypeDesc::String => "String".to_string(),
        RuntimeTypeDesc::Bool => "Boolean".to_string(),
        RuntimeTypeDesc::Null => "Null".to_string(),
        RuntimeTypeDesc::Undefined => "Undefined".to_string(),
        RuntimeTypeDesc::Class(id, name) => format!("class#{} {name}", id.0),
        RuntimeTypeDesc::Interface(symbol, name) => format!("interface symbol#{} {name}", symbol.0),
        RuntimeTypeDesc::Enum(id, name) => format!("enum#{} {name}", id.0),
        RuntimeTypeDesc::Union(members) => {
            let parts: Vec<String> = members.iter().map(format_runtime_type).collect();
            format!("({})", parts.join(" | "))
        }
        RuntimeTypeDesc::Intersection(members) => {
            let parts: Vec<String> = members.iter().map(format_runtime_type).collect();
            format!("({})", parts.join(" & "))
        }
        RuntimeTypeDesc::Unknown => "unknown".to_string(),
    }
}
