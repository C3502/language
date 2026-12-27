//! Round-7 Track-1 frontend regressions.

use tsp_diagnostics::render_all;
use tsp_sema::check_file;

fn check(source: &str, expected: Option<&str>) {
    let result = check_file("/entry.tsp", source);
    let diagnostics = result.all_diagnostics();
    let messages = render_all(&diagnostics, &result.analysis.sources);
    match expected {
        Some(code) => assert!(
            diagnostics.iter().any(|d| d.code.as_deref() == Some(code)),
            "expected {code} for:\n{source}\n{messages}"
        ),
        None => assert!(
            !result.has_errors(),
            "unexpected diagnostics for:\n{source}\n{messages}"
        ),
    }
}

#[test]
fn local_initializers_read_their_own_uninitialized_binding() {
    for declaration in [
        "const x: Int = x",
        "const x: Int | undefined = x",
        "const x = x",
        "let x = x + 1",
        "let x: Int = x + 1",
        "let x: Int | undefined = x",
        "const [x, y] = [1, x]",
        "let [a, [x]] = [1, [x]]",
    ] {
        check(
            &format!("function f(): void {{ {declaration}; }}"),
            Some("E3070"),
        );
        check(
            &format!("const x: Int = 42; function f(): void {{ {declaration}; }}"),
            Some("E3070"),
        );
    }
    check(
        "const x: Int = 42; function f(): Int { const y = x; const x = 1; return y + x; }",
        None,
    );
}

#[test]
fn parameter_defaults_initialize_left_to_right_in_every_callable() {
    for source in [
        "function f(x: Int = x): Int { return x; }",
        "function f(x: Int | undefined = x): Boolean { return x == undefined; }",
        "function f(x = x): void {}",
        "const b: Int = 42; function f(a: Int = b, b: Int = 1): Int { return a; }",
        "const x: Int = 42; class C { m(x: Int = x): Int { return x; } }",
        "class C { constructor(x: Int = x) {} }",
        "const f = (x: Int = x) => x;",
        "const b: Int = 42; const f = (a: Int = b, b: Int = 1) => a;",
        "const f = function* (x: Int = x) { yield x; };",
    ] {
        check(source, Some("E3070"));
    }
    for source in [
        "function f(a: Int = 1, b: Int = a): Int { return b; }",
        "class C { constructor(a: Int = 1, b: Int = a) {} m(a: Int = 1, b: Int = a): Int { return b; } }",
        "const f = (a: Int = 1, b: Int = a) => b;",
        "const f = function* (a: Int = 1, b: Int = a) { yield b; };",
    ] { check(source, None); }
}

#[test]
fn only_namespace_let_exports_are_writable() {
    check("namespace N { export let n: Int = 1; } N.n = 2; N.n += 3; ++N.n; const alias = N; alias.n++;", None);
    for write in ["N.n = 2", "N.n += 3", "++N.n"] {
        check(
            &format!("namespace N {{ export const n: Int = 1; }} {write};"),
            Some("E3046"),
        );
    }
    check(
        "namespace N { export function f(): Int { return 1; } } N.f = N.f;",
        Some("E3046"),
    );
    check(
        "namespace N { export namespace Inner {} } N.Inner = N.Inner;",
        Some("E3046"),
    );
}

#[test]
fn contextual_overloads_select_a_unique_compatible_signature() {
    for (first, second) in [("Int", "String"), ("String", "Int")] {
        check(
            &format!(
                r#"
function pick(x: {first}): Int {{ return 1; }}
function pick(x: {second}): Int {{ return 2; }}
interface StringFn {{ (x: String): Int; }}
class Ops {{
  static pick(x: {first}): Int {{ return 1; }}
  static pick(x: {second}): Int {{ return 2; }}
  call(x: {first}): Int {{ return 1; }}
  call(x: {second}): Int {{ return 2; }}
}}
function run(f: StringFn): Int {{ return f("s"); }}
const free: StringFn = pick;
const stat: StringFn = Ops.pick;
const inst: StringFn = new Ops().call;
const set = new Ops().call;
const narrowed: StringFn = set;
run(pick); run(Ops.pick); run(new Ops().call);
set(1); set("s");
"#
            ),
            None,
        );
    }
    check("function pick(x: Int): Int { return 1; } function pick(x: String): Int { return 2; } interface Fn { (x: Boolean): Int; } const f: Fn = pick;", Some("E3055"));
    check("function pick(x: Int): Int { return 1; } function pick(x: Int | String): Int { return 2; } interface Fn { (x: Int): Int; } const f: Fn = pick;", Some("E3059"));
    check("function pick(x: Int): Int { return x; } function pick<T>(x: T): T { return x; } interface Fn { (x: String): String; } const f: Fn = pick;", None);
}

#[test]
fn lexical_closures_cannot_read_or_escape_uninitialized_this() {
    let run = "interface Read { (): Int; } interface Factory { (): Read; } function run(r: Read): Int { return r(); } function runNested(r: Factory): Int { return r()(); }";
    for body in [
        "const read = () => this.x; const n = read(); this.x = 42;",
        "const n = run(() => this.x); this.x = 42;",
        "const n = runNested(() => () => this.x); this.x = 42;",
        "const read = () => this; read(); this.x = 42;",
        "const read = () => this.x; const leaked = read; this.x = 42;",
        "const read = () => this.x; const n = run(read); this.x = 42;",
        "const read = (key: String) => this[key]; read(\"x\"); this.x = 42;",
    ] {
        check(
            &format!("{run} class C {{ x: Int; constructor() {{ {body} }} }}"),
            Some("E3070"),
        );
    }
    check("class Base { value(): Int { return 1; } } class C extends Base { x: Int; constructor() { super(); const f = () => super.value(); this.x = f(); } }", Some("E3070"));
    check("class C { readonly x: Int; constructor() { this.x = 42; const f = () => { this.x = 1; }; } }", Some("E3046"));
    check("class C { x: Int; constructor() { const pure = (a: Int) => a + 1; this.x = pure(1); const read = () => this.x; read(); } }", None);
    check("class C { x: Int; constructor() { const read = () => this.x; this.x = 42; const n = read(); } }", None);
    check("class C { x: Int; constructor() { const read = () => () => this.x; this.x = 42; const n = read()(); } }", None);
    check("class C { x: Int; constructor() { const pure = (a: Int) => a + 1; const read = () => this.x; const n = pure(read()); this.x = n; } }", Some("E3070"));
}

#[test]
fn parenthesized_arrows_typecheck_in_value_and_call_positions() {
    check("const f = (() => 41); const x: Int = (() => 42)(); const y: Int = ((x: Int) => x + 1)(41); const id = ((x => x)); async function f2(): Int { return await (async () => 42)(); }", None);
}
