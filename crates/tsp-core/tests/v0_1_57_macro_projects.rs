use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use tsp::ast::*;
use tsp::{
    check_project, check_source_file, check_with_modules, expand, expand_path, expand_project,
    expand_with_modules, parse, MacroModule,
};

static NEXT_PROJECT: AtomicUsize = AtomicUsize::new(0);

struct TempProject {
    root: PathBuf,
}

impl TempProject {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "tsp macro project {} {}",
            std::process::id(),
            NEXT_PROJECT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("create temporary project");
        Self { root }
    }

    fn write(&self, relative: &str, source: &str) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create temporary project directory");
        }
        fs::write(path, source).expect("write temporary project file");
    }

    fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }
}

impl Drop for TempProject {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn class_names(source_file: &SourceFile) -> Vec<String> {
    source_file
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.clone()),
            _ => None,
        })
        .collect()
}

fn class<'a>(source_file: &'a SourceFile, name: &str) -> &'a ClassDeclaration {
    source_file
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == name => Some(class),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected class `{name}`"))
}

fn diagnostic_messages(diagnostics: &[tsp::Diagnostic]) -> String {
    diagnostics
        .iter()
        .map(|diagnostic| {
            format!(
                "{}: {}",
                diagnostic.code.as_deref().unwrap_or("<none>"),
                diagnostic.message
            )
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn tsp_string_literal(value: &str) -> String {
    let mut literal = String::from("\"");
    for character in value.chars() {
        match character {
            '\\' => literal.push_str("\\\\"),
            '"' => literal.push_str("\\\""),
            '\n' => literal.push_str("\\n"),
            '\r' => literal.push_str("\\r"),
            '\t' => literal.push_str("\\t"),
            other => literal.push(other),
        }
    }
    literal.push('"');
    literal
}

fn macro_invocation_span(source: &str, name: &str) -> tsp::Span {
    let marker = format!("@{name}");
    let start = source.find(&marker).expect("macro invocation marker");
    let mut depth = 0usize;
    let mut end = start + marker.len();
    for (offset, character) in source[start..].char_indices() {
        match character {
            '(' => depth += 1,
            ')' if depth > 0 => {
                depth -= 1;
                if depth == 0 {
                    end = start + offset + 1;
                    break;
                }
            }
            _ => {}
        }
    }
    tsp::Span::new(start, end)
}

#[test]
fn project_imports_resolve_transitively_with_alias_and_namespace() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import { Rename as Renamed } from "./macros/rename"
import * as Tools from "./macros/tools"

@Renamed
class Original {}

@Tools.Mark
class Plain {}
"#,
    );
    project.write(
        "macros/rename.tsp",
        r#"
import type { ClassDeclaration as Decl } from "std/ast"
import { createClassDeclaration, createIdentifier } from "std/ast"
import { makeName } from "../shared/ident"

export macro Rename(target: Decl): Decl {
  const name = createIdentifier(makeName("RenamedResult"))
  return createClassDeclaration(name, target.members)
}
"#,
    );
    project.write(
        "macros/tools.tsp",
        r#"
import type * as Ast from "std/ast"
import { createIdentifier } from "std/ast"

export macro Mark(target: Ast.ClassDeclaration): Ast.ClassDeclaration {
  const name = createIdentifier("MarkedResult")
  const declaration: Ast.ClassDeclaration = quote {
    class ${name} {}
  }
  return declaration
}
"#,
    );
    project.write(
        "shared/ident.tsp",
        r#"
export function makeName(value: String): String {
  return value
}
"#,
    );

    let expanded = expand_project(&project.root, "main.tsp").unwrap_or_else(|diagnostics| {
        panic!(
            "expected project expansion to succeed, got {}",
            diagnostic_messages(&diagnostics)
        )
    });
    let names = class_names(&expanded);
    assert!(names.contains(&"RenamedResult".to_owned()), "{names:?}");
    assert!(names.contains(&"MarkedResult".to_owned()), "{names:?}");
    assert!(!names.contains(&"Original".to_owned()));
    assert!(!names.contains(&"Plain".to_owned()));

    let checked = check_project(&project.root, "main.tsp");
    assert!(
        checked.is_empty(),
        "expected the expanded project to check, got {:?}",
        checked.diagnostics
    );
}

#[test]
fn macro_evaluator_resolves_canonical_prelude_through_imports_and_reexports() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import { Convert } from "./macros"
import { CanonicalNumber, String as CanonicalString, Builtins } from "./barrel"
import { BigInt as DirectBigInt } from "std"

@Convert(
  CanonicalNumber("42"),
  CanonicalString(43),
  Builtins.Boolean(0),
  DirectBigInt("44"),
)
class Original {}
"#,
    );
    project.write(
        "macros.tsp",
        r#"
import type { ClassDeclaration } from "std/ast"
import { createClassDeclaration, createIdentifier } from "std/ast"
import { Symbol as CanonicalSymbol, Object as CanonicalObject } from "std"

export macro Convert(
  target: ClassDeclaration,
  first: Number,
  second: String,
  third: Boolean,
  fourth: BigInt,
): ClassDeclaration {
  const symbol = CanonicalSymbol
  const object = CanonicalObject
  const name = createIdentifier(
    "Converted" + String(first) + second + String(third) + String(fourth) + String(Number("5")),
  )
  return createClassDeclaration(name, target.members)
}
"#,
    );
    project.write(
        "barrel.tsp",
        r#"
export { Number as CanonicalNumber } from "std"
export * from "std"
export * as Builtins from "std"
"#,
    );

    let expanded = expand_project(&project.root, "main.tsp").unwrap_or_else(|diagnostics| {
        panic!(
            "expected canonical prelude expansion to succeed, got {}",
            diagnostic_messages(&diagnostics)
        )
    });
    assert_eq!(class_names(&expanded), vec!["Converted4243false445"]);
}

