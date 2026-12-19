use tsp::{check, CheckPhase};

fn assert_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

fn assert_code(source: &str, expected: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some(expected)
        }),
        "expected diagnostic code `{expected}` for:\n{source}\ngot {diagnostics:?}"
    );
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn constructor_declaration_matches_the_compiler_contract() {
    use tsp::stdlib::{export, type_contract, StdExportKind, StdMemberKind};

    let export = export("std", "Constructor").unwrap();
    assert_eq!(export.kind, StdExportKind::Type);
    assert_eq!(export.type_arguments, Some((1, 2)));
    let contract = type_contract(export.name).unwrap();
    assert_eq!(contract.type_parameters, &["T", "P extends unknown[] = []"]);
    let [signature] = contract.members else {
        panic!("expected a single construct signature");
    };
    assert_eq!(signature.kind, StdMemberKind::Constructor);
    assert_eq!(signature.parameters, &["...args: P"]);
    assert_eq!(signature.return_type, Some("T"));
    assert_eq!(signature.signature, "new (...args: P): T");

    let header = format!(
        "export interface {}<{}> {{",
        export.name,
        contract.type_parameters.join(", ")
    );
    let (_, body) = tsp::stdlib_sources::STD_INDEX.split_once(&header).unwrap();
    let (body, _) = body.split_once('}').unwrap();
    assert!(body.lines().any(|line| line.trim() == signature.signature));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn constructor_describes_a_constructible_value_returning_the_instance() {
    assert_ok(
        r#"
import type { Constructor, ConstructorParameters, InstanceType } from "std/types"

class Model {
  constructor(public name: String) {}
}

const ctor: Constructor<Model, [String]> = Model
const model: Model = new ctor("spec")
const arguments: ConstructorParameters<Constructor<Model, [String]>> = ["spec"]
const instance: InstanceType<Constructor<Model, [String]>> = new Model("spec")
"#,
    );

    assert_code(
        r#"
import type { Constructor } from "std/types"
class Model {}
class Other {}
const ctor: Constructor<Model> = Other
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn constructor_rejects_incompatible_parameter_and_return_types() {
    assert_code(
        r#"
import type { Constructor } from "std/types"
class Model {
  constructor(value: String) {}
}
const ctor: Constructor<Model, [Int]> = Model
"#,
        "initializer-type-mismatch",
    );

    assert_code(
        r#"
import type { Constructor } from "std/types"
class Model {
  constructor(value: String) {}
}
const ctor: Constructor<Model> = Model
"#,
        "initializer-type-mismatch",
    );
}

#[test]
fn constructor_requires_a_publicly_constructible_class() {
    for class_declaration in [
        "abstract class Model { constructor() {} }",
        "class Model { private constructor() {} }",
        "class Model { protected constructor() {} }",
    ] {
        assert_code(
            &format!(
                r#"
import type {{ Constructor }} from "std"
{class_declaration}
const ctor: Constructor<Model> = Model
"#,
            ),
            "initializer-type-mismatch",
        );
    }
}
