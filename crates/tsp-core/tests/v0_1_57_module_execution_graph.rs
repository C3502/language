use std::path::Path;
use tsp::check_project_sources;
use tsp::project::{build_module_graph, ExportKinds, ProjectSource};

fn sources(files: &[(&str, &str)]) -> Vec<ProjectSource> {
    files
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect()
}

fn assert_cycle_reads(body: &str, expected: &[&str]) {
    let code = format!("import {{ ready }} from \"./a\"\n{body}");
    let graph = build_module_graph(&sources(&[
        ("a.tsp", "import \"./b\"\nexport const ready = 1"),
        ("b.tsp", &code),
    ]));
    assert!(
        graph.parse_failures().is_empty(),
        "{:?}",
        graph.parse_failures()
    );
    let spans = graph
        .diagnostics()
        .iter()
        .map(|entry| {
            assert_eq!(
                entry.diagnostic.code.as_deref(),
                Some("module-tdz"),
                "{entry:?}"
            );
            assert_eq!(entry.path, Path::new("b.tsp"));
            entry.diagnostic.span.start
        })
        .collect::<Vec<_>>();
    let offsets = expected
        .iter()
        .map(|snippet| code.find(snippet).unwrap() + snippet.rfind("ready").unwrap())
        .collect::<Vec<_>>();
    assert_eq!(spans, offsets);
}

#[test]
fn reports_reads_until_the_actual_await_operand_finishes() {
    assert_cycle_reads(
        "const first = ready\nconst pair = [await ready, ready]\nconst last = ready",
        &["first = ready", "await ready"],
    );
}

#[test]
fn function_awaits_do_not_suspend_the_calling_module() {
    assert_cycle_reads(
        r#"
const deferred = async () => await 0
const afterClosure = ready
async function pause() { await 0 }
const pending = pause()
const afterCall = ready
await pending
const afterAwait = ready"#,
        &["afterClosure = ready", "afterCall = ready"],
    );
}

#[test]
fn certain_branches_and_namespaces_execute_in_order() {
    assert_cycle_reads(
        r#"
if (false) { await 0 } else { const alternate = ready }
if (true) { const taken = ready }
const chosen = false ? 0 : ready
namespace Outer {
  export namespace Inner {
    export const nested = ready
    const pause = await 0
  }
  export const later = ready
}
const last = ready"#,
        &[
            "alternate = ready",
            "taken = ready",
            "0 : ready",
            "nested = ready",
        ],
    );
}

#[test]
fn unknown_control_flow_is_conservative_and_shadowed_imports_are_local() {
    assert_cycle_reads(
        r#"
function maybe(): Boolean { return false }
if (maybe()) { const conditional = ready }
while (maybe()) { const repeated = ready }
while (false) { await 0 }
namespace Inner { const ready = 1; const local = ready }
const definite = ready
if (maybe()) { await 0 }
const afterPossibleAwait = ready"#,
        &["definite = ready"],
    );
}

#[test]
fn global_conflicts_span_static_and_type_only_edges_and_exclude_dynamic_targets() {
    let graph = build_module_graph(&sources(&[
        ("main.tsp", "import \"./left\"\nimport type { Marker } from \"./right\"\nconst later = import(\"./lazy\")"),
        ("left.tsp", "declare global { interface Number { field: Number; convert(x: Number): Number } }"),
        ("right.tsp", "export interface Marker {}\ndeclare global { interface Number { convert(x: String): Number; field: String } }"),
        ("lazy.tsp", "declare global { interface Number { field: Boolean } }"),
    ]));
    assert!(
        graph.parse_failures().is_empty(),
        "{:?}",
        graph.parse_failures()
    );
    let [diagnostic] = graph.diagnostics() else {
        panic!("{:?}", graph.diagnostics())
    };
    assert_eq!(
        diagnostic.diagnostic.code.as_deref(),
        Some("global-extension-conflict")
    );
    assert_eq!(diagnostic.path, Path::new("right.tsp"));
    assert!(diagnostic.diagnostic.message.contains("left.tsp"));
    assert_eq!(
        graph.global_extension_conflicts()[0].first_module,
        Path::new("left.tsp")
    );
    assert_eq!(graph.global_extension_conflicts()[0].member, "field");
}