#[test]
fn macro_evaluator_prefers_a_user_function_named_like_a_prelude_class() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import { Convert } from "./macros"

@Convert
class Original {}
"#,
    );
    project.write(
        "macros.tsp",
        r#"
import type { ClassDeclaration } from "std/ast"
import { createClassDeclaration, createIdentifier } from "std/ast"

function Number(value: String): Number {
  return value == "42" ? 7 : 0
}

export macro Convert(target: ClassDeclaration): ClassDeclaration {
  const name = createIdentifier("Local" + String(Number("42")))
  return createClassDeclaration(name, target.members)
}
"#,
    );

    let expanded = expand_project(&project.root, "main.tsp").unwrap_or_else(|diagnostics| {
        panic!(
            "expected the user function to take precedence, got {}",
            diagnostic_messages(&diagnostics)
        )
    });
    assert_eq!(class_names(&expanded), vec!["Local7"]);
}

#[test]
fn macro_evaluator_rejects_a_prelude_name_shadowed_by_a_user_value() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import { Convert } from "./macros"

@Convert
class Original {}
"#,
    );
    project.write(
        "macros.tsp",
        r#"
import type { ClassDeclaration } from "std/ast"

const Number = 0

export macro Convert(target: ClassDeclaration): ClassDeclaration {
  const converted = Number("42")
  return target
}
"#,
    );

    let diagnostics =
        expand_project(&project.root, "main.tsp").expect_err("shadowed prelude must not convert");
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("macro-execution")
                && diagnostic.message.contains("macro calls must target")
        }),
        "{}",
        diagnostic_messages(&diagnostics)
    );
}

#[test]
fn macro_evaluator_does_not_treat_other_std_values_as_prelude_conversions() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import { Convert } from "./macros"

@Convert
class Original {}
"#,
    );
    project.write(
        "macros.tsp",
        r#"
import type { ClassDeclaration } from "std/ast"
import { Error as Number } from "std"

export macro Convert(target: ClassDeclaration): ClassDeclaration {
  const converted = Number("42")
  return target
}
"#,
    );

    let diagnostics = expand_project(&project.root, "main.tsp")
        .expect_err("std identity must not follow spelling");
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("macro-execution")
                && diagnostic.message.contains("macro calls must target")
        }),
        "{}",
        diagnostic_messages(&diagnostics)
    );
}

#[test]
fn type_only_macro_imports_do_not_bind_a_value() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import type { Rename } from "./macros"

@Rename
class Original {}
"#,
    );
    project.write(
        "macros.tsp",
        r#"
import type { ClassDeclaration } from "std/ast"

export macro Rename(target: ClassDeclaration): ClassDeclaration {
  return target
}
"#,
    );

    let expanded = expand_project(&project.root, "main.tsp").expect("parse and expand root");
    let original = class(&expanded, "Original");
    assert_eq!(original.annotations.len(), 1);
    assert_eq!(original.annotations[0].name.segments[0].name, "Rename");
}

#[test]
fn macro_ast_node_types_require_std_ast_identity() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import { Fake } from "./fake"

