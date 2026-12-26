//! Runtime selection regressions over lowered, executable programs.

fn emit(source: &str) -> String {
    let model = tsp_sema::SemanticModel::analyze_file("features.tsp", source);
    assert!(!model.has_errors(), "{:?}", model.diagnostics());
    let output = tsp_backend_js::compile_model(&model);
    assert!(!output.diagnostics.has_errors(), "{:?}", output.diagnostics);
    output.code
}

#[test]
fn console_does_not_embed_optional_namespaces_or_type_only_imports() {
    let code = emit(
        r#"
import { Console } from "std/process"
import type { Date } from "std/time"
Console.info("hello")
"#,
    );
    assert!(code.contains("__tsp_std.Console ="));
    for absent in [
        "__tsp_std.Process =",
        "__tsp_std.Date =",
        "__tsp_std.Json =",
        "__tsp_std.Base64 =",
        "__tsp_std.Timer =",
        "__tsp_std.AbortController =",
        "__tsp_std.Promise =",
        "__tsp_std.RegExp =",
        "class __TspMap",
        "function __tsp_iterate(",
        "function __tsp_enum(",
        "function __tsp_new(",
    ] {
        assert!(!code.contains(absent), "unused runtime section: {absent}");
    }
}

#[test]
fn builtins_in_closure_defaults_keep_their_runtime_dependencies() {
    let code = emit(
        r#"
import { Date } from "std/time"
export const timestamp = (value: Int = Date.timestamp()): Int => value
"#,
    );
    assert!(code.contains("__tsp_std.Date ="));
    assert!(code.contains("function __tsp_enum("));
    assert!(!code.contains("__tsp_std.Json ="));
}

#[test]
fn user_class_method_calls_do_not_pull_member_fallback_sections() {
    let code = emit(
        r#"
import { Console } from "std/process"

class Greeter {
  greet(): String { return "hello" }
}

const greeter: Greeter = Greeter()
Console.info(greeter.greet())
"#,
    );
    assert!(code.contains("class Greeter"));
    assert!(code.contains("__tsp_register_class("));
    for absent in [
        "function __tsp_bigint_member(",
        "function __tsp_array_member(",
        "function __tsp_mix64(",
    ] {
        assert!(
            !code.contains(absent),
            "class method call pulled unused runtime: {absent}"
        );
    }
}
