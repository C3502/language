use tsp::check_project_sources;
use tsp::project::{build_module_graph, ProjectSource};

fn sources(main: &str) -> Vec<ProjectSource> {
    vec![
        ProjectSource::new("main.tsp", main),
        ProjectSource::new(
            "dep.tsp",
            "export let n: Number = 1\nexport interface TypeOnly {}",
        ),
        ProjectSource::new("paths.tsp", r#"export const path = "./dep""#),
    ]
}

#[test]
fn evaluates_constant_strings_for_both_the_graph_and_the_import_type() {
    let files = sources(
        r#"
import { path } from "./paths"
const choices = ["./missing", path]
const choose = (1 + 2 == 3) && true
const a = await import(choose ? choices[1] : "./unused")
const b = await import(match (false) { true => "./missing", false => `./${"dep"}` })
const c = await import(path)
const ok: Number = a.n
const wrongA: String = a.n
const wrongB: String = b.n
const wrongC: String = c.n
"#,
    );
    let graph = build_module_graph(&files);
    assert!(graph.diagnostics().is_empty(), "{:#?}", graph.diagnostics());
    let main = graph
        .modules()
        .iter()
        .find(|m| m.path.ends_with("main.tsp"))
        .unwrap();
    assert_eq!(
        main.dynamic_dependencies
            .iter()
            .map(|d| d.specifier.as_str())
            .collect::<Vec<_>>(),
        ["./dep"; 3]
    );
    let diagnostics = check_project_sources(&files);
    assert_eq!(
        diagnostics
            .iter()
            .map(|d| d.diagnostic.code.as_deref())
            .collect::<Vec<_>>(),
        [Some("initializer-type-mismatch"); 3],
        "{diagnostics:#?}"
    );
}

#[test]
fn rejects_runtime_and_non_string_paths() {
    for expr in [
        "flag ? \"./dep\" : \"./paths\"",
        "false ? \"./dep\" : 1",
        "runtime()",
        "cycle",
    ] {
        let files = sources(&format!("declare function runtime(): String\nconst cycle = cycle\nfunction load(flag: Boolean) {{ return import({expr}) }}"));
        let graph = build_module_graph(&files);
        assert!(
            graph
                .diagnostics()
                .iter()
                .any(|d| d.diagnostic.code.as_deref() == Some("unsupported-dynamic-import-path")),
            "{expr}: {:#?}",
            graph.diagnostics()
        );
    }
}

#[test]
fn namespace_reads_check_the_computed_export_name_and_value_type() {
    for receiver in ["M", "alias", "loaded", "(await import(\"./dep\"))"] {
        let files = sources(&format!(
            r#"
import * as M from "./dep"
const key = "n"
const missing = "absent"
const wide: String = key + ""
const alias = M
const loaded = await import("./dep")
const ok: Number = {receiver}[wide]
const alsoOk: Number = {receiver}["" + key]
const wrong: String = {receiver}[key]
const absent = {receiver}[missing]
"#
        ));
        let ds = check_project_sources(&files);
        assert!(
            ds.iter()
                .any(|d| d.diagnostic.code.as_deref() == Some("initializer-type-mismatch")),
            "{receiver}: {ds:#?}"
        );
        assert!(
            ds.iter().any(|d| matches!(
                d.diagnostic.code.as_deref(),
                Some("module-export-missing" | "namespace-member-missing")
            )),
            "{receiver}: {ds:#?}"
        );
        assert!(
            ds.iter().all(|d| matches!(
                d.diagnostic.code.as_deref(),
                Some(
                    "initializer-type-mismatch"
                        | "module-export-missing"
                        | "namespace-member-missing"
                )
            )),
            "{receiver}: {ds:#?}"
        );
    }
}

#[test]
fn namespace_references_reject_every_computed_write() {
    for receiver in ["M", "alias", "loaded", "(await import(\"./dep\"))"] {
        let main = format!(
            r#"
import * as M from "./dep"
const key = "n"
const alias = M
const loaded = await import("./dep")
declare let runtimeKey: String;
{receiver}[key] = 2;
{receiver}[key] += 1;
++{receiver}[key];
{receiver}[key]--;
{receiver}[runtimeKey] = 2;
[{receiver}[key]] = [3];
"#
        );
        let ds = check_project_sources(&sources(&main));
        for line in main
            .lines()
            .filter(|l| l.starts_with(receiver) || l.starts_with("++") || l.starts_with('['))
        {
            let start = main.find(line).unwrap();
            assert!(
                ds.iter().any(
                    |d| d.diagnostic.code.as_deref() == Some("readonly-assignment")
                        && (start..start + line.len()).contains(&d.diagnostic.span.start)
                ),
                "{line}: {ds:#?}"
            );
        }
    }
}

#[test]
fn accepts_compile_time_helpers_but_rejects_unmarked_calls() {
    let files = sources(
        r#"
import { Evaluation, EvaluationTarget } from "std"
@Evaluation(EvaluationTarget.CompileTime)
function select(stem: String): String { return "./" + stem }
const m = await import(select("dep"))
const ok: Number = m.n
"#,
    );
    let ds = check_project_sources(&files);
    assert!(ds.is_empty(), "{ds:#?}");
}

#[test]
fn a_shadowing_runtime_binding_cannot_select_an_import() {
    for body in [
        r#"function read(path: String) { return import(path) }"#,
        r#"for (let path = "./dep"; false; ) { import(path) }"#,
        r#"for (const path of ["./dep"]) { import(path) }"#,
        r#"try {} catch (path) { import(path) }"#,
    ] {
        let files = sources(&format!("const path = \"./paths\"\n{body}"));
        let graph = build_module_graph(&files);
        assert!(
            graph
                .module("main.tsp")
                .unwrap()
                .dynamic_dependencies
                .is_empty(),
            "{body}"
        );
        assert!(
            graph
                .diagnostics()
                .iter()
                .any(|d| d.diagnostic.code.as_deref() == Some("unsupported-dynamic-import-path")),
            "{body}"
        );
    }
}

#[test]
fn writing_through_an_exported_object_does_not_replace_the_export() {
    let mut files = sources(
        r#"
import * as M from "./dep"
const exported = "box"
const alias = M
const m = await import("./dep")
M[exported]["n"] = 3
alias[exported].n++
m[exported].n = 4
function local(M: Box) { M.n++ }
import { Box } from "./dep"
"#,
    );
    files[1] = ProjectSource::new(
        "dep.tsp",
        "export class Box { n: Number = 0 }\nexport const box = new Box()",
    );
    let ds = check_project_sources(&files);
    assert!(ds.is_empty(), "{ds:#?}");
}

#[test]
fn constant_specifiers_still_check_names_and_compile_time_parameter_types() {
    for (expr, expected) in [
        (r#"true ? "./dep" : unknownPath"#, "unknownPath"),
        (r#"select(3)"#, "argument"),
    ] {
        let files = sources(&format!(
            r#"
import {{ Evaluation, EvaluationTarget }} from "std"
@Evaluation(EvaluationTarget.CompileTime)
function select(ignored: String): String {{ return "./dep" }}
const m = await import({expr})
"#
        ));
        let ds = check_project_sources(&files);
        assert!(
            ds.iter().any(|d| d.diagnostic.message.contains(expected)),
            "{expr}: {ds:#?}"
        );
    }
}

#[test]
fn named_namespace_reexport_keeps_its_identity_through_an_alias() {
    let mut files = sources(
        r#"
import { child } from "./root"
const key = "n"
const alias = child
const ok: Number = alias[key]
const bad: String = alias[key]
alias[key]++
"#,
    );
    files.push(ProjectSource::new(
        "root.tsp",
        r#"export * as child from "./dep""#,
    ));
    let ds = check_project_sources(&files);
    let codes = ds
        .iter()
        .map(|d| d.diagnostic.code.as_deref())
        .collect::<Vec<_>>();
    assert!(
        codes.contains(&Some("initializer-type-mismatch")),
        "{ds:#?}"
    );
    assert!(codes.contains(&Some("readonly-assignment")), "{ds:#?}");
}