@Fake
class Original {}
"#,
    );
    project.write(
        "fake.tsp",
        r#"
interface ClassDeclaration {
  value: String
}

export macro Fake(target: ClassDeclaration): ClassDeclaration {
  return target
}
"#,
    );

    let diagnostics =
        expand_project(&project.root, "main.tsp").expect_err("local shadow type must be rejected");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("macro-target-mismatch")),
        "{}",
        diagnostic_messages(&diagnostics)
    );
}

#[test]
fn macro_import_cycles_report_one_stable_diagnostic() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import { FromA } from "./a"

@FromA
class Original {}
"#,
    );
    project.write(
        "a.tsp",
        r#"
import type { ClassDeclaration } from "std/ast"
import { fromB } from "./b"

export macro FromA(target: ClassDeclaration): ClassDeclaration {
  fromB("expand")
  return target
}
"#,
    );
    project.write(
        "b.tsp",
        r#"
import { FromA } from "./a"

@FromA
class RequiresExpansion {}

export function fromB(value: String): String {
  return value
}
"#,
    );

    for _ in 0..2 {
        let diagnostics = expand_project(&project.root, "main.tsp")
            .expect_err("expected a macro module import cycle");
        let cycles = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("macro-import-cycle"))
            .collect::<Vec<_>>();
        assert_eq!(cycles.len(), 1, "{}", diagnostic_messages(&diagnostics));
        assert!(cycles[0].message.contains(" -> "));
    }
}

#[test]
fn unresolved_runtime_imports_do_not_break_in_memory_macro_expansion() {
    let source = r#"
import { externalValue } from "./external"

const value = externalValue
"#;

    expand(source).expect("runtime imports are not macro loader diagnostics");
}

#[test]
fn macro_context_exposes_only_the_confirmed_public_methods() {
    let project = TempProject::new();
    let main = r#"
import { Inspect } from "./macros"

@Inspect(
  @Diagnostic("missing path"),
  @Diagnostic("missing text"),
  @Diagnostic("missing statements"),
  @Diagnostic("inspect"),
)
class Original {}
"#;
    project.write("main.tsp", main);
    project.write(
        "macros.tsp",
        r#"
import type { ClassDeclaration, Diagnostic } from "std/ast"
import { useMacroContext } from "std/ast"

export macro Inspect(
  target: ClassDeclaration,
  missingPath: Diagnostic,
  missingText: Diagnostic,
  missingStatements: Diagnostic,
  inspect: Diagnostic,
): ClassDeclaration {
  const context = useMacroContext()
  const source = context.getSourceFile()
  const checker = context.getTypeChecker()
  if (source.path.length == 0) {
    context.report(missingPath)
  }
  if (source.text.length == 0) {
    context.report(missingText)
  }
  if (source.statementCount < 1) {
    context.report(missingStatements)
  }
  context.report(inspect)
  return target
}
"#,
    );

    let diagnostics =
        expand_project(&project.root, "main.tsp").expect_err("report must stop expansion");
    assert_eq!(
        diagnostics.len(),
        1,
        "{}",
        diagnostic_messages(&diagnostics)
    );
    assert_eq!(diagnostics[0].code.as_deref(), Some("macro-reported"));
    assert_eq!(diagnostics[0].message, "inspect");
    assert_eq!(diagnostics[0].span, macro_invocation_span(main, "Inspect"));
}

#[test]
fn macro_context_rejects_non_contract_methods() {
    for method in [
        "getPhase",
        "getTargetPlatform",
        "reportDiagnostic",
        "getText",
    ] {
        let source = format!(
            r#"
import type {{ ClassDeclaration }} from "std/ast"
import {{ useMacroContext }} from "std/ast"

macro Reject(target: ClassDeclaration): ClassDeclaration {{
  useMacroContext().{method}()
  return target
}}

@Reject
class Original {{}}
"#
        );
        let diagnostics = expand(&source).expect_err("unknown macro context member must fail");
        assert!(
            diagnostics.iter().any(|diagnostic| {
                diagnostic
                    .message
                    .contains(&format!("unknown MacroContext method `{method}`"))
            }),
            "{}",
            diagnostic_messages(&diagnostics)
        );
    }
}

