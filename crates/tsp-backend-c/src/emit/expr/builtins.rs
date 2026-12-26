//! Feature-local native entry points; first-class builtins carry the same
//! entry point as a function pointer rather than using a global registry.

use super::c_string_literal;

pub(super) fn entry(module: &str, name: &str) -> &'static str {
    match name.split('.').next().unwrap_or(name) {
        "Console" => "tsp_console_call",
        "Math" => "tsp_math_call",
        "Json" | "JsonValue" => "tsp_call_json_builtin",
        "Date" => "tsp_date_builtin",
        "Base64" | "TextEncoding" => "tsp_encoding_builtin",
        "RegExp" => "tsp_call_regexp_builtin",
        "Timer" | "AbortController" | "AbortSignal" => "tsp_timers_builtin",
        "Process" => "tsp_process_call",
        "Map" | "Set" => "tsp_collections_builtin",
        "Promise" => "tsp_promise_builtin",
        _ if module == "std/math" => "tsp_math_call",
        _ => "tsp_primitive_builtin",
    }
}

pub(super) fn call(module: &str, name: &str, count: usize, args: &str) -> String {
    match name {
        "Console.info" | "Console.log" => format!("tsp_console_info({count}u, {args})"),
        "Console.warn" | "Console.error" => format!("tsp_console_error({count}u, {args})"),
        _ => format!(
            "{}({}, {count}u, {args})",
            entry(module, name),
            c_string_literal(name)
        ),
    }
}
