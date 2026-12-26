//! Regression coverage for Round-5 frontend type and flow checking.

use tsp_diagnostics::render_all;
use tsp_sema::check_file;

fn clean(source: &str) {
    let result = check_file("/entry.tsp", source);
    assert!(
        !result.has_errors(),
        "{}",
        render_all(&result.all_diagnostics(), &result.analysis.sources)
    );
}

fn rejects(source: &str, code: &str) {
    let result = check_file("/entry.tsp", source);
    let diagnostics = result.all_diagnostics();
    assert!(
        diagnostics.iter().any(|d| d.code.as_deref() == Some(code)),
        "expected {code} for:\n{source}\n{}",
        render_all(&diagnostics, &result.analysis.sources)
    );
}

#[test]
fn short_circuit_branches_and_match_keep_mutation_invalidations() {
    for statement in [
        "if (x != null && ((x = null) == null)) { return x.length; }",
        "if (x == null || ((x = null) != null)) {} else { return x.length; }",
        "if (x != null) { if (flag) { x = null; } return x.length; }",
        "if (x != null) { const y = match (flag) { true => (x = null), _ => null }; return x.length; }",
        "if (x != null) { return match (flag) { _ if ((x = null) != null) => 0, _ => x.length }; }",
    ] {
        rejects(
            &format!("function f(input: String | null, flag: Boolean): Int {{ let x = input; {statement} return 0; }}"),
            "E3043",
        );
    }
    clean("function f(x: String | null): Int { if (x != null && x.length > 0) { return x.length; } return 0; }");
    clean(
        r#"
function f(input: String | null, flag: Boolean): Int {
  let x = input;
  if (x != null) {
    return match (flag) {
      true => { x = null; yield 0; },
      false => x.length
    };
  }
  return 0;
}
"#,
    );
}

#[test]
fn loop_back_edges_and_finally_use_all_incoming_paths() {
    for statement in [
        "while (flag) { const n = x.length; x = null; }",
        "do { const n = x.length; x = null; } while (flag);",
        "for (; flag; x = null) { const n = x.length; }",
        "while (x.length > 0) { x = null; }",
        "try { x = null; } finally { const n = x.length; }",
    ] {
        rejects(
            &format!("function f(input: String | null, flag: Boolean): void {{ let x = input; if (x != null) {{ {statement} }} }}"),
            "E3043",
        );
    }
    rejects("function f(x: String | null): Int { try { if (x == null) return 0; } finally { const n = x.length; } return 1; }", "E3043");
    rejects(
        "function f(x: String | null): Int { while (x == null) { break; } return x.length; }",
        "E3043",
    );
    clean("function f(x: String | null): Int { while (x == null) { return 0; } return x.length; }");
    clean("function f(x: String | null): Int { for (; x != null; x.length) { const n = x.length; } return 0; }");
    clean(
        "function f(x: String | null): Int { for (; x == null; ) { return 0; } return x.length; }",
    );
    clean("function f(x: String | null): Int { try { if (x == null) return 0; } finally {} return x.length; }");
}

#[test]
fn match_subtracts_covered_values_not_an_entire_primitive() {
    rejects(
        "function f(x: Int | String): Int { return match (x) { 0 => 0, _ => x.length }; }",
        "E3043",
    );
    rejects(
        "function f(x: String | Int): Int { return match (x) { \"\" => 0, _ => x.length }; }",
        "E3043",
    );
    clean(
        "function f(x: Int | String): Int { return match (x) { (n: Int) => n, _ => x.length }; }",
    );
    clean("function f(x: Boolean | String): Int { return match (x) { true => 0, false => 1, _ => x.length }; }");
    clean("function f(x: 0 | String): Int { return match (x) { 0 => 0, _ => x.length }; }");
}