#[test]
fn macro_context_source_file_is_the_invocation_module() {
    let project = TempProject::new();
    project.write("main.tsp", "");
    let expected = fs::canonicalize(project.path("main.tsp"))
        .expect("canonical entry path")
        .to_string_lossy()
        .into_owned();
    project.write(
        "main.tsp",
        &format!(
            r#"
import {{ ReportPath }} from "./macros"

@ReportPath({}, @Diagnostic("source file mismatch"))
class Original {{}}
"#,
            tsp_string_literal(&expected)
        ),
    );
    project.write(
        "macros.tsp",
        r#"
import type { ClassDeclaration, Diagnostic } from "std/ast"
import { useMacroContext } from "std/ast"

export macro ReportPath(
  target: ClassDeclaration,
  expectedPath: String,
  mismatch: Diagnostic,
): ClassDeclaration {
  const context = useMacroContext()
  const source = context.getSourceFile()
  const checker = context.getTypeChecker()
  if (source.path != expectedPath) {
    context.report(mismatch)
  }
  if (checker.getSourceFile().path != expectedPath) {
    context.report(mismatch)
  }
  return target
}
"#,
    );

    let expanded = expand_project(&project.root, "main.tsp")
        .expect("macro context must expose the invocation source file");
    assert_eq!(class_names(&expanded), vec!["Original"]);
}

#[test]
fn macro_report_accepts_diagnostic_values_and_preserves_code_and_span() {
    let source = r#"
import type { ClassDeclaration, Diagnostic } from "std/ast"
import { useMacroContext } from "std/ast"

macro Report(target: ClassDeclaration, diagnostic: Diagnostic): ClassDeclaration {
  useMacroContext().report(diagnostic)
  return target
}

@Report(@Diagnostic("custom report", "custom-code"))
class Original {}
"#;

    let diagnostics = expand(source).expect_err("expected the reported diagnostic");
    assert_eq!(
        diagnostics.len(),
        1,
        "{}",
        diagnostic_messages(&diagnostics)
    );
    assert_eq!(diagnostics[0].code.as_deref(), Some("custom-code"));
    assert_eq!(diagnostics[0].message, "custom report");
    assert_eq!(diagnostics[0].span, macro_invocation_span(source, "Report"));
}

#[test]
fn macro_report_rejects_non_diagnostic_values() {
    for (argument, expected_type) in [("\"message\"", "String"), ("1", "Number")] {
        let source = format!(
            r#"
import type {{ ClassDeclaration }} from "std/ast"
import {{ useMacroContext }} from "std/ast"

macro Report(target: ClassDeclaration): ClassDeclaration {{
  useMacroContext().report({argument})
  return target
}}

@Report
class Original {{}}
"#
        );
        let diagnostics = expand(&source).expect_err("expected a macro type diagnostic");
        let diagnostic = diagnostics
            .iter()
            .find(|diagnostic| diagnostic.code.as_deref() == Some("macro-argument-type"))
            .unwrap_or_else(|| {
                panic!(
                    "expected `macro-argument-type`, got {}",
                    diagnostic_messages(&diagnostics)
                )
            });
        assert!(
            diagnostic.message.contains("expects a Diagnostic"),
            "{}",
            diagnostic.message
        );
        assert!(
            diagnostic.message.contains(expected_type),
            "{}",
            diagnostic.message
        );
        assert!(!diagnostic.message.contains("expects String"));
        assert_eq!(diagnostic.span, macro_invocation_span(&source, "Report"));
    }
}

#[test]
fn quote_hygiene_renames_generated_locals_consistently() {
    let source = r#"
import type { ClassDeclaration } from "std/ast"
import { createIdentifier } from "std/ast"

macro Hygienic(target: ClassDeclaration): ClassDeclaration {
  const name = createIdentifier("Generated")
  const declaration: ClassDeclaration = quote {
    class ${name} {
      method(value: Number): Number {
        const local = value
        return local
      }
    }
  }
  return declaration
}

@Hygienic
class Original {}
"#;

    let expanded = expand(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected hygienic expansion to succeed, got {}",
            diagnostic_messages(&diagnostics)
        )
    });
    let generated = class(&expanded, "Generated");
    let ClassMemberKind::Method(method) = &generated.members[0].kind else {
        panic!("expected generated method");
    };
    let parameter = method.parameters[0]
        .pattern
        .as_identifier()
        .expect("identifier parameter")
        .name
        .clone();
    assert_ne!(parameter, "value");

    let StatementKind::Variable(variable) = &method.body.statements[0].kind else {
        panic!("expected generated local");
    };
    let local = variable.declarations[0]
        .pattern
        .as_identifier()
        .expect("identifier local")
        .name
        .clone();
    assert_ne!(local, "local");
    let StatementKind::Return(return_statement) = &method.body.statements[1].kind else {
        panic!("expected generated return");
    };
    let ExpressionKind::Identifier(returned) = &return_statement
        .argument
        .as_ref()
        .expect("return argument")
        .kind
    else {
        panic!("expected identifier return");
    };
    assert_eq!(returned.name, local);
    assert_ne!(returned.name, "local");
}

