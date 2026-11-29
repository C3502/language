use tsp::project::{check_modules, ProjectSource};

fn diagnostic_codes(sources: &[ProjectSource]) -> Vec<String> {
    check_modules(sources)
        .into_iter()
        .map(|diagnostic| {
            diagnostic
                .diagnostic
                .code
                .unwrap_or_else(|| "<none>".to_owned())
        })
        .collect()
}

#[test]
fn local_reexport_of_type_only_import_stays_type_only() {
    let diagnostics = check_modules(&[
        ProjectSource::new("types.tsp", "export interface Contract {}"),
        ProjectSource::new(
            "bridge.tsp",
            r#"
import type { Contract } from "./types"
export { Contract }
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { Contract } from "./bridge"
const value: Contract = 1
"#,
        ),
    ]);

    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.path == std::path::Path::new("main.tsp")
                && diagnostic.diagnostic.code.as_deref() == Some("module-export-kind")
        }),
        "expected a value import of a type-only re-export to be rejected, got {diagnostics:#?}"
    );
}

#[test]
fn local_reexport_of_type_only_std_import_stays_type_only() {
    let diagnostics = check_modules(&[
        ProjectSource::new(
            "bridge.tsp",
            r#"
import type { Number as Numeric } from "std"
export { Numeric }
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { Numeric } from "./bridge"
const value: Numeric = 1
"#,
        ),
    ]);

    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.path == std::path::Path::new("main.tsp")
                && diagnostic.diagnostic.code.as_deref() == Some("module-export-kind")
        }),
        "expected a type-only std re-export to stay type-only, got {diagnostics:#?}"
    );
}

#[test]
fn local_reexports_preserve_the_original_star_export_identity() {
    let codes = diagnostic_codes(&[
        ProjectSource::new("a.tsp", "export const value = 1"),
        ProjectSource::new(
            "b.tsp",
            r#"
import { value } from "./a"
export { value }
"#,
        ),
        ProjectSource::new(
            "c.tsp",
            r#"
import { value } from "./a"
export { value }
"#,
        ),
        ProjectSource::new(
            "d.tsp",
            r#"
export * from "./b"
export * from "./c"
"#,
        ),
        ProjectSource::new("main.tsp", "import { value } from \"./d\""),
    ]);

    assert!(
        !codes.iter().any(|code| code == "ambiguous-export"),
        "the same original binding must not become ambiguous through bridges: {codes:?}"
    );
}

#[test]
fn namespace_re_exports_preserve_the_canonical_namespace_origin() {
    let codes = diagnostic_codes(&[
        ProjectSource::new("a.tsp", "export const value = 1"),
        ProjectSource::new(
            "b.tsp",
            r#"
import * as Namespace from "./a"
export { Namespace }
"#,
        ),
        ProjectSource::new(
            "c.tsp",
            r#"
import * as Namespace from "./a"
export { Namespace }
"#,
        ),
        ProjectSource::new(
            "d.tsp",
            r#"
export * from "./b"
export * from "./c"
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { Namespace } from "./d"
const value: Number = Namespace.value
"#,
        ),
    ]);

    assert!(
        !codes.iter().any(|code| code == "ambiguous-export"),
        "the same namespace object must not become ambiguous through bridges: {codes:?}"
    );
}

#[test]
fn type_only_namespace_re_exports_preserve_kind_and_identity() {
    let codes = diagnostic_codes(&[
        ProjectSource::new("types.tsp", "export interface Contract {}"),
        ProjectSource::new(
            "b.tsp",
            r#"
import type * as Types from "./types"
export { Types }
"#,
        ),
        ProjectSource::new(
            "c.tsp",
            r#"
import type * as Types from "./types"
export { Types }
"#,
        ),
        ProjectSource::new(
            "d.tsp",
            r#"
export * from "./b"
export * from "./c"
"#,
        ),
        ProjectSource::new("main.tsp", "import { Types } from \"./d\""),
    ]);

    assert!(
        !codes.iter().any(|code| code == "ambiguous-export"),
        "type-only namespace origins must remain identical: {codes:?}"
    );
    assert_eq!(
        codes
            .iter()
            .filter(|code| code.as_str() == "module-export-kind")
            .count(),
        1,
        "a value import of a type-only namespace must be rejected once: {codes:?}"
    );
}

#[test]
fn repeated_local_re_exports_share_the_source_binding_identity() {
    let codes = diagnostic_codes(&[
        ProjectSource::new(
            "a.tsp",
            r#"
const value = 1
export { value as result }
export { value as result }
"#,
        ),
        ProjectSource::new("main.tsp", "import { result } from \"./a\""),
    ]);

    assert!(
        !codes.iter().any(|code| code == "ambiguous-export"),
        "re-exports of the same local binding must stay one identity: {codes:?}"
    );
}

#[test]
fn std_re_exports_share_the_original_std_binding_identity() {
    let codes = diagnostic_codes(&[
        ProjectSource::new(
            "b.tsp",
            r#"
import type { Number as Numeric } from "std"
export { Numeric }
"#,
        ),
        ProjectSource::new(
            "c.tsp",
            r#"
import type { Number as Numeric } from "std"
export { Numeric }
"#,
        ),
        ProjectSource::new(
            "d.tsp",
            r#"
export * from "./b"
export * from "./c"
"#,
        ),
        ProjectSource::new("main.tsp", "import type { Numeric } from \"./d\""),
    ]);

    assert!(
        !codes.iter().any(|code| code == "ambiguous-export"),
        "the same std binding must not become ambiguous through bridges: {codes:?}"
    );
}