#[test]
fn direct_exports_mask_only_their_own_kind_in_both_graph_and_checker() {
    for (direct, star) in [
        ("export interface Same {}", "export const Same: Number = 1"),
        ("export const Same: Number = 1", "export interface Same {}"),
    ] {
        let barrel = format!("{direct}\nexport * from \"./dep\"");
        let files = sources(&[
            ("dep.tsp", star), ("barrel.tsp", &barrel),
            ("main.tsp", "import { Same, type Same as Shape } from \"./barrel\"\nconst invalidValue: String = Same\nconst invalidType: Shape = 1"),
        ]);
        let graph = build_module_graph(&files);
        assert!(graph.diagnostics().is_empty(), "{:?}", graph.diagnostics());
        let export = graph.module("barrel.tsp").unwrap().export("Same").unwrap();
        assert_eq!(export.kinds, ExportKinds::BOTH);
        assert!(!export.ambiguous);
        assert_eq!(export.origins.len(), 2);
        let diagnostics = check_project_sources(&files);
        assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
        assert!(
            diagnostics
                .iter()
                .all(|entry| entry.diagnostic.code.as_deref() == Some("initializer-type-mismatch")),
            "{diagnostics:?}"
        );
    }
}

#[test]
fn explicit_named_reexport_disambiguates_just_the_selected_kind() {
    let files = sources(&[
        ("barrel.tsp", "export type { Same } from \"./left\"\nexport * from \"./right\"\nexport * from \"./left\""),
        ("left.tsp", "export class Same {}"), ("right.tsp", "export class Same {}"),
        ("type-user.tsp", "import type { Same } from \"./barrel\""),
        ("value-user.tsp", "import { Same } from \"./barrel\""),
    ]);
    let graph = build_module_graph(&files);
    let [diagnostic] = graph.diagnostics() else {
        panic!("{:?}", graph.diagnostics())
    };
    assert_eq!(diagnostic.path, Path::new("value-user.tsp"));
    assert_eq!(
        diagnostic.diagnostic.code.as_deref(),
        Some("ambiguous-export")
    );
}

#[test]
fn an_earlier_async_dependency_does_not_mask_a_separate_synchronous_cycle() {
    let graph = build_module_graph(&sources(&[
        ("entry.tsp", "import \"./async\"\nimport \"./a\""),
        ("async.tsp", "await 0"),
        ("a.tsp", "import \"./b\"\nexport const value = 1"),
        (
            "b.tsp",
            "namespace Inner { import { value as other } from \"./a\"; const early = other }",
        ),
    ]));
    let [diagnostic] = graph.diagnostics() else {
        panic!("{:?}", graph.diagnostics())
    };
    assert_eq!(diagnostic.path, Path::new("b.tsp"));
    assert_eq!(diagnostic.diagnostic.code.as_deref(), Some("module-tdz"));
}

#[test]
fn cyclic_star_reexports_preserve_each_kind_for_every_importer() {
    let files = sources(&[
        ("a.tsp", "export interface Same {}\nexport * from \"./b\""),
        ("b.tsp", "export const Same: Number = 1\nexport * from \"./a\""),
        ("main.tsp", "import type { Same as Shape } from \"./b\"\nimport { Same } from \"./a\"\nconst badValue: String = Same\nconst badType: Shape = 1"),
    ]);
    let graph = build_module_graph(&files);
    assert!(graph.diagnostics().is_empty(), "{:?}", graph.diagnostics());
    for path in ["a.tsp", "b.tsp"] {
        assert_eq!(
            graph.module(path).unwrap().export("Same").unwrap().kinds,
            ExportKinds::BOTH
        );
    }
    let diagnostics = check_project_sources(&files);
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(
        diagnostics
            .iter()
            .all(|entry| entry.diagnostic.code.as_deref() == Some("initializer-type-mismatch")),
        "{diagnostics:?}"
    );
}

#[test]
fn links_namespace_named_and_star_reexports_for_project_consumers() {
    let files = sources(&[
        ("model.tsp", "export class Model {}"),
        ("values.tsp", "export const count: Number = 1"),
        ("api.tsp", "export namespace Api { export { Model as Item } from \"./model\"; export * from \"./values\" }"),
        ("main.tsp", "import { Api } from \"./api\"\nconst ok: Api.Item = new Api.Item()\nconst badValue: String = Api.count\nconst badType: Api.Item = 1"),
    ]);
    let graph = build_module_graph(&files);
    assert_eq!(
        graph.module("api.tsp").unwrap().static_dependencies.len(),
        2
    );
    let diagnostics = check_project_sources(&files);
    assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
    assert!(
        diagnostics
            .iter()
            .all(|entry| entry.path == Path::new("main.tsp")
                && entry.diagnostic.code.as_deref() == Some("initializer-type-mismatch")),
        "{diagnostics:?}"
    );
}