#[test]
fn macros_on_one_declaration_run_in_source_order() {
    let source = r#"
import type { ClassDeclaration, Diagnostic } from "std/ast"
import { useMacroContext } from "std/ast"

macro First(target: ClassDeclaration, diagnostic: Diagnostic): ClassDeclaration {
  useMacroContext().report(diagnostic)
  return target
}

macro Second(target: ClassDeclaration, diagnostic: Diagnostic): ClassDeclaration {
  useMacroContext().report(diagnostic)
  return target
}

@First(@Diagnostic("first"))
@Second(@Diagnostic("second"))
class Original {}
"#;

    let diagnostics = expand(source).expect_err("expected ordered macro reports");
    let messages = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some("macro-reported"))
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>();
    assert_eq!(messages, vec!["first", "second"]);
}

#[test]
fn generated_macros_expand_before_ordinary_child_traversal() {
    let source = r#"
import type { ClassDeclaration } from "std/ast"
import { createIdentifier } from "std/ast"

macro Inner(target: ClassDeclaration): ClassDeclaration {
  const name = createIdentifier("NestedResult")
  const declaration: ClassDeclaration = quote {
    class ${name} {}
  }
  return declaration
}

macro Outer(target: ClassDeclaration): ClassDeclaration {
  const declaration: ClassDeclaration = quote {
    @Inner
    class Generated {}
  }
  return declaration
}

@Outer
class Original {}
"#;

    let expanded = expand(source).expect("expand generated macro");
    assert_eq!(class_names(&expanded), vec!["NestedResult"]);
}

#[test]
fn source_file_check_entry_expands_macros_before_resolving() {
    let source = r#"
import type { ClassDeclaration } from "std/ast"
import { createIdentifier } from "std/ast"

macro Rename(target: ClassDeclaration): ClassDeclaration {
  const name = createIdentifier("Checked")
  const declaration: ClassDeclaration = quote {
    class ${name} {}
  }
  return declaration
}

@Rename
class Original {}

function make(): Checked {
  return new Checked()
}
"#;

    let source_file = parse(source).expect("parse source");
    let result = check_source_file(&source_file);
    assert!(
        result.is_empty(),
        "expected source-file check to expand before resolving, got {:?}",
        result.diagnostics
    );
}

#[test]
fn explicit_module_check_entry_expands_before_resolving() {
    let source = r#"
import { Rename } from "./macros"

@Rename
class Original {}

function make(): Renamed {
  return new Renamed()
}
"#;
    let module = MacroModule::new(
        "./macros",
        r#"
import type { ClassDeclaration } from "std/ast"
import { createIdentifier } from "std/ast"

export macro Rename(target: ClassDeclaration): ClassDeclaration {
  const name = createIdentifier("Renamed")
  const declaration: ClassDeclaration = quote {
    class ${name} {}
  }
  return declaration
}
"#,
    );

    let result = check_with_modules(source, &[module]);
    assert!(
        result.is_empty(),
        "expected explicit modules to expand before resolving, got {:?}",
        result.diagnostics
    );
}

#[test]
fn explicit_modules_report_missing_relative_dependencies() {
    let source = r#"
import { Rename } from "./macros"

@Rename
class Original {}
"#;
    let module = MacroModule::new(
        "./macros",
        r#"
import { helper } from "./missing"
import type { ClassDeclaration } from "std/ast"

export macro Rename(target: ClassDeclaration): ClassDeclaration {
  return target
}
"#,
    );

    let diagnostics = expand_with_modules(source, &[module])
        .expect_err("missing explicit relative dependency must be reported");
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("macro-module-unresolved")),
        "{}",
        diagnostic_messages(&diagnostics)
    );
}

