//! Embedded runtime sources, for both archived and standalone C output.

pub(crate) const RUNTIME_HEADER: &str = include_str!("../../runtime/tsp_runtime.h");
pub(crate) const RUNTIME_FFI_HEADER: &str = include_str!("../../runtime/tsp_runtime_ffi.h");
pub(crate) const RUNTIME_FILES: &[(&str, &str)] = &[
    ("tsp_alloc.c", include_str!("../../runtime/tsp_alloc.c")),
    (
        "tsp_int_float.c",
        include_str!("../../runtime/tsp_int_float.c"),
    ),
    (
        "tsp_value_format.c",
        include_str!("../../runtime/tsp_value_format.c"),
    ),
    ("tsp_string.c", include_str!("../../runtime/tsp_string.c")),
    ("tsp_regexp.c", include_str!("../../runtime/tsp_regexp.c")),
    ("tsp_object.c", include_str!("../../runtime/tsp_object.c")),
    ("tsp_array.c", include_str!("../../runtime/tsp_array.c")),
    ("tsp_map.c", include_str!("../../runtime/tsp_map.c")),
    ("tsp_set.c", include_str!("../../runtime/tsp_set.c")),
    ("tsp_iter.c", include_str!("../../runtime/tsp_iter.c")),
    (
        "tsp_array_callbacks.c",
        include_str!("../../runtime/tsp_array_callbacks.c"),
    ),
    (
        "tsp_array_mutation.c",
        include_str!("../../runtime/tsp_array_mutation.c"),
    ),
    (
        "tsp_array_transform.c",
        include_str!("../../runtime/tsp_array_transform.c"),
    ),
    (
        "tsp_array_methods.c",
        include_str!("../../runtime/tsp_array_methods.c"),
    ),
    (
        "tsp_generator.c",
        include_str!("../../runtime/tsp_generator.c"),
    ),
    ("tsp_promise.c", include_str!("../../runtime/tsp_promise.c")),
    ("tsp_error.c", include_str!("../../runtime/tsp_error.c")),
    (
        "tsp_std_parse.c",
        include_str!("../../runtime/tsp_std_parse.c"),
    ),
    (
        "tsp_std_string.c",
        include_str!("../../runtime/tsp_std_string.c"),
    ),
    ("tsp_builtin.c", include_str!("../../runtime/tsp_builtin.c")),
    ("tsp_entry.c", include_str!("../../runtime/tsp_entry.c")),
    ("tsp_console.c", include_str!("../../runtime/tsp_console.c")),
    ("tsp_std.c", include_str!("../../runtime/tsp_std.c")),
    ("tsp_json.c", include_str!("../../runtime/tsp_json.c")),
    (
        "tsp_json_parse.c",
        include_str!("../../runtime/tsp_json_parse.c"),
    ),
    ("tsp_math.c", include_str!("../../runtime/tsp_math.c")),
    ("tsp_process.c", include_str!("../../runtime/tsp_process.c")),
    ("tsp_timers.c", include_str!("../../runtime/tsp_timers.c")),
    (
        "tsp_timers_builtin.c",
        include_str!("../../runtime/tsp_timers_builtin.c"),
    ),
    (
        "tsp_encoding.c",
        include_str!("../../runtime/tsp_encoding.c"),
    ),
    ("tsp_date.c", include_str!("../../runtime/tsp_date.c")),
];

/// Inlines the Rust FFI declarations into `tsp_runtime.h` for compilation.
pub(crate) fn runtime_header_bundle() -> String {
    RUNTIME_HEADER.replace("#include \"tsp_runtime_ffi.h\"", RUNTIME_FFI_HEADER)
}

/// Renders the shared C11 runtime header followed by every runtime module with
/// its local `#include "tsp_runtime.h"` removed.
pub(crate) fn runtime_bundle() -> String {
    let mut code = String::new();
    code.push_str(&runtime_header_bundle());
    code.push('\n');
    for (name, source) in RUNTIME_FILES {
        code.push_str(&format!("\n/* ---- embedded runtime: {name} ---- */\n"));
        code.push_str(&strip_runtime_include(source));
        code.push('\n');
    }
    code
}

fn strip_runtime_include(source: &str) -> String {
    source
        .lines()
        .filter(|line| line.trim() != "#include \"tsp_runtime.h\"")
        .collect::<Vec<_>>()
        .join("\n")
}
