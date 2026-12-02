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
fn class_static_members_execute_in_order_and_instance_initializers_are_deferred() {
    assert_cycle_reads(
        r#"
class Declaration {
  instance = ready
  static first = ready;
  [ready] = ready
  static {
    const inBlock = ready
    { const ready = 0; const local = ready }
  }
  static last = ready
}
const Expression = class ready { static self = ready }
export default class { static defaultField = ready }"#,
        &[
            "[ready]",
            "first = ready",
            "inBlock = ready",
            "last = ready",
            "defaultField = ready",
        ],
    );
}

#[test]
fn static_initializers_observe_suspension_in_member_order() {
    assert_cycle_reads(
        r#"
class Example {
  static first = ready
  static { await ready }
  static last = ready
}
const afterClass = ready"#,
        &["first = ready", "await ready"],
    );
}

#[test]
fn static_calls_evaluate_arguments_before_the_callee_body() {
    assert_cycle_reads(
        r#"
function read(value: Number): Number { return ready }
class Example { static field = read(await ready) }
const afterClass = ready"#,
        &["await ready"],
    );
}

#[test]
fn deferred_class_definitions_are_checked_only_when_reached() {
    assert_cycle_reads(
        r#"
function deferred(value = class { static unused = ready }) {}
function initialize(value = class { static defaultField = ready }) {}
function keep(callback: () => void) {}
keep() { class Deferred { static callbackField = ready } }
function* create() { class Deferred { static generatorField = ready }; yield 1 }
create()
initialize()"#,
        &["defaultField = ready"],
    );
}

#[test]
fn try_and_finally_execute_but_catch_is_conditional() {
    assert_cycle_reads(
        r#"
try { const inTry = ready } finally { const cleanup = ready }
try { await ready } catch { const onRejection = ready } finally { const afterAwait = ready }
const afterTry = ready"#,
        &["inTry = ready", "cleanup = ready", "await ready"],
    );
}

#[test]
fn finally_runs_when_a_loop_body_breaks_or_continues() {
    assert_cycle_reads(
        r#"
function maybe(): Boolean { return false }
do {
  try {
    if (maybe()) { break }
    continue
  } finally { const cleanup = ready }
  const skipped = ready
} while (ready > 0)
const afterLoop = ready"#,
        &["cleanup = ready", "afterLoop = ready"],
    );
}

#[test]
fn a_return_from_a_match_arm_runs_finally_and_leaves_the_callee() {
    assert_cycle_reads(
        r#"
function run(): Number {
  try {
    const value = match (true) { true => { return 0 }, _ => ready }
    const skipped = ready
  } finally { const onReturn = ready }
  return ready
}
run()
const afterCall = ready"#,
        &["onReturn = ready", "afterCall = ready"],
    );
}

#[test]
fn do_while_checks_the_first_body_and_only_reachable_conditions() {
    assert_cycle_reads(
        r#"
do { const first = ready; continue; const skipped = ready } while (ready > 0)
do { break } while (ready > 1)
do { await ready } while (ready > 2)
const afterLoop = ready"#,
        &["first = ready", "ready > 0", "await ready"],
    );
}

#[test]
fn classic_for_checks_the_initializer_condition_and_proven_first_iteration() {
    assert_cycle_reads(
        r#"
for (let initial = ready; ready > 0; ready) { const conditional = ready }
for (let ready = 0; ready < 1; ready++) { const local = ready }
for (ready; false; ready) { await 0; const skipped = ready }
for (; true; ready) { const beforeBreak = ready; break }
for (;;) { const unconditional = ready; break }
for (; !false; ready + 1) { const beforeContinue = ready; continue }
const unreachable = ready"#,
        &[
            "initial = ready",
            "ready > 0",
            "for (ready; false",
            "beforeBreak = ready",
            "unconditional = ready",
            "beforeContinue = ready",
            "ready + 1",
        ],
    );
}

#[test]
fn classic_for_skips_conditional_updates_and_tracks_possible_suspension() {
    assert_cycle_reads(
        r#"
function maybe(): Boolean { return false }
for (; true; ready + 1) {
  if (maybe()) { break }
  const afterPossibleBreak = ready
  break
}
const beforePossibleAwait = ready
for (; maybe(); await 0) { const conditional = ready }
const afterPossibleAwait = ready"#,
        &["beforePossibleAwait = ready"],
    );
    assert_cycle_reads(
        r#"
function maybe(): Boolean { return false }
for (; true; ready + 1) {
  if (maybe()) { break }
  continue
}
const afterPossibleRepeat = ready"#,
        &[],
    );
}

#[test]
fn for_each_sources_execute_before_iteration_or_suspension() {
    for keyword in ["in", "of"] {
        let body = format!(
            "for (const item {keyword} [ready]) {{ const first = ready; await 0 }}
             const afterPossibleAwait = ready"
        );
        assert_cycle_reads(&body, &["[ready]", "first = ready"]);
    }
    assert_cycle_reads(
        "for await (const item of [ready]) { const conditional = ready }
         const afterAwait = ready",
        &["[ready]"],
    );
    assert_cycle_reads(
        "for (const key in [false ? ready : 0]) { const conditional = ready }
         for (const item of [await ready, ready]) {}",
        &["conditional = ready", "await ready"],
    );
}