#[test]
fn project_root_with_spaces_resolves_relative_modules() {
    let project = TempProject::new();
    assert!(project.root.to_string_lossy().contains(' '));
    project.write(
        "main.tsp",
        r#"
import { Rename } from "./macros/rename"

@Rename
class Original {}
"#,
    );
    project.write(
        "macros/rename.tsp",
        r#"
import type { ClassDeclaration } from "std/ast"

export macro Rename(target: ClassDeclaration): ClassDeclaration {
  return target
}
"#,
    );

    let expanded = expand_project(&project.root, project.path("main.tsp"))
        .expect("absolute entry path with spaces");
    assert_eq!(class_names(&expanded), vec!["Original"]);
    let expanded_by_path = expand_path(project.path("main.tsp")).expect("entry path");
    assert_eq!(class_names(&expanded_by_path), vec!["Original"]);
}

#[test]
fn project_entry_must_exist() {
    let project = TempProject::new();
    let diagnostics =
        expand_project(&project.root, "missing.tsp").expect_err("missing entry must be reported");
    assert_eq!(diagnostics[0].code.as_deref(), Some("project-load"));
    assert!(diagnostics[0].message.contains("missing.tsp"));
}

#[test]
fn declaration_macro_signatures_require_an_implementation() {
    let source = r#"
import type { ClassDeclaration } from "std/ast"

declare macro Remove(target: ClassDeclaration): void

@Remove
class Kept {}
"#;
    let diagnostics =
        expand(source).expect_err("a declaration-only macro must not execute its placeholder body");

    assert_eq!(
        diagnostics.len(),
        1,
        "{}",
        diagnostic_messages(&diagnostics)
    );
    let diagnostic = &diagnostics[0];
    assert_eq!(
        diagnostic.code.as_deref(),
        Some("macro-implementation-missing")
    );
    assert_eq!(diagnostic.span, macro_invocation_span(source, "Remove"));
    assert!(diagnostic.message.contains("macro `Remove`"));
}

#[test]
fn macro_parameters_resolve_renamed_prelude_types_by_canonical_identity() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import { Rename } from "./macros"

@Rename(7, "Alias", "!", true)
class Original {}
"#,
    );
    project.write(
        "macros.tsp",
        r#"
import type { ClassDeclaration } from "std/ast"
import type { Number as Numeric, String as Number } from "std"
import type * as Prelude from "std"
import { createClassDeclaration, createIdentifier } from "std/ast"

namespace Other {
  export type Numeric = String
}

type Count = Numeric

export macro Rename(
  target: ClassDeclaration,
  count: Count,
  label: Number,
  other: Other.Numeric,
  enabled: Prelude.Boolean,
): ClassDeclaration {
  const name = createIdentifier(enabled ? label + other + String(count) : "Disabled")
  return createClassDeclaration(name)
}
"#,
    );

    let expanded = expand_project(&project.root, "main.tsp").unwrap_or_else(|diagnostics| {
        panic!(
            "expected renamed Prelude parameter types to resolve, got {}",
            diagnostic_messages(&diagnostics)
        )
    });
    assert_eq!(class_names(&expanded), vec!["Alias!7"]);

    project.write(
        "main.tsp",
        r#"
import { Rename } from "./macros"

@Rename(7, 8, "!", true)
class Original {}
"#,
    );
    let diagnostics =
        expand_project(&project.root, "main.tsp").expect_err("the aliased String requires text");
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("macro-argument-type")
                && diagnostic
                    .message
                    .contains("argument `label` expects String, got Number")
        }),
        "{}",
        diagnostic_messages(&diagnostics)
    );
}

#[test]
fn ordinary_module_cycles_and_type_only_macro_edges_allow_expansion() {
    let project = TempProject::new();
    project.write(
        "main.tsp",
        r#"
import { Keep } from "./mac"
import "./a"
@Keep class C {}
"#,
    );
    project.write(
        "a.tsp",
        r#"import { read } from "./b"
export const a = 1"#,
    );
    project.write(
        "b.tsp",
        r#"import { a } from "./a"
export function read(): Number { return a }"#,
    );
    project.write(
        "mac.tsp",
        r#"
import type { ClassDeclaration } from "std/ast"
import { type T } from "./types"
import { a } from "./a"
export macro Keep(node: ClassDeclaration): ClassDeclaration { return node }
"#,
    );
    project.write(
        "types.tsp",
        r#"import { Keep } from "./mac"
export interface T {}"#,
    );
    let expanded =
        expand_project(&project.root, "main.tsp").expect("expand through legal module cycles");
    assert_eq!(class_names(&expanded), ["C"]);
    let checked = check_project(&project.root, "main.tsp");
    assert!(checked.diagnostics.is_empty(), "{:#?}", checked.diagnostics);
}
