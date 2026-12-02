use std::path::PathBuf;

use tsp::project::{check_modules, ProjectDiagnostic, ProjectSource};

fn check(files: &[(&str, &str)]) -> Vec<ProjectDiagnostic> {
    let sources = files
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect::<Vec<_>>();
    check_modules(&sources)
}

fn deadlocks(diagnostics: &[ProjectDiagnostic]) -> Vec<&ProjectDiagnostic> {
    diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.diagnostic.code.as_deref() == Some("module-initialization-deadlock")
        })
        .collect()
}

#[test]
fn reports_top_level_await_of_a_promise_that_can_never_settle() {
    let diagnostics = check(&[
        (
            "src/a.tsp",
            r#"
import { gate } from "./b"
await gate
export const ready = 1
"#,
        ),
        (
            "src/b.tsp",
            r#"
export const gate = import("./a")
"#,
        ),
    ]);

    let deadlocks = deadlocks(&diagnostics);
    assert_eq!(deadlocks.len(), 1, "{diagnostics:#?}");
    let diagnostic = deadlocks[0];
    assert_eq!(diagnostic.path, PathBuf::from("src/a.tsp"));
    assert!(
        diagnostic.diagnostic.message.contains("deadlock"),
        "{diagnostic:#?}"
    );
    assert!(
        diagnostic.diagnostic.message.contains("src/a.tsp"),
        "{diagnostic:#?}"
    );
}

#[test]
fn reports_direct_top_level_dynamic_import_waits_that_form_a_cycle() {
    let diagnostics = check(&[
        ("src/a.tsp", "await import(\"./b\")"),
        ("src/b.tsp", "await import(\"./a\")"),
    ]);

    let deadlocks = deadlocks(&diagnostics);
    assert_eq!(deadlocks.len(), 1, "{diagnostics:#?}");
}

#[test]
fn plain_dynamic_import_cycles_are_not_initialization_deadlocks() {
    let diagnostics = check(&[
        ("src/a.tsp", "export const loadA = import(\"./b\")"),
        ("src/b.tsp", "export const loadB = import(\"./a\")"),
    ]);

    assert!(deadlocks(&diagnostics).is_empty(), "{diagnostics:#?}");
}

#[test]
fn reports_mixed_wait_cycles_at_the_await_in_stable_order() {
    let awaited = "export const before = 1; await import('./a')";
    let mut files = [
        ("a.tsp", "import './b'; export const ready = 1"),
        ("b.tsp", "export * from './c'"),
        ("c.tsp", awaited),
        ("d.tsp", "await import('./e')"),
        ("e.tsp", "import './d'"),
        ("f.tsp", "import './g'"),
        ("g.tsp", "import './f'"),
    ];
    let original = check(&files);
    let cycles = deadlocks(&original);
    assert_eq!(original.len(), 2, "{original:#?}");
    assert_eq!(cycles.len(), 2, "{original:#?}");
    assert_eq!(cycles[0].path, PathBuf::from("c.tsp"));
    assert_eq!(
        cycles[0].diagnostic.span.start,
        awaited.find("await").unwrap()
    );
    for member in ["a.tsp", "b.tsp", "c.tsp"] {
        assert!(cycles[0].diagnostic.message.contains(member));
    }
    assert_eq!(cycles[1].path, PathBuf::from("d.tsp"));
    for _ in 0..files.len() {
        files.rotate_left(1);
        assert_eq!(check(&files), original);
    }
}

#[test]
fn static_cycles_require_a_definite_internal_dynamic_wait() {
    for (dependency, body) in [
        ("import './b'", "import './a'; await import('./leaf')"),
        ("import './b'", "import './a'; await 0"),
        ("import './b'", "const pending = import('./a')"),
        ("import './b'", "if (Boolean(0)) { await import('./a') }"),
        ("import type { B } from './b'", "await import('./a')"),
    ] {
        let module = format!("export interface B {{}}\n{body}");
        let diagnostics = check(&[("a.tsp", dependency), ("b.tsp", &module), ("leaf.tsp", "")]);
        assert!(
            diagnostics.is_empty(),
            "{dependency}, {body}: {diagnostics:#?}"
        );
    }
}

