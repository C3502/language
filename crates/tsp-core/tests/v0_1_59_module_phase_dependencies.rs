use tsp::{
    ast::StatementKind, check_project_sources, expand_with_modules, project::ProjectSource,
    MacroModule,
};

const EXT: &str = r#"
export class Token {}
function init(): Number { return 7 }
let initial = init()
declare global { interface Number { count(): Number { return initial } } }
"#;

#[test]
fn captured_module_state_requires_a_runtime_path() {
    for (imports, allowed) in [
        (r#"import type { Token } from "./ext""#, false),
        (r#"import { type Token } from "./ext""#, false),
        (r#"import { Token } from "./ext""#, true),
        (
            r#"import type { Token } from "./ext"
import "./linked""#,
            true,
        ),
        (r#"import type { Token } from "./linked""#, false),
    ] {
        let main = format!("{imports}\nconst count = (1).count()");
        let diagnostics = check_project_sources(&[
            ProjectSource::new("main.tsp", &main),
            ProjectSource::new("ext.tsp", EXT),
            ProjectSource::new("linked.tsp", r#"export { Token } from "./ext""#),
        ]);
        if allowed {
            assert!(diagnostics.is_empty(), "{imports}: {diagnostics:#?}");
        } else {
            assert_eq!(diagnostics.len(), 1, "{imports}: {diagnostics:#?}");
            let error = &diagnostics[0];
            assert_eq!(error.path.to_str(), Some("main.tsp"));
            assert_eq!(
                error.diagnostic.code.as_deref(),
                Some("global-extension-runtime-import")
            );
            assert!(
                error.diagnostic.message.contains("Number.count")
                    && error.diagnostic.message.contains("initial")
            );
            assert!(["\"./ext\"", "\"./linked\""]
                .contains(&&main[error.diagnostic.span.start..error.diagnostic.span.end]));
        }
    }
}

#[test]
fn extension_helpers_respect_lexical_and_imported_bindings() {
    let main = r#"import type { Token } from "./ext"
const n = (1).count()"#;
    for (body, extra_import, allowed) in [
        ("return api.read()", "", false),
        ("return api.read()", r#"import "./state""#, true),
        ("const state = 1; return state", "", true),
        ("return pure()", "", true),
        ("return captured", "", false),
    ] {
        let ext = format!(
            r#"import * as api from "./state"
export class Token {{}}
let state = 1
const base = 3
const folded = base * 2 + 1
const table = [1]
table[0] = 2
const captured = table[0]
function pure(): Number {{ return folded }}
declare global {{ interface Number {{ count(): Number {{ {body} }} }} }}"#
        );
        let diagnostics = check_project_sources(&[
            ProjectSource::new("main.tsp", format!("{main}\n{extra_import}")),
            ProjectSource::new("ext.tsp", ext),
            ProjectSource::new(
                "state.tsp",
                "let n = 1\nexport function read(): Number { return n }",
            ),
        ]);
        if allowed {
            assert!(diagnostics.is_empty(), "{body}: {diagnostics:#?}");
        } else {
            assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
            assert_eq!(
                diagnostics[0].diagnostic.code.as_deref(),
                Some("global-extension-runtime-import")
            );
            let owner = if body == "return captured" {
                "ext.tsp"
            } else {
                "state.tsp"
            };
            assert!(diagnostics[0].diagnostic.message.contains(owner));
        }
    }
}

#[test]
fn runtime_edges_between_macro_providers_do_not_schedule_expansion() {
    let main = r#"import { Keep } from "./mac"
@Keep class C {}"#;
    let mac = r#"import type { ClassDeclaration } from "std/ast"
import { read } from "./lib"
export function value(): Number { return 1 }
export macro Unused(n: ClassDeclaration): ClassDeclaration { read(); return n }
export macro Keep(n: ClassDeclaration): ClassDeclaration { return n }"#;
    for lib in [
        "export function read(): Number { return 1 }",
        r#"import { value } from "./mac"
export function read(): Number { return value() }"#,
        r#"import * as M from "./mac"
import type { ClassDeclaration } from "std/ast"
export function read(): Number { return M.value() }
export macro Other(n: ClassDeclaration): ClassDeclaration { return n }
@M.Keep class D {}"#,
    ] {
        let sources = [
            ProjectSource::new("main.tsp", main),
            ProjectSource::new("mac.tsp", mac),
            ProjectSource::new("lib.tsp", lib),
        ];
        assert_eq!(check_project_sources(&sources), []);
        let tree = expand_with_modules(
            main,
            &[
                MacroModule::new("./lib", lib),
                MacroModule::new("./mac", mac),
            ],
        )
        .unwrap();
        assert!(tree.statements.iter().any(|stmt| matches!(&stmt.kind, StatementKind::Class(c) if c.name.name == "C" && c.annotations.is_empty())));
    }
}

#[test]
fn an_import_rewrite_cannot_wait_on_its_own_target_binding() {
    let mac = r#"import type { ImportDeclaration } from "std/ast"
import { compute } from "./barrel"
export macro Route(node: ImportDeclaration): ImportDeclaration { compute(); return node }"#;
    let consumer = r#"import * as Mac from "./mac"
@Mac.Route import { leaf } from "./leaf"
export function read(): Number { return leaf() }"#;
    let files = [
        ProjectSource::new("consumer.tsp", consumer),
        ProjectSource::new("mac.tsp", mac),
        ProjectSource::new(
            "barrel.tsp",
            r#"export { read as compute } from "./consumer""#,
        ),
        ProjectSource::new("leaf.tsp", "export function leaf(): Number { return 1 }"),
    ];
    let graph = tsp::project::build_module_graph(&files);
    let cycles = graph
        .diagnostics()
        .iter()
        .filter(|d| d.diagnostic.code.as_deref() == Some("macro-import-cycle"))
        .collect::<Vec<_>>();
    assert_eq!(cycles.len(), 1, "{:#?}", graph.diagnostics());
    assert_eq!(cycles[0].path.to_str(), Some("consumer.tsp"));
    let span = cycles[0].diagnostic.span;
    assert_eq!(&consumer[span.start..span.end], "@Mac.Route");
    let errors = check_project_sources(&files);
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0].diagnostic, cycles[0].diagnostic);
}
