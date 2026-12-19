use tsp::{
    ast::StatementKind, check_project_sources, expand, expand_with_modules, project::ProjectSource,
    Diagnostic, MacroModule,
};

fn macro_source(helpers: &str, body: &str) -> String {
    format!(
        r#"
import type {{ ClassDeclaration }} from "std/ast"
import {{ createClassDeclaration }} from "std/ast"
{helpers}
macro Probe(t: ClassDeclaration): ClassDeclaration {{
  {body}
  return t
}}
@Probe
class Original {{}}
"#
    )
}

fn assert_macro_value(source: &str) {
    let tree = expand(source).expect("macro execution");
    assert!(tree
        .statements
        .iter()
        .any(|s| matches!(&s.kind, StatementKind::Class(c) if c.name.name == "Verified")));
}

fn ct_source(helpers: &str, body: &str) -> String {
    format!(
        r#"
import {{ Evaluation, EvaluationTarget }} from "std"
{helpers}
@Evaluation(EvaluationTarget.CompileTime)
function probe(): Boolean {{ {body} }}
annotation Expected {{ constructor(value: true) {{}} }}
@Expected(probe())
class Original {{}}
"#
    )
}

fn ct_diagnostics(source: &str) -> Vec<Diagnostic> {
    check_project_sources(&[ProjectSource::new("main.tsp", source)])
        .into_iter()
        .map(|d| d.diagnostic)
        .collect()
}