#[test]
fn match_yield_has_context_and_contributes_its_actual_type() {
    rejects(
        "function f(): Int { return match (true) { _ => { yield \"not Int\"; } }; }",
        "E3055",
    );
    rejects(
        "function f(): Int { const x = match (true) { _ => { yield \"text\"; } }; return x; }",
        "E3055",
    );
    clean("function f(): Int { const x = match (true) { _ => { yield 42; } }; return x; }");
    clean("function f(flag: Boolean): Int { return match (true) { _ => { if (flag) { yield 42; } else { yield 0; } } }; }");
}

#[test]
fn anonymous_generators_check_yield_and_yield_star() {
    clean(
        r#"
import type { Generator } from "std/collections";
const one = function* () { yield 1; };
const two = function* (): Generator<Int, void> { yield* one(); yield 2; };
const asyncOne = async function* () { yield 1; };
const asyncTwo = async function* (): Generator<Int, void> { yield* one(); yield 2; };
"#,
    );
    rejects("import type { Generator } from \"std/collections\"; const f = function* (): Generator<Int, void> { yield \"bad\"; };", "E3055");
}

#[test]
fn readonly_field_is_writable_only_in_its_own_constructor() {
    clean("class C { readonly x: Int; constructor() { this.x = 42; } }");
    rejects(
        "class C { readonly x: Int; constructor(flag: Boolean) { if (flag) this.x = 42; } }",
        "E3071",
    );
    for source in [
        "class C { readonly x: Int = 0; m(): void { this.x = 1; } }",
        "class C { readonly x: Int = 0; } class D extends C { constructor() { super(); this.x = 1; } }",
        "class C { readonly x: Int = 0; constructor() { const f = () => { this.x = 1; }; } }",
        "class C { get x(): Int { return 0; } constructor() { this.x = 1; } }",
    ] {
        rejects(source, "E3046");
    }
}

#[test]
fn super_member_return_type_including_generic_substitution() {
    clean(
        r#"
class Base { value(): Int { return 1; } id<T>(value: T): T { return value; } }
class Sub extends Base {
  value(): Int { return super.value(); }
  title(): String { return super.id<String>("hello"); }
}
"#,
    );
}

#[test]
fn every_callable_union_member_must_accept_the_call() {
    let declarations = "interface A { (x: Int): Int; } interface B { (x: String): Int; } interface C { (x: Int): String; } ";
    for ty in ["A | null", "A | undefined", "A | Int"] {
        rejects(
            &format!("{declarations} function f(g: {ty}): Int {{ return g(1); }}"),
            "E3047",
        );
    }
    rejects(
        &format!("{declarations} function f(g: A | B): Int {{ return g(1); }}"),
        "E3058",
    );
    clean(&format!(
        "{declarations} function f(g: A | null): Int {{ if (g != null) return g(1); return 0; }}"
    ));
    clean(&format!(
        "{declarations} function f(g: A | C): Int | String {{ return g(1); }}"
    ));
    rejects(
        &format!("{declarations} function f(g: A | C): Int {{ return g(1); }}"),
        "E3055",
    );
}

#[test]
fn compound_and_update_check_both_accessor_directions() {
    clean("class C { set x(value: Int) {} } function f(c: C): void { c.x = 1; }");
    for op in ["c.x += 1;", "c.x++;", "--c.x;"] {
        rejects(
            &format!("class C {{ set x(value: Int) {{}} }} function f(c: C): void {{ {op} }}"),
            "E3043",
        );
        rejects(
            &format!(
                "class C {{ get x(): Int {{ return 1; }} }} function f(c: C): void {{ {op} }}"
            ),
            "E3046",
        );
        rejects(&format!("class C {{ private get x(): Int {{ return 1; }} set x(value: Int) {{}} }} function f(c: C): void {{ {op} }}"), "E3044");
    }
}

