//! Static metadata emission.
//!
//! Emits enum descriptor tables, interface and method tables, field tables,
//! class descriptors, global/class value arrays, and runtime type descriptors
//! (`TspTypeDesc`) used by `instanceof` and checked casts.

use tsp_ir::{CoreClass, CoreFunction, FuncId};

use super::{c_string_literal, CEmitter};

fn push(out: &mut String, line: &str) {
    out.push_str(line);
    out.push('\n');
}

fn arity_bounds(func: &CoreFunction) -> (u32, u32) {
    let mut min_args = 0u32;
    let mut variadic = false;
    for param in &func.params {
        if param.is_rest {
            variadic = true;
        } else if !param.is_optional && param.default.is_none() {
            min_args += 1;
        }
    }
    let max_args = if variadic {
        u32::MAX
    } else {
        func.params.len() as u32
    };
    (min_args, max_args)
}

struct MethodRow {
    name: String,
    fn_name: String,
    min_args: u32,
    max_args: u32,
}

fn method_row(emitter: &CEmitter, func: FuncId, name: &str) -> Option<MethodRow> {
    let func = emitter.function_by_id(func)?;
    let (min_args, max_args) = arity_bounds(func);
    Some(MethodRow {
        name: name.to_string(),
        fn_name: emitter.func_c_name(func.id),
        min_args,
        max_args,
    })
}

fn emit_enums(emitter: &CEmitter, out: &mut String) {
    for enumeration in &emitter.program.enums {
        let count = enumeration.variants.len();
        if count > 0 {
            push(
                out,
                &format!(
                    "const char *const tsp_enum_{}_variants[{}] = {{",
                    enumeration.id.0, count
                ),
            );
            for variant in &enumeration.variants {
                push(out, &format!("  {},", c_string_literal(&variant.name)));
            }
            push(out, "};");
            push(out, "");
        }
        push(
            out,
            &format!("const TspEnumMeta tsp_enum_meta_{} = {{", enumeration.id.0),
        );
        push(
            out,
            &format!("  .name = {},", c_string_literal(&enumeration.name)),
        );
        push(
            out,
            &format!("  .type_id = {}u,", emitter.enum_type_id(enumeration.id)),
        );
        if count > 0 {
            push(
                out,
                &format!("  .variant_names = tsp_enum_{}_variants,", enumeration.id.0),
            );
        } else {
            push(out, "  .variant_names = NULL,");
        }
        push(out, &format!("  .variant_count = {count}u,"));
        push(out, "};");
        push(out, "");
    }
}

fn emit_method_table(out: &mut String, symbol: &str, rows: &[MethodRow]) {
    if rows.is_empty() {
        return;
    }
    push(
        out,
        &format!("const TspMethodEntry {symbol}[{}] = {{", rows.len()),
    );
    for row in rows {
        push(out, "  {");
        push(
            out,
            &format!("    .name = {},", c_string_literal(&row.name)),
        );
        push(out, &format!("    .fn = {},", row.fn_name));
        push(out, &format!("    .min_args = {}u,", row.min_args));
        if row.max_args == u32::MAX {
            push(out, "    .max_args = UINT32_MAX,");
        } else {
            push(out, &format!("    .max_args = {}u,", row.max_args));
        }
        push(out, "  },");
    }
    push(out, "};");
    push(out, "");
}

fn emit_field_table(out: &mut String, symbol: &str, rows: &[(String, u32)]) {
    if rows.is_empty() {
        return;
    }
    push(
        out,
        &format!("const TspFieldEntry {symbol}[{}] = {{", rows.len()),
    );
    for (name, index) in rows {
        push(out, "  {");
        push(out, &format!("    .name = {},", c_string_literal(name)));
        push(out, &format!("    .index = {index}u,"));
        push(out, "  },");
    }
    push(out, "};");
    push(out, "");
}