fn assert_error_at(
    source: &str,
    diagnostics: &[Diagnostic],
    code: &str,
    snippet: &str,
    message: &str,
) {
    assert!(
        diagnostics.iter().any(|d| d.code.as_deref() == Some(code)
            && d.message.contains(message)
            && source.get(d.span.start..d.span.end) == Some(snippet)),
        "expected {code} at {snippet}: {diagnostics:?}"
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn bounds_trap_on_live_indices_and_preserve_holes() {
    for exp in ["[1][1]", "[]?.[0]", "[1][1e30]"] {
        let source = macro_source("", &format!("const value = {exp}"));
        assert_error_at(
            &source,
            &expand(&source).unwrap_err(),
            "macro-execution",
            exp,
            "out of bounds",
        );
        let source = ct_source("", &format!("const value = {exp}\nreturn true"));
        assert_error_at(
            &source,
            &ct_diagnostics(&source),
            "compile-time-evaluation",
            exp,
            "out of bounds",
        );
    }
    assert_macro_value(&macro_source(
        "",
        r#"if ([,][0] === undefined && null?.[0] === undefined) {
      return ClassDeclaration.create("Verified", [])
    }"#,
    ));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn casts_check_values_in_both_evaluators() {
    let function = "function read(x: unknown): String { return x as Text }";
    let helper = format!(
        r#"import {{ String as Text }} from "std"
{function}"#
    );
    let source = macro_source(&helper, "const ignored = read(1)");
    assert_error_at(
        &source,
        &expand(&source).unwrap_err(),
        "macro-execution",
        "x as Text",
        "cast from Int to String failed",
    );
    assert_macro_value(&macro_source(
        &helper,
        r#"if (read("ok") === "ok") { return ClassDeclaration.create("Verified", []) }"#,
    ));
    let helper = helper.replace(
        function,
        &format!("@Evaluation(EvaluationTarget.CompileTime)\n{function}"),
    );
    let source = ct_source(&helper, "const ignored = read(1)\nreturn true");
    assert_error_at(
        &source,
        &ct_diagnostics(&source),
        "compile-time-evaluation",
        "x as Text",
        "cast from Int to String failed",
    );
    let source = ct_source(&helper, r#"return read("ok") === "ok""#);
    assert_eq!(ct_diagnostics(&source), []);
}

#[test]
fn unsupported_cast_targets_do_not_succeed_by_spelling() {
    let helper = "class String { marker: Int = 1 }\nfunction read(x: unknown): String { return x as String }";
    let source = macro_source(helper, r#"const ignored = read("string")"#);
    assert_error_at(
        &source,
        &expand(&source).unwrap_err(),
        "macro-execution",
        "x as String",
        "cannot verify",
    );
    let source = ct_source(
        &helper.replace(
            "function read",
            "@Evaluation(EvaluationTarget.CompileTime)\nfunction read",
        ),
        r#"const ignored = read("string")
return true"#,
    );
    assert_error_at(
        &source,
        &ct_diagnostics(&source),
        "compile-time-evaluation",
        "x as String",
        "cannot verify",
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn array_arguments_results_and_index_writes_keep_identity() {
    let helpers = r#"
function same(a: Int[], b: Int[]): Boolean { return a === b }
function create(): Int[] { return [0] }
function bump(a: Int[]): Int { a[0] = a[0] + 1; return a[0] }
"#;
    let body = r#"
  const a = create()
  const alias = a
  const other = create()
  const ok = same(a, alias) && !same(a, other) && bump(alias) === 1
    && bump(alias) === 2 && a[0] === 2 && other[0] === 0
"#;
    assert_macro_value(&macro_source(
        helpers,
        &format!(
            r#"{body}
if (ok) {{ return ClassDeclaration.create("Verified", []) }}"#
        ),
    ));
    let ct_helpers = helpers.replace(
        "function ",
        "@Evaluation(EvaluationTarget.CompileTime)\nfunction ",
    );
    let source = ct_source(&ct_helpers, &format!("{body}\nreturn ok"));
    assert_eq!(ct_diagnostics(&source), []);
}

#[test]
fn for_in_and_match_in_compile_time_functions() {
    for body in EVALUATOR_CONTROL_FLOW {
        let source = ct_source("", body);
        assert_eq!(ct_diagnostics(&source), [], "{body}");
    }
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn for_in_and_match_in_macro_helpers() {
    for body in EVALUATOR_CONTROL_FLOW {
        let helper = format!("function check(): Boolean {{ {body} }}");
        assert_macro_value(&macro_source(
            &helper,
            r#"if (check()) { return ClassDeclaration.create("Verified", []) }"#,
        ));
    }
}

const EVALUATOR_CONTROL_FLOW: &[&str] = &[
    r#"let keys = ""
       let key = "outer"
       for (const key in [9, 8, 7]) {
         if (key === "1") { continue }
         keys = keys + key
       }
       if (key !== "outer") { return false }
       for (key in "😀a") {
         keys = keys + key
         if (key === "2") { break }
       }
       return key === "2" && keys === "02012""#,
    r#"let count = 0
       const result = match (4) {
         n => {
           count = count + 1;
           const local = n + count
           local
         }
       }
       match (0) { _ => { count = count + 1; } }
       return result === 5 && count === 2"#,
    r#"const result = match (1) {
         _ => {
           for (const key in [9]) { yield key; }
           "miss"
         }
       }
       return result === "0""#,
    r#"match (1) { _ => { return true } }
       return false"#,
    r#"let count = 0
       match (1) { _ => { if (true) { count = count + 1 } } }
       const nested = match (0) { _ => { match (1) { _ => { yield 4; } } } }
       return count === 1 && nested === 4"#,
];

#[test]
fn a_semicolon_discards_the_match_tail_in_both_evaluators() {
    let body = "const value = match (1) { _ => { true; } }\nreturn value";
    let source = ct_source("", body);
    assert_error_at(
        &source,
        &ct_diagnostics(&source),
        "compile-time-evaluation",
        "match (1) { _ => { true; } }",
        "must produce a value",
    );
    let source = macro_source(
        &format!("function check(): Boolean {{ {body} }}"),
        "check()",
    );
    assert_error_at(
        &source,
        &expand(&source).unwrap_err(),
        "macro-execution",
        "match (1) { _ => { true; } }",
        "must produce a value",
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn for_of_visits_code_points_and_preserves_lone_surrogates() {
    let helper = r#"function count(text: String): Int {
      let n = 0
      for (const ch of text) { n = n * 10 + ch.length }
      return n
    }"#;
    let expr = r#"count("a😀b") === 121 && count("😀"[0]) === 1 && count("") === 0"#;
    assert_macro_value(&macro_source(
        helper,
        &format!(r#"if ({expr}) {{ return ClassDeclaration.create("Verified", []) }}"#),
    ));
    let source = ct_source(
        &format!("@Evaluation(EvaluationTarget.CompileTime)\n{helper}"),
        &format!("return {expr}"),
    );
    assert_eq!(ct_diagnostics(&source), []);
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn macro_array_parameter_requires_the_standard_identity() {
    for (imports, name, good) in [
        (
            r#"import type { Array as Seq } from "std/collections""#,
            "Seq",
            true,
        ),
        (
            r#"import type * as Collections from "std/collections""#,
            "Collections.Array",
            true,
        ),
        ("class Array<T> { marker: Int = 1 }", "Array", false),
        ("", "Array", false),
    ] {
        let helper = format!("{imports}\nfunction read(a: {name}<Int>): Int {{ return a[0] }}");
        let source = macro_source(
            &helper,
            r#"if (read([1]) === 1) { return ClassDeclaration.create("Verified", []) }"#,
        );
        if good {
            assert_macro_value(&source);
        } else {
            assert!(expand(&source)
                .unwrap_err()
                .iter()
                .any(|d| d.code.as_deref() == Some("macro-argument-type")));
        }
    }
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn macro_array_aliases_keep_their_element_constraints() {
    let aliases = r#"import type { Array } from "std/collections"
type Sequence<T = String> = Array<T>
type Words = Sequence"#;
    for (ty, good) in [
        ("Words", false),
        ("Sequence<Int>", true),
        ("Sequence<String>", false),
    ] {
        let source = macro_source(
            &format!("{aliases}\nfunction accept(a: {ty}): Boolean {{ return true }}"),
            r#"if (accept([1])) { return ClassDeclaration.create("Verified", []) }"#,
        );
        if good {
            assert_macro_value(&source);
        } else {
            assert!(expand(&source)
                .unwrap_err()
                .iter()
                .any(|d| d.code.as_deref() == Some("macro-argument-type")));
        }
    }
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn macro_array_parameter_follows_type_reexports_and_rejects_ambiguity() {
    let root = macro_source(
        r#"import type * as Types from "./barrel"
function accept(a: Types.Seq<Int>): Boolean { return true }"#,
        r#"if (accept([1])) { return ClassDeclaration.create("Verified", []) }"#,
    );
    let base = MacroModule::new(
        "./base",
        r#"import type { ReadonlyArray as Seq } from "std/collections"
export type { Seq }"#,
    );
    let local = MacroModule::new("./local", "export class Seq<T> {}");
    for (extra, good) in [("", true), (r#"export * from "./local""#, false)] {
        let barrel = MacroModule::new("./barrel", format!("export * from \"./base\"\n{extra}"));
        let result = expand_with_modules(&root, &[base.clone(), local.clone(), barrel]);
        if good {
            assert!(result
                .unwrap()
                .statements
                .iter()
                .any(|s| matches!(&s.kind, StatementKind::Class(c) if c.name.name == "Verified")));
        } else {
            assert!(result
                .unwrap_err()
                .iter()
                .any(|d| d.code.as_deref() == Some("macro-argument-type")));
        }
    }
}

#[test]
fn module_constant_array_identity_survives_separate_annotation_calls() {
    let source = r#"import { Evaluation, EvaluationTarget } from "std"
const shared = [[0]]
@Evaluation(EvaluationTarget.CompileTime)
function read(): Int[][] { return shared }
@Evaluation(EvaluationTarget.CompileTime)
function allocate(): Int[][] { return [[0]] }
annotation Expected { constructor(x: true) {} }
@Expected(read() === read() && shared[0] === read()[0] && allocate() !== allocate())
class C {}"#;
    assert_eq!(ct_diagnostics(source), []);
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn local_array_cycles_keep_identity_across_helper_calls() {
    let helpers = r#"
function link(first: unknown[], other: unknown[]): unknown[] {
  first[0] = other
  other[0] = first
  return first
}
function check(unlink: Boolean): Boolean {
  const first: unknown[] = [0]
  const other: unknown[] = [0]
  const alias = link(first, other)
  const same = alias === first && alias[0] === other && other[0] === first && first !== other
  if (unlink) { other[0] = 7; return same && other[0] === 7 }
  return same
}"#;
    let expression = "check(true) && check(false)";
    let source = macro_source(
        helpers,
        &format!(r#"if ({expression}) {{ return ClassDeclaration.create("Verified", []) }}"#),
    );
    for _ in 0..3 {
        assert_macro_value(&source);
    }
    let helpers = helpers.replace(
        "function ",
        "@Evaluation(EvaluationTarget.CompileTime)\nfunction ",
    );
    assert_eq!(
        ct_diagnostics(&ct_source(&helpers, &format!("return {expression}"))),
        []
    );
}

#[test]
fn annotation_materialization_rejects_only_cycles_in_the_final_value() {
    let source = r#"
import { Evaluation, EvaluationTarget } from "std"
@Evaluation(EvaluationTarget.CompileTime)
function build(cut: Boolean): Int[] {
  const result: Int[] = [7]
  const alias: unknown[] = result
  alias[0] = result
  if (cut) { alias[0] = 7 }
  return result
}
annotation Flag { constructor(x: true) {} }
annotation Values { constructor(xs: Int[]) {} }
annotation Matrix { constructor(xs: Int[][]) {} }
@Flag(build(false).length === 1)
@Values(build(true))
class Good {}
const shared = [7]
@Matrix([shared, shared])
class Shared {}
"#;
    assert_eq!(ct_diagnostics(source), []);
    let invalid = format!("{source}\n@Values(build(false))\nclass Bad {{}}");
    let diagnostics = ct_diagnostics(&invalid);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:?}");
    assert_error_at(
        &invalid,
        &diagnostics,
        "compile-time-evaluation",
        "build(false)",
        "cyclic array cannot be materialized as an annotation constant",
    );
}