#[test]
fn construction_checks_only_executed_fields_defaults_and_body_in_definition_scope() {
    for call in ["new Box()", "Box()"] {
        let body = format!(
            r#"
class Box {{
  field = ready
  constructor(value = ready) {{ const inBody = ready; return; const skipped = ready }}
  unused() {{ const deferred = ready }}
}}
{{ const ready = 0; {call} }}"#
        );
        assert_cycle_reads(&body, &["field = ready", "value = ready", "inBody = ready"]);
    }
    assert_cycle_reads(
        r#"
class Unused { field = ready; constructor() { const unused = ready } }
class Box { field = ready; constructor(ready = ready) { const local = ready } }
function flag(): Boolean { return false }
if (flag()) { new Unused() }
new Box(0)"#,
        &["class Box { field = ready"],
    );
    assert_cycle_reads(
        "class Box { constructor(value: Number) { const inBody = ready } }
         new Box(await ready)",
        &["await ready"],
    );
}

#[test]
fn constructor_values_observe_reassignment_shadowing_and_argument_order() {
    assert_cycle_reads(
        r#"
class First { constructor(arg) { const selected = ready } }
class Other { constructor(arg) {} }
let Target = First
new Target(Target = Other)
new Target(0)
{ const Target = class { field = ready }; new Target() }
new (class ready { field = ready })()
function flag(): Boolean { return false }
if (flag()) { Target = First }
new Target(0)"#,
        &["selected = ready", "class { field = ready"],
    );
}

#[test]
fn derived_construction_executes_fields_after_the_actual_super_call() {
    assert_cycle_reads(
        r#"
class Base { constructor(value: Number) { const baseRead = ready } }
class Child extends Base {
  field = ready
  constructor(ready: Number) { super(ready); const local = ready }
}
class Grandchild extends Child {}
class Deferred extends Base {
  field = ready
  constructor() { for (;;) {}; super(0) }
}
new Grandchild(0)
new Deferred()
const unreachable = ready"#,
        &["baseRead = ready", "field = ready"],
    );
}

#[test]
fn imported_constructor_reads_live_bindings_even_after_its_own_module_evaluated() {
    let model = "import { ready } from './a'
                 export default class Box { constructor() { const value = ready } }";
    let files = sources(&[
        ("entry.tsp", "import './a'"),
        ("a.tsp", "import './b'; export const ready = 1"),
        ("b.tsp", "import * as API from './api'; new API.Item()"),
        ("api.tsp", "export { default as Item } from './model'"),
        ("model.tsp", model),
    ]);
    let diagnostics = check_project_sources(&files);
    let [read] = diagnostics.as_slice() else {
        panic!("{diagnostics:#?}");
    };
    assert_eq!(read.diagnostic.code.as_deref(), Some("module-tdz"));
    assert_eq!(read.path, Path::new("model.tsp"));
    assert_eq!(read.diagnostic.span.start, model.rfind("ready").unwrap());
    assert!(read.diagnostic.message.contains("a.tsp"));
}

#[test]
fn known_match_checks_only_the_selected_arm_and_its_binding_scope() {
    assert_cycle_reads(
        r#"
const selected = match ((0)) {
  1 => await 0,
  (0 || 2) if (false) => ready,
  0 if (!false) => { const inArm = ready; yield ready; const skipped = ready },
  _ => ready
}
const shadowed = match (true) { ready => ready }
const afterMatch = ready"#,
        &["inArm = ready", "yield ready", "afterMatch = ready"],
    );
}

#[test]
fn unknown_match_guards_and_patterns_keep_later_arms_conditional() {
    assert_cycle_reads(
        r#"
function maybe(): Boolean { return false }
const guarded = match (true) {
  true if (ready > 0) => ready,
  _ => ready
}
const unknown = match (maybe()) { true => await 0, _ => ready }
const afterPossibleAwait = ready"#,
        &["ready > 0"],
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

#[test]
fn immediate_calls_check_uninitialized_module_bindings_before_suspension() {
    for source in [
        "const x = (() => x)()",
        "function read(): Number { return x }; const y = read(); const x = 1",
        "const result = ((n = x) => n)(); const x = 1",
    ] {
        let graph = build_module_graph(&sources(&[("main.tsp", source)]));
        let [error] = graph.diagnostics() else {
            panic!("{source}: {graph:?}");
        };
        assert_eq!(error.diagnostic.code.as_deref(), Some("module-tdz"));
        let span = error.diagnostic.span;
        assert_eq!(&source[span.start..span.end], "x");
    }
    for source in [
        "const x = () => x",
        "const x = ((x: Number) => x)(1)",
        "const x = (() => { const x = 1; return x })()",
        "const wait = (async () => { await 1; return x })(); const x = 1",
    ] {
        let graph = build_module_graph(&sources(&[("main.tsp", source)]));
        assert!(
            graph.diagnostics().is_empty(),
            "{source}: {:?}",
            graph.diagnostics()
        );
    }
}