fn method_rows(emitter: &CEmitter, class: &CoreClass, is_static: bool) -> Vec<MethodRow> {
    // Slot aliases select the same implementation as virtual calls through
    // the base class/interface. Keep source names for bound method values and
    // runtime operations that still dispatch by name.
    let mut rows: Vec<_> = class
        .method_aliases
        .iter()
        .filter(|alias| alias.is_static == is_static)
        .filter_map(|alias| method_row(emitter, alias.func, &alias.slot))
        .collect();
    let concrete =
        |method: &&tsp_ir::CoreMethod| method.is_static == is_static && !method.is_abstract;
    for method in class.methods.iter().filter(concrete) {
        rows.extend(method_row(emitter, method.func, &method.dispatch_name));
        if method.dispatch_name != method.name {
            rows.extend(method_row(emitter, method.func, &method.name));
        }
    }
    for method in class.default_methods.iter().filter(concrete) {
        for name in [&method.dispatch_name, &method.name] {
            if let Some(row) = method_row(emitter, method.func, name) {
                if !rows.iter().any(|existing| {
                    existing.name == row.name
                        && existing.min_args == row.min_args
                        && existing.max_args == row.max_args
                }) {
                    rows.push(row);
                }
            }
        }
    }
    rows
}

fn emit_class(emitter: &CEmitter, class: &CoreClass, out: &mut String) {
    let id = class.id.0;

    let interface_ids = class
        .interfaces
        .iter()
        .map(|symbol| emitter.lookup_interface_type_id(symbol))
        .collect::<Vec<_>>();
    if !interface_ids.is_empty() {
        push(
            out,
            &format!(
                "const uint32_t tsp_class_{id}_interfaces[{}] = {{",
                interface_ids.len()
            ),
        );
        for interface_id in &interface_ids {
            push(out, &format!("  {interface_id}u,"));
        }
        push(out, "};");
        push(out, "");
    }

    let instance_methods = method_rows(emitter, class, false);
    let methods_symbol = format!("tsp_class_{id}_methods");
    emit_method_table(out, &methods_symbol, &instance_methods);

    let static_methods = method_rows(emitter, class, true);
    let static_methods_symbol = format!("tsp_class_{id}_static_methods");
    emit_method_table(out, &static_methods_symbol, &static_methods);

    let instance_fields = class
        .fields
        .iter()
        .filter(|field| !field.is_static)
        .enumerate()
        .map(|(index, field)| (field.name.clone(), index as u32))
        .collect::<Vec<_>>();
    let fields_symbol = format!("tsp_class_{id}_fields");
    emit_field_table(out, &fields_symbol, &instance_fields);

    let static_fields = class
        .fields
        .iter()
        .filter(|field| field.is_static)
        .enumerate()
        .map(|(index, field)| (field.name.clone(), index as u32))
        .collect::<Vec<_>>();
    let static_fields_symbol = format!("tsp_class_{id}_static_fields");
    emit_field_table(out, &static_fields_symbol, &static_fields);
    let static_values_symbol = format!("tsp_static_{id}");
    if !static_fields.is_empty() {
        push(
            out,
            &format!("TspValue {static_values_symbol}[{}];", static_fields.len()),
        );
        push(out, "");
    }

    push(out, &format!("const TspClassMeta tsp_class_meta_{id} = {{"));
    push(
        out,
        &format!("  .name = {},", c_string_literal(&class.name)),
    );
    push(
        out,
        &format!("  .type_id = {}u,", emitter.class_type_id(class.id)),
    );
    let parent_type_id = class
        .base
        .map(|base| emitter.class_type_id(base))
        .or_else(|| {
            (class.builtin_base.as_deref() == Some("Error")).then_some(super::rtti::ERROR_TYPE_ID)
        })
        .unwrap_or(0);
    push(out, &format!("  .parent_type_id = {}u,", parent_type_id));
    if interface_ids.is_empty() {
        push(out, "  .interfaces = NULL,");
    } else {
        push(out, &format!("  .interfaces = tsp_class_{id}_interfaces,"));
    }
    push(
        out,
        &format!("  .interface_count = {}u,", interface_ids.len()),
    );
    if instance_methods.is_empty() {
        push(out, "  .methods = NULL,");
    } else {
        push(out, &format!("  .methods = {methods_symbol},"));
    }
    push(
        out,
        &format!("  .method_count = {}u,", instance_methods.len()),
    );
    if static_methods.is_empty() {
        push(out, "  .static_methods = NULL,");
    } else {
        push(
            out,
            &format!("  .static_methods = {static_methods_symbol},"),
        );
    }
    push(
        out,
        &format!("  .static_method_count = {}u,", static_methods.len()),
    );
    if static_fields.is_empty() {
        push(out, "  .static_fields = NULL,");
        push(out, "  .static_values = NULL,");
    } else {
        push(out, &format!("  .static_fields = {static_fields_symbol},"));
        push(out, &format!("  .static_values = {static_values_symbol},"));
    }
    push(
        out,
        &format!("  .static_field_count = {}u,", static_fields.len()),
    );
    if instance_fields.is_empty() {
        push(out, "  .fields = NULL,");
    } else {
        push(out, &format!("  .fields = {fields_symbol},"));
    }
    push(
        out,
        &format!("  .field_count = {}u,", instance_fields.len()),
    );
    push(out, "};");
    push(out, "");
}

