use tsp::ast::StatementKind;
use tsp::project::ProjectSource;
use tsp::{check, check_project_sources, expand};

#[test]
fn quoted_references_use_the_defining_module() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "macros.tsp",
            r#"
import type { ClassDeclaration } from "std/ast"
import { number as imported } from "./helpers"

type Result = Number
function helper(): Result { return 1 }

export macro Generate(target: ClassDeclaration): ClassDeclaration {
  return quote {
    class Generated {
      fromLocal(): Result { return helper() }
      fromImport(): Result { return imported() }
    }
  }
}
"#,
        ),
        ProjectSource::new(
            "helpers.tsp",
            "export function number(): Number { return 1 }",
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { Generate } from "./macros"
type Result = String
function helper(): String { return "caller" }
function imported(): String { return "caller" }
@Generate
export class Generated {}

const result: Number = new Generated().fromLocal()
"#,
        ),
        ProjectSource::new(
            "consumer.tsp",
            r#"
import { Generated } from "./main"
const result: Number = new Generated().fromLocal()
const wrong: String = new Generated().fromLocal()
"#,
        ),
    ]);

    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    assert!(diagnostics[0].path.ends_with("consumer.tsp"));
    assert_eq!(
        diagnostics[0].diagnostic.code.as_deref(),
        Some("initializer-type-mismatch"),
        "{diagnostics:#?}"
    );
}

#[test]
fn quote_names_from_a_macro_helper_use_the_helpers_module() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "helper.tsp",
            r#"
import type { ClassDeclaration } from "std/ast"
const value: Number = 1

export function generate(): ClassDeclaration {
  return quote { class Generated { read(): Number { return value } } }
}
"#,
        ),
        ProjectSource::new(
            "macros.tsp",
            r#"
import type { ClassDeclaration } from "std/ast"
import { generate } from "./helper"
const value: String = "macro"

export macro Generate(target: ClassDeclaration): ClassDeclaration {
  return generate()
}
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { Generate } from "./macros"
const value: String = "caller"
@Generate
class Original {}
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn a_quoted_macro_annotation_uses_the_defining_module() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "macros.tsp",
            r#"
import type { ClassDeclaration } from "std/ast"

macro Finish(target: ClassDeclaration): ClassDeclaration {
  return quote { class Finished { value: Number = 1 } }
}

export macro Generate(target: ClassDeclaration): ClassDeclaration {
  return quote { @Finish class Intermediate {} }
}
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import type { ClassDeclaration } from "std/ast"
import { Generate } from "./macros"

macro Finish(target: ClassDeclaration): ClassDeclaration {
  return quote { class Wrong {} }
}

@Generate
class Original {}

const result: Number = new Finished().value
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn quoted_annotations_and_constants_use_the_defining_module() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "macros.tsp",
            r#"
import type { ClassDeclaration } from "std/ast"
annotation Label { constructor(value: Number) {} }
const label: Number = 42

export macro Generate(target: ClassDeclaration): ClassDeclaration {
  return quote { @Label(label) class Generated {} }
}
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { Generate } from "./macros"
annotation Label { constructor(value: Boolean) {} }
const label: String = "caller"

@Generate
class Original {}
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn caller_only_value_and_type_names_do_not_satisfy_quoted_references() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "macros.tsp",
            r#"
import type { ClassDeclaration } from "std/ast"

export macro Generate(target: ClassDeclaration): ClassDeclaration {
  return quote {
    class Generated {
      value: CallerType = callerValue
    }
  }
}
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { Generate } from "./macros"
type CallerType = Number
const callerValue = 1
@Generate
class Original {}
"#,
        ),
    ]);

    for name in ["CallerType", "callerValue"] {
        assert!(
            diagnostics.iter().any(|entry| {
                entry.path.ends_with("main.tsp")
                    && entry.diagnostic.message.contains(name)
                    && entry.diagnostic.message.contains("cannot find")
            }),
            "{diagnostics:#?}"
        );
    }
}

#[test]
fn interpolation_explicitly_uses_the_callers_binding() {
    let diagnostics = check_project_sources(&[
        ProjectSource::new(
            "macros.tsp",
            r#"
import type { ClassDeclaration, Expression } from "std/ast"
import { createIdentifier } from "std/ast"

function read(): Number { return 1 }

export macro Generate(target: ClassDeclaration): ClassDeclaration {
  const name = createIdentifier("read")
  const expression: Expression = quote { read() }
  return quote {
    class Generated {
      original(): Number { return ${expression} }
      injected(): String { return ${name}() }
    }
  }
}
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { Generate } from "./macros"
function read(): String { return "caller" }
@Generate
class Original {}
"#,
        ),
    ]);

    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn same_module_quotes_ignore_local_shadows_and_keep_generated_names() {
    let source = r#"
import type { ClassDeclaration } from "std/ast"

const value: Number = 1
macro Generate(target: ClassDeclaration): ClassDeclaration {
  return quote {
    class Generated {
      read(): Number {
        function useValue(): Number { return value }
        return useValue()
      }
    }
  }
}

function caller(value: String): Number {
  @Generate
  class Original {}
  return new Generated().read()
}
"#;
    let result = check(source);
    assert!(result.diagnostics.is_empty(), "{:#?}", result.diagnostics);

    let source_file = expand(source).expect("quote should expand");
    let statement = source_file.statements.last().expect("caller declaration");
    let StatementKind::Function(function) = &statement.kind else {
        panic!("expected caller function");
    };
    assert!(matches!(
        &function.body.statements[0].kind,
        StatementKind::Class(class) if class.name.name == "Generated"
    ));
}

#[test]
fn a_macro_local_cannot_accidentally_reference_a_runtime_namesake() {
    let result = check(
        r#"
import type { ClassDeclaration } from "std/ast"

const value: Number = 1
macro Generate(target: ClassDeclaration): ClassDeclaration {
  const value = 2
  return quote { class Generated { read(): Number { return value } } }
}

@Generate
class Original {}
"#,
    );

    assert!(
        result.diagnostics.iter().any(|entry| entry
            .diagnostic
            .message
            .contains("cannot find name `value`")),
        "{:#?}",
        result.diagnostics
    );
}
