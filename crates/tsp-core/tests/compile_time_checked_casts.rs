use tsp::project::ProjectSource;
use tsp::{check_project_sources, CheckPhase};

#[derive(Clone, Copy)]
enum Entry {
    Macro,
    Evaluation,
}

fn check_cast(
    entry: Entry,
    types: &str,
    body: &str,
    extra: &[(&str, &str)],
    expected: Option<(&str, &str)>,
) {
    let main = match entry {
        Entry::Macro => format!(
            r#"
import type {{ ClassDeclaration }} from "std/ast"
import {{ createClassDeclaration }} from "std/ast"
{types}
macro Probe(c: ClassDeclaration): ClassDeclaration {{
    {body}
    if (ok) {{ return ClassDeclaration.create("Verified", []) }}
    return c
}}
@Probe class Original {{}}
const verified = new Verified()
"#
        ),
        Entry::Evaluation => format!(
            r#"
import {{ Evaluation, EvaluationTarget }} from "std"
{types}
@Evaluation(EvaluationTarget.CompileTime)
function probe(): Boolean {{ {body}
    return ok
}}
annotation Expected {{ constructor(value: true) {{}} }}
@Expected(probe()) class Original {{}}
"#
        ),
    };
    let mut sources = vec![ProjectSource::new("main.tsp", &main)];
    sources.extend(
        extra
            .iter()
            .map(|(path, src)| ProjectSource::new(*path, *src)),
    );
    let errors = check_project_sources(&sources);
    match expected {
        None => assert!(errors.is_empty(), "{main}\n{errors:#?}"),
        Some((span, message)) => {
            assert_eq!(errors.len(), 1, "{main}\n{errors:#?}");
            let error = &errors[0];
            let (phase, code) = match entry {
                Entry::Macro => (CheckPhase::Expand, "macro-execution"),
                Entry::Evaluation => (CheckPhase::Validate, "compile-time-evaluation"),
            };
            assert_eq!(error.phase, phase, "{errors:#?}");
            assert_eq!(error.diagnostic.code.as_deref(), Some(code));
            assert!(error.diagnostic.message.contains(message), "{errors:#?}");
            let range = error.diagnostic.span;
            assert_eq!(&main[range.start..range.end], span);
        }
    }
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn reexported_aliases_use_definition_bindings_and_use_site_arguments() {
    let files = [
        (
            "library.tsp",
            r#"
import { type Optional } from "std/types"
type Private = String
export type Either<A, B> = A | B
export type Choice<T = Int> = Either<Private, Optional<T>>
export type Pair<T> = [Private, T | Boolean]
"#,
        ),
        (
            "barrel.tsp",
            r#"export type { Choice as Maybe, Pair as Record } from "./library""#,
        ),
        ("bridge.tsp", r#"export * from "./barrel""#),
    ];
    let types = r#"import type * as API from "./bridge"
import type { Maybe as Alternative } from "./bridge"
type Private = Boolean
type Local = Int
"#;
    for entry in [Entry::Macro, Entry::Evaluation] {
        check_cast(
            entry,
            types,
            r#"
const pair = ["v", 7]
const alias = pair as API.Record<Local>
const text = 'ok' as Alternative
const absent = undefined as API.Maybe
const n = 7 as API.Maybe
const ok = pair === alias && text === 'ok' && absent === undefined && n === 7"#,
            &files,
            None,
        );
        check_cast(
            entry,
            types,
            "const invalid = true as Alternative\nconst ok = true",
            &files,
            Some(("true as Alternative", "failed")),
        );
    }
}

#[test]
fn unexpanded_macro_checks_reexported_alias_defaults_and_overrides() {
    let main = r#"
import type { ClassDeclaration } from "std/ast"
import type * as API from "./bridge"
import type { Maybe as Alternative } from "./bridge"
type Hidden = Boolean
macro Unused(c: ClassDeclaration): ClassDeclaration {
    const named = "ok" as Alternative
    const qualified = "ok" as API.Maybe
    const explicit = true as API.Maybe<Hidden>
    const wrongNamed = false as Alternative
    const wrongQualified = true as API.Maybe
    const wrongExplicit = "wrong" as API.Maybe<Hidden>
    return c
}
"#;
    let errors = check_project_sources(&[
        ProjectSource::new("main.tsp", main),
        ProjectSource::new(
            "bridge.tsp",
            r#"export type { Choice as Maybe } from "./library""#,
        ),
        ProjectSource::new(
            "library.tsp",
            "type Hidden = String\nexport type Choice<T = Hidden, U = T> = U",
        ),
    ]);
    let operands = errors
        .iter()
        .map(|error| {
            assert_eq!(error.phase, CheckPhase::Resolve, "{errors:#?}");
            assert_eq!(
                error.diagnostic.code.as_deref(),
                Some("impossible-cast"),
                "{errors:#?}"
            );
            let span = error.diagnostic.span;
            &main[span.start..span.end]
        })
        .collect::<Vec<_>>();
    assert_eq!(operands, ["false", "true", r#""wrong""#], "{errors:#?}");
}

#[test]
fn runtime_cast_after_macro_still_requires_a_runtime_descriptor() {
    let main = r#"
import type { ClassDeclaration } from "std/ast"
import type { Scalar } from "./barrel"
macro Probe(c: ClassDeclaration): ClassDeclaration {
    const value = 1 as Scalar
    return c
}
@Probe class Original {}
function narrow(raw: unknown): Scalar { return raw as Scalar }
"#;
    let errors = check_project_sources(&[
        ProjectSource::new("main.tsp", main),
        ProjectSource::new(
            "barrel.tsp",
            r#"export type { N as Scalar } from "./types""#,
        ),
        ProjectSource::new("types.tsp", "export type N = Int"),
    ]);
    assert_eq!(errors.len(), 1, "{errors:#?}");
    let error = &errors[0];
    assert_eq!(error.phase, CheckPhase::Resolve);
    assert_eq!(
        error.diagnostic.code.as_deref(),
        Some("runtime-check-unavailable")
    );
    let start = main.rfind("Scalar").unwrap();
    assert_eq!(
        error.diagnostic.span.start..error.diagnostic.span.end,
        start..start + "Scalar".len()
    );
}

#[test]
fn impossible_cast_in_an_unexpanded_macro_is_a_static_error() {
    let main = r#"
import type { ClassDeclaration } from "std/ast"
macro Unused(c: ClassDeclaration): ClassDeclaration {
    const value = 1 as String
    return c
}
"#;
    let errors = check_project_sources(&[ProjectSource::new("main.tsp", main)]);
    assert_eq!(errors.len(), 1, "{errors:#?}");
    assert_eq!(errors[0].phase, CheckPhase::Resolve);
    assert_eq!(
        errors[0].diagnostic.code.as_deref(),
        Some("impossible-cast")
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn arrays_and_tuples_check_shape_elements_and_keep_identity() {
    let types = r#"import type { ReadonlyArray as List } from "std/collections"
type N = Int
type Row = readonly [first: N, tail?: String]
type Rows = List<Row>
type Variadic = [head: Int, ...rest: String[]]"#;
    for entry in [Entry::Macro, Entry::Evaluation] {
        check_cast(
            entry,
            types,
            r#"const rows = [[1], [2, "a"]]
const result = rows as Rows
const tail = [1, "a", "b"]
const ok = result === rows && (tail as Variadic) === tail"#,
            &[],
            None,
        );
        for expr in [
            r#"[[1], ["bad"]] as Rows"#,
            "[] as Row",
            "[1, true] as Row",
            r#"[1, "ok", 3] as Row"#,
            "[1, 2] as Variadic",
            "1 as N[]",
        ] {
            check_cast(
                entry,
                types,
                &format!("const invalid = {expr}\nconst ok = true"),
                &[],
                Some((expr, "failed")),
            );
        }
    }
}

#[test]
fn uncheckable_targets_are_rejected_even_for_empty_arrays_or_matching_union_arms() {
    let types = r#"
class Hidden {}
type Opaque = Hidden
type Ambiguous = Int | Opaque
type Fn = (value: Int) => Boolean"#;
    for entry in [Entry::Macro, Entry::Evaluation] {
        for expr in ["[] as Opaque[]", "1 as Ambiguous", "1 as Fn"] {
            check_cast(
                entry,
                types,
                &format!("const invalid = {expr}\nconst ok = true"),
                &[],
                Some((expr, "cannot verify")),
            );
        }
    }
}