#[test]
fn records_only_waits_executed_by_module_initialization() {
    for (source, expected) in [
        ("{ await import('./a') }", 1),
        ("for (const value of [await import('./a')]) {}", 1),
        ("for (const key in [await import('./a')]) {}", 1),
        ("namespace N { { await import('./a') } }", 1),
        ("class C { static { await import('./a') } }", 1),
        ("if (true) { await import('./a') }", 1),
        ("if (false) { await import('./a') }", 0),
        ("if (flag()) { await import('./a') }", 0),
        (
            "if (flag()) { await import('./a') } else { await import('./a') }",
            1,
        ),
        ("if (flag()) { await import('./a') } else { await 0 }", 0),
        (
            "if (flag()) { for (const x of [1]) { await import('./a') } } else { await import('./a') }",
            1,
        ),
        (
            "if (flag()) { for (const x of []) { await import('./a') } } else { await import('./a') }",
            0,
        ),
        (
            r#"import { Promise } from "std/async"
import { Error } from "std"
async function fail(): Promise<Number, Error> { return Promise.reject(new Error()) }
if (Boolean(0)) { try { await fail() } catch { await import('./a') } } else { await import('./a') }"#,
            0,
        ),
        ("while (true) { break; await import('./a') }", 0),
        ("do { await import('./a'); break } while (false)", 1),
        ("match (true) { true => await import('./a'), _ => 0 }", 1),
        ("try {} finally { await import('./a') }", 1),
        ("async function f() { await import('./a') }; f()", 0),
        ("const f = async () => await import('./a')", 0),
        ("class C { field = import('./a') }", 0),
    ] {
        let source = format!("function flag(): Boolean {{ return false }}\n{source}");
        let diagnostics = check(&[("a.tsp", &source)]);
        assert_eq!(diagnostics.len(), expected, "{source}: {diagnostics:?}");
        assert_eq!(deadlocks(&diagnostics).len(), expected, "{source}");
    }
}

#[test]
fn tracks_the_value_at_each_await_with_lexical_shadowing() {
    for (body, expected) in [
        ("p = 1; await p", 0),
        ("{ const q = p; p = 1; await q }", 1),
        ("{ let p = 1; await p }; await p", 1),
        ("{ let p = 1; await p }", 0),
        ("if (flag()) { p = 1 }; await p", 0),
        ("if (false) { p = 1 }; await p", 1),
        ("p = 1; if (flag()) { p = import('./a') }; await p", 0),
        (
            "p = 1; if (flag()) { p = import('./a') } else { p = import('./a') }; await p",
            1,
        ),
        ("function clear() { p = 1 }; clear(); await p", 0),
        (
            "function clear() { p = 1 }; if (flag()) { clear() }; await p",
            0,
        ),
    ] {
        let source = format!(
            "function flag(): Boolean {{ return false }}\nlet p: unknown = import('./a'); {body}"
        );
        let diagnostics = check(&[("a.tsp", &source)]);
        assert_eq!(diagnostics.len(), expected, "{body}: {diagnostics:?}");
        assert_eq!(deadlocks(&diagnostics).len(), expected, "{body}");
    }
}

#[test]
fn observes_exported_values_after_initialization_through_reexports() {
    for (last, expected) in [("1", 0), ("import('./a')", 1)] {
        let source = format!("export let pending: unknown = import('./a'); pending = {last}");
        let diagnostics = check(&[
            ("a.tsp", "import { gate } from './link'; { await gate }"),
            ("link.tsp", "export { pending as gate } from './source'"),
            ("source.tsp", &source),
        ]);
        assert_eq!(diagnostics.len(), expected, "{diagnostics:?}");
        assert_eq!(deadlocks(&diagnostics).len(), expected);
    }
}

#[test]
fn reports_each_component_once_in_stable_order() {
    let mut files = [
        ("a.tsp", "{ await import('./b') }"),
        ("b.tsp", "{ await import('./a') }"),
        ("c.tsp", "{ await import('./d') }"),
        ("d.tsp", "{ await import('./c') }"),
        ("e.tsp", "import './f'"),
        ("f.tsp", "import './e'"),
    ];
    let original = check(&files);
    assert_eq!(deadlocks(&original).len(), 2, "{original:?}");
    for _ in 0..files.len() {
        files.rotate_left(1);
        assert_eq!(check(&files), original);
    }
}