#[test]
fn constructor_reports_early_reads_and_escapes_through_helpers() {
    rejects("class C { x: Int; constructor() { this.read(); this.x = 1; } read(): Int { return this.helper(); } helper(): Int { return this.x; } }", "E3070");
    rejects("class C { x: Int; constructor() { capture(this); this.x = 1; } } function capture(c: C): void {}", "E3070");
    rejects("class C { x: Int; constructor() { this.read(); this.x = 1; } read(): Int { return 0; } } class D extends C { read(): Int { return this.x; } }", "E3070");
    clean("class C { x: Int; constructor() { this.init(); this.read(); } init(): void { this.x = 1; } read(): Int { return this.x; } }");
    clean("class C { x: Int; constructor() { this.helper(); this.x = 1; } helper(): Int { return 42; } }");
}

#[test]
fn depth_24_nested_calls_type_check() {
    for signature in [
        "function id(x: Int): Int { return x; }",
        "function id<T>(x: T): T { return x; }",
        "function id(x: Int): Int { return x; } function id(x: String): String { return x; }",
    ] {
        let source = format!(
            "{signature}\nconst result: Int = {}1{};",
            "id(".repeat(24),
            ")".repeat(24)
        );
        clean(&source);
    }
}

#[test]
fn zero_argument_generic_static_call_substitutes_explicit_type_arguments() {
    clean(
        r#"
import { Error } from "std"
import { Promise } from "std/async"

async function settle(): Promise<void, Error> {
  const deferred = Promise.withResolvers<Int, Error>()
  deferred.resolve(7)
  const value: Int = await deferred.promise
  if (value < 0) {
    deferred.reject(Error("negative"))
  }
}
"#,
    );
}

#[test]
fn captured_closure_writes_but_not_reads_invalidate_outer_narrowing() {
    let source = |statement: &str| {
        format!(
            r#"
interface Action {{ (): void; }}
function run(action: Action): void {{ action(); }}
function f(input: String | null): Int {{
    let x = input;
    if (x != null) {{
        {statement}
        return x.length;
    }}
    return 0;
}}
"#
        )
    };
    for (writes, reads) in [
        (
            "const g = () => { x = null; }; g();",
            "const g = () => x.length; g();",
        ),
        ("run() { x = null; };", "run() { const n = x.length; };"),
        (
            "const g = function* () { x = null; yield 0; };",
            "const g = function* () { yield x.length; };",
        ),
        (
            "function g(): void { x = null; } g();",
            "function g(): Int { return x.length; } g();",
        ),
        (
            "const g = () => { const nested = () => { x = null; }; nested(); }; g();",
            "const g = () => { let x: Int = 0; x = 1; }; g();",
        ),
    ] {
        rejects(&source(writes), "E3043");
        clean(&source(reads));
    }
    rejects(&source("const g = () => x.length; x = null; g();"), "E3043");
    rejects(
        &source("while (input != null) { const g = () => { x = null; }; g(); break; }"),
        "E3043",
    );
    rejects(
        &source("const g = () => { for (x of [null]) {} }; g();"),
        "E3043",
    );
}

#[test]
fn readonly_constructor_field_may_be_initialized_only_once_per_path() {
    for body in [
        "if (flag) this.x = 1; else this.x = 2;",
        "if (flag) { this.x = 1; return; } this.x = 2;",
        "while (true) { this.x = 1; break; }",
        "do { this.x = 1; } while (false);",
    ] {
        clean(&format!(
            "class C {{ readonly x: Int; constructor(flag: Boolean) {{ {body} }} }}"
        ));
    }
    for body in [
        "this.x = 1; this.x = 2;",
        "if (flag) this.x = 1; this.x = 2;",
        "while (flag) { this.x = 1; }",
        "for (; flag;) { this.x = 1; }",
        "do { this.x = 1; } while (flag);",
        "while (flag) { this.x = 1; break; } this.x = 2;",
        "this.x = 1; this.x += 2;",
        "this.x = 1; this.x++;",
    ] {
        rejects(
            &format!("class C {{ readonly x: Int; constructor(flag: Boolean) {{ {body} }} }}"),
            "E3046",
        );
    }
    rejects(
        "class C { readonly x: Int = 1; constructor() { this.x = 2; } }",
        "E3046",
    );
    rejects(
        "class C { constructor(public readonly x: Int) { this.x = 2; } }",
        "E3046",
    );
}