fn emit_classes(emitter: &CEmitter, out: &mut String) {
    for class in &emitter.program.classes {
        emit_class(emitter, class, out);
    }
}

fn emit_value_arrays(emitter: &CEmitter, out: &mut String) {
    if !emitter.program.globals.is_empty() {
        push(
            out,
            &format!("TspValue tsp_globals[{}];", emitter.program.globals.len()),
        );
        push(out, "");
    }
    if !emitter.program.classes.is_empty() {
        push(
            out,
            &format!(
                "TspValue tsp_class_values[{}];",
                emitter.program.classes.len()
            ),
        );
        push(out, "");
    }
}

fn emit_type_descs(emitter: &CEmitter, out: &mut String) {
    for (index, desc) in emitter.type_descs.iter().enumerate() {
        if !desc.members.is_empty() {
            push(
                out,
                &format!(
                    "const TspTypeDesc *const tsp_type_{index}_members[{}] = {{",
                    desc.members.len()
                ),
            );
            for member in &desc.members {
                push(out, &format!("  &tsp_type_{member},"));
            }
            push(out, "};");
            push(out, "");
        }
        push(out, &format!("const TspTypeDesc tsp_type_{index} = {{"));
        push(out, &format!("  .kind = {},", desc.kind));
        push(out, &format!("  .type_id = {}u,", desc.type_id));
        push(
            out,
            &format!("  .name = {},", c_string_literal(&desc.display)),
        );
        if desc.members.is_empty() {
            push(out, "  .members = NULL,");
        } else {
            push(out, &format!("  .members = tsp_type_{index}_members,"));
        }
        push(out, &format!("  .member_count = {}u,", desc.members.len()));
        push(out, "};");
        push(out, "");
    }
}

pub(crate) fn emit_metadata(emitter: &mut CEmitter) -> String {
    let mut out = String::new();
    emit_enums(emitter, &mut out);
    emit_classes(emitter, &mut out);
    emit_value_arrays(emitter, &mut out);
    emit_type_descs(emitter, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use crate::driver::TempDirGuard;
    use std::fs;
    use std::process::Command;

    #[test]
    fn overloaded_virtual_slots_run_identically_in_native_and_js() {
        let model = tsp_sema::SemanticModel::analyze_file(
            "<overloaded-methods>",
            include_str!("../../../tsp-macro/tests/fixtures/method_overload_slots.tsp"),
        );
        assert!(
            !model.has_errors(),
            "{}",
            tsp_diagnostics::render_all(&model.diagnostics(), model.sources())
        );
        let program = tsp_ir::lower_program(&model);
        let scratch = TempDirGuard::create_in(&std::env::temp_dir(), "method-slots").unwrap();
        let native = scratch
            .path
            .join(format!("program{}", std::env::consts::EXE_SUFFIX));
        let js = scratch.path.join("program.mjs");
        crate::driver::compile_user_source_to_binary(
            &super::super::emit_user_program(&program),
            &native,
            &crate::NativeOptions {
                ..Default::default()
            },
        )
        .unwrap();
        fs::write(&js, tsp_backend_js::emit_program(&program).code).unwrap();
        for (backend, output) in [
            ("native", Command::new(&native).output().unwrap()),
            ("JS", Command::new("node").arg(&js).output().unwrap()),
        ] {
            assert!(
                output.status.success(),
                "{backend}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            assert_eq!(
                String::from_utf8(output.stdout).unwrap(),
                "2\n1\n1\n20\n1\n5\n4\n6\n7\n8\n9\n10\n11\n",
                "{backend}"
            );
        }
    }
}
