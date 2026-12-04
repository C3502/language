use tsp::ast::*;
use tsp::{expand, expand_with_modules, parse, CheckPhase, MacroModule};

fn class_name(statement: &Statement) -> Option<&str> {
    match &statement.kind {
        StatementKind::Class(class) => Some(&class.name.name),
        _ => None,
    }
}

fn function_name(statement: &Statement) -> Option<&str> {
    match &statement.kind {
        StatementKind::Function(function) => Some(&function.name.name),
        _ => None,
    }
}

fn expanded_class(source: &str, name: &str) -> ClassDeclaration {
    let expanded = expand(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected macro expansion to succeed, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    });
    expanded
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == name => Some(class.clone()),
            _ => None,
        })
        .unwrap_or_else(|| panic!("expected generated class `{name}`"))
}

#[test]
fn local_macro_can_rewrite_a_class_name_and_generate_members() {
    let source = r#"
import type { ClassDeclaration } from "std/ast"
import { createIdentifier } from "std/ast"

macro Rename(target: ClassDeclaration): ClassDeclaration {
  const name = createIdentifier("Renamed")
  const declaration: ClassDeclaration = quote {
    class ${name} {
      greet(): String {
        return "hello"
      }
    }
  }
  return declaration
}

@Rename
class Original {
  original(): Number {
    return 1
  }
}

function make(): Renamed {
  return new Renamed()
}
"#;

    let raw = parse(source).expect("parse() must preserve the original macro syntax");
    let raw_class = raw
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class),
            _ => None,
        })
        .expect("expected the original class");
    assert_eq!(raw_class.name.name, "Original");
    assert_eq!(raw_class.annotations.len(), 1);

    let generated = expanded_class(source, "Renamed");
    assert_eq!(generated.members.len(), 1);
    assert!(matches!(
        generated.members[0].kind,
        ClassMemberKind::Method(ref method)
            if method
                .name
                .as_identifier()
                .is_some_and(|identifier| identifier.name == "greet")
    ));

    let result = tsp::check(source);
    assert!(
        result.is_empty(),
        "expected the expanded program to type-check, got {:?}",
        result.diagnostics
    );
}

#[test]
fn quote_interpolates_type_nodes_and_spreads_member_sequences() {
    let source = r#"
import {
  ClassDeclaration,
  TypeNode,
  createIdentifier,
} from "std/ast"

macro Extend(
  target: ClassDeclaration,
  fieldType: TypeNode,
): ClassDeclaration {
  const name = createIdentifier("Extended")
  const declaration: ClassDeclaration = quote {
    class ${name} {
      ${...target.members}
      value: ${fieldType}
    }
  }
  return declaration
}

@Extend(Array<String>)
class Base {
  existing(): Number {
    return 2
  }
}
"#;

    let generated = expanded_class(source, "Extended");
    assert_eq!(generated.members.len(), 2);
    assert!(matches!(
        generated.members[0].kind,
        ClassMemberKind::Method(ref method)
            if method
                .name
                .as_identifier()
                .is_some_and(|identifier| identifier.name == "existing")
    ));
    let ClassMemberKind::Field(field) = &generated.members[1].kind else {
        panic!("expected the generated field");
    };
    assert_eq!(
        field
            .name
            .as_identifier()
            .map(|identifier| identifier.name.as_str()),
        Some("value")
    );
    assert!(matches!(
        field.type_node.as_ref().map(|type_node| &type_node.kind),
        Some(TypeNodeKind::Named { name, arguments })
            if name.name == "Array"
                && matches!(
                    arguments.first().map(|argument| &argument.kind),
                    Some(TypeNodeKind::Named { name, .. }) if name.name == "String"
                )
    ));
}

#[test]
fn factories_can_rebuild_declarations_and_return_sequences() {
    let source = r#"
import {
  ClassDeclaration,
  Declaration,
  createClassDeclaration,
  createFunctionDeclaration,
} from "std/ast"

macro Clone(target: ClassDeclaration): ClassDeclaration {
  return createClassDeclaration("Cloned", target.members)
}

@Clone
class Original {
  value(): Number {
    return 1
  }
}

macro AddFunction(target: ClassDeclaration): Declaration[] {
  return [target, createFunctionDeclaration("generated")]
}

@AddFunction
class Keep {}
"#;

    let generated = expanded_class(source, "Cloned");
    assert_eq!(generated.members.len(), 1);

    let expanded = expand(source).expect("expected sequence expansion to succeed");
    let names = expanded
        .statements
        .iter()
        .filter_map(|statement| {
            class_name(statement)
                .or_else(|| function_name(statement))
                .map(str::to_owned)
        })
        .collect::<Vec<_>>();
    assert!(names.contains(&"Keep".to_owned()));
    assert!(names.contains(&"generated".to_owned()));
}

#[test]
fn macro_context_report_produces_a_stable_diagnostic() {
    let source = r#"
import type { ClassDeclaration, Diagnostic } from "std/ast"
import { useMacroContext } from "std/ast"

macro Warn(target: ClassDeclaration, diagnostic: Diagnostic): ClassDeclaration {
  const context = useMacroContext()
  context.report(diagnostic)
  return target
}

@Warn(@Diagnostic("generated class is experimental"))
class C {}
"#;

    let diagnostics = expand(source).expect_err("expected the reported diagnostic");
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("macro-reported")));

    let result = tsp::check(source);
    assert!(result.diagnostics.iter().any(|diagnostic| {
        diagnostic.phase == CheckPhase::Expand
            && diagnostic.diagnostic.code.as_deref() == Some("macro-reported")
    }));
}

#[test]
fn macro_interpreter_supports_ternary_match_and_void_deletion() {
    let source = r#"
import {
  ClassDeclaration,
  createClassDeclaration,
  createIdentifier,
} from "std/ast"

macro Choose(
  target: ClassDeclaration,
  enabled: Boolean,
): ClassDeclaration {
  const name = enabled
    ? createIdentifier("Enabled")
    : createIdentifier("Disabled")
  return createClassDeclaration(name)
}

macro Select(
  target: ClassDeclaration,
  mode: String,
): ClassDeclaration {
  const name = match (mode) {
    "first" => createIdentifier("First"),
    _ => createIdentifier("Fallback"),
  }
  return createClassDeclaration(name)
}

macro Remove(target: ClassDeclaration): void {}

@Choose(true)
class A {}

@Select("first")
class B {}

@Remove
class Removed {}
"#;

    let expanded = expand(source).expect("expected the macro interpreter to run");
    let names = expanded
        .statements
        .iter()
        .filter_map(class_name)
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["Enabled", "First"]);
}

#[test]
fn macro_interpreter_executes_for_do_while_and_array_destructuring() {
    let source = r#"
import {
  ClassDeclaration,
  createClassDeclaration,
} from "std/ast"

macro Loop(target: ClassDeclaration): ClassDeclaration {
  let total = 0
  for (let [index, step] = [0, 1]; index < 4; index = index + step) {
    if (index == 2) {
      continue
    }
    total = total + index
  }
  do {
    total = total + 1
  } while (total < 5)

  const [first, second = 0, ...rest] = [total, 7, 9]
  if (first != 5 || second != 7 || rest.length != 1 || rest[0] != 9) {
    return createClassDeclaration("Wrong")
  }
  return target
}

@Loop
class Supported {}
"#;

    let expanded = expand(source).expect("macro control flow and array destructuring must run");
    let names = expanded
        .statements
        .iter()
        .filter_map(class_name)
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["Supported"]);
}

#[test]
fn recursive_generated_macros_stop_at_the_depth_limit() {
    let source = r#"
import { ClassDeclaration } from "std/ast"

macro Loop(target: ClassDeclaration): ClassDeclaration {
  const next: ClassDeclaration = quote {
    @Loop
    class Generated {}
  }
  return next
}

@Loop
class Start {}
"#;

    let diagnostics = expand(source).expect_err("expected the recursion limit diagnostic");
    assert!(diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("macro-recursion-limit")));
}

#[test]
fn macro_target_and_return_mismatches_are_reported() {
    let target_diagnostics = expand(
        r#"
import { ClassDeclaration, FunctionDeclaration } from "std/ast"

macro FunctionOnly(target: FunctionDeclaration): FunctionDeclaration {
  return target
}

@FunctionOnly
class WrongTarget {}
"#,
    )
    .expect_err("expected a target mismatch");
    assert!(target_diagnostics
        .iter()
        .any(|diagnostic| { diagnostic.code.as_deref() == Some("macro-target-mismatch") }));

    let return_diagnostics = expand(
        r#"
import { ClassDeclaration } from "std/ast"

macro WrongReturn(target: ClassDeclaration): ClassDeclaration {
  return "not a class"
}

@WrongReturn
class C {}
"#,
    )
    .expect_err("expected a return type mismatch");
    assert!(return_diagnostics
        .iter()
        .any(|diagnostic| { diagnostic.code.as_deref() == Some("macro-return-type") }));

    let expanded = expand(
        r#"
import { ClassDeclaration } from "std/ast"

macro Identity<T extends ClassDeclaration>(target: T): T {
  return target
}

@Identity
class GenericTarget {}
"#,
    )
    .expect("generic target constraints must accept matching class targets");
    assert!(expanded
        .statements
        .iter()
        .any(|statement| class_name(statement) == Some("GenericTarget")));
}

#[test]
fn generic_macro_targets_match_both_members_of_transparent_unions() {
    let ast_types = r#"import type { InterfaceDeclaration as Face, EnumDeclaration as Enumeration } from "std/ast""#;
    let targets = MacroModule::new(
        "./types",
        format!(
            "{ast_types}\nimport {{ Transparent as Mark }} from \"std\"\n@Mark export enum Targets {{ Face, Enumeration }}"
        ),
    );
    for constraint in ["Either<Face, Enumeration>", "Targets", "TargetsAlias"] {
        let macros = MacroModule::new(
            "./macros",
            format!(
                r#"
{ast_types}
import {{ type Union as Either, Transparent as Mark }} from "std"
import {{ createClassDeclaration }} from "std/ast"
import type {{ Targets as TargetsAlias }} from "./types"
@Mark enum Targets {{ Face, Enumeration }}
export macro Keep<T extends {constraint}>(target: T): T {{ return target }}
export macro Wrong<T extends {constraint}>(target: T): T {{ return createClassDeclaration("Wrong") }}
"#
            ),
        );
        let modules = [macros, targets.clone()];
        let apply = |declarations: &str| {
            expand_with_modules(
                &format!("import {{ Keep as Apply, Wrong }} from \"./macros\"\n{declarations}"),
                &modules,
            )
        };
        let expanded = apply("@Apply interface Shape {}\n@Apply enum Color { Red = 0 }")
            .unwrap_or_else(|errors| panic!("{constraint}: {errors:?}"));
        assert!(matches!(
            expanded.statements.as_slice(),
            [_, Statement { kind: StatementKind::Interface(shape), .. },
                Statement { kind: StatementKind::Enum(color), .. }]
                if shape.name.name == "Shape" && shape.annotations.is_empty()
                    && color.name.name == "Color" && color.annotations.is_empty()
        ));

        for (declaration, code) in [
            ("@Apply class Other {}", "macro-target-mismatch"),
            ("@Wrong interface Shape {}", "macro-return-type"),
        ] {
            let errors = apply(declaration).expect_err(constraint);
            assert!(
                matches!(errors.as_slice(), [error] if error.code.as_deref() == Some(code)),
                "{constraint}: {errors:?}"
            );
        }
    }
}

#[test]
fn macro_call_contract_errors_point_at_the_invocation() {
    let module = MacroModule::new(
        "./macros",
        r#"import type { NamespaceDeclaration } from "std/ast"
export macro Describe(target: NamespaceDeclaration, description: String) { return target }"#,
    );
    for (invocation, target, message) in [
        ("@Describe", "namespace Example {}", "missing required"),
        ("@Describe(17)", "namespace Example {}", "expects String"),
        (
            "@Describe(\"ok\", 17)",
            "namespace Example {}",
            "extra argument",
        ),
        (
            "@Describe(\"ok\")",
            "class Example {}",
            "expects a NamespaceDeclaration target",
        ),
    ] {
        let source = format!("import {{ Describe }} from \"./macros\"\n{invocation}\n{target}");
        let diagnostics = expand_with_modules(&source, std::slice::from_ref(&module)).unwrap_err();
        let error = diagnostics
            .iter()
            .find(|error| error.message.contains(message))
            .unwrap_or_else(|| panic!("{diagnostics:?}"));
        assert_eq!(&source[error.span.start..error.span.end], invocation);
    }
}

#[test]
fn imported_macros_resolve_through_explicit_module_sources() {
    let source = r#"
import { PublicImported as Imported } from "./macros"

@Imported
class Local {}
"#;
    let module = MacroModule::new(
        "./macros",
        r#"
import type { ClassDeclaration } from "std/ast"
import { createIdentifier } from "std/ast"

macro Imported(target: ClassDeclaration): ClassDeclaration {
  const name = createIdentifier("ImportedResult")
  const declaration: ClassDeclaration = quote {
    class ${name} {
      ${...target.members}
    }
  }
  return declaration
}

export { Imported as PublicImported }
"#,
    );

    let expanded =
        expand_with_modules(source, &[module]).expect("expected the imported macro to expand");
    assert!(expanded
        .statements
        .iter()
        .any(|statement| class_name(statement) == Some("ImportedResult")));
}

#[test]
fn resolve_source_uses_the_expanded_ast_without_changing_parse_output() {
    let source = r#"
import type { ClassDeclaration } from "std/ast"
import { createIdentifier } from "std/ast"

macro Rename(target: ClassDeclaration): ClassDeclaration {
  const name = createIdentifier("AfterResolve")
  const declaration: ClassDeclaration = quote {
    class ${name} {}
  }
  return declaration
}

@Rename
class BeforeResolve {}
"#;

    let raw = parse(source).expect("parse() must keep the macro call");
    assert!(raw
        .statements
        .iter()
        .any(|statement| class_name(statement) == Some("BeforeResolve")));

    let resolved = tsp::resolve_source(source).expect("expanded source must resolve");
    assert!(resolved
        .statements
        .iter()
        .any(|statement| class_name(statement) == Some("AfterResolve")));
    assert!(!resolved
        .statements
        .iter()
        .any(|statement| class_name(statement) == Some("BeforeResolve")));
}

#[test]
fn annotation_argument_spread_populates_rest_parameters() {
    let source = r#"
import { ClassDeclaration, createClassDeclaration } from "std/ast"

macro Values(target: ClassDeclaration, ...values: Number[]): ClassDeclaration {
  if (values.length != 3) {
    return createClassDeclaration("WrongLength")
  }
  if (values[0] != 1 || values[1] != 2 || values[2] != 3) {
    return createClassDeclaration("WrongValues")
  }
  return target
}

@Values(...[1, 2, 3])
class Example {}
"#;

    let expanded = expand(source).expect("constant annotation spreads must expand");
    let names = expanded
        .statements
        .iter()
        .filter_map(class_name)
        .collect::<Vec<_>>();
    assert!(names.contains(&"Example"), "expanded classes: {names:?}");
    assert!(
        !names.contains(&"WrongLength"),
        "expanded classes: {names:?}"
    );
    assert!(
        !names.contains(&"WrongValues"),
        "expanded classes: {names:?}"
    );
}

#[test]
fn annotation_argument_spread_combines_with_ordinary_default_and_optional_parameters() {
    let source = r#"
import { ClassDeclaration, createClassDeclaration } from "std/ast"

macro Mixed(
  target: ClassDeclaration,
  first: Number,
  label: String = "fallback",
  enabled?: Boolean,
  ...values: Number[],
): ClassDeclaration {
  if (first != 1) {
    return createClassDeclaration("WrongFirst")
  }
  if (label == "fallback" && (enabled != undefined || values.length != 0)) {
    return createClassDeclaration("WrongDefaults")
  }
  if (label == "ok" && (enabled != true || values.length != 2)) {
    return createClassDeclaration("WrongMixed")
  }
  if (label == "ok" && (values[0] != 2 || values[1] != 3)) {
    return createClassDeclaration("WrongRest")
  }
  return target
}

@Mixed(...[1])
class Defaults {}

@Mixed(...[1], "ok", true, ...[2, 3])
class MixedArgs {}
"#;

    let expanded = expand(source).expect("mixed annotation spreads must expand");
    let names = expanded
        .statements
        .iter()
        .filter_map(class_name)
        .collect::<Vec<_>>();
    assert!(names.contains(&"Defaults"), "expanded classes: {names:?}");
    assert!(names.contains(&"MixedArgs"), "expanded classes: {names:?}");
    for unexpected in ["WrongFirst", "WrongDefaults", "WrongMixed", "WrongRest"] {
        assert!(
            !names.contains(&unexpected),
            "unexpected `{unexpected}` in expanded classes: {names:?}"
        );
    }
}

#[test]
fn annotation_argument_spread_rejects_runtime_variables() {
    let source = r#"
import { ClassDeclaration } from "std/ast"

macro Values(target: ClassDeclaration, ...values: Number[]): ClassDeclaration {
  return target
}

const values = [1, 2, 3]

@Values(...values)
class RuntimeSpread {}
"#;

    let diagnostics = expand(source).expect_err("runtime annotation spreads must be rejected");
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("macro-execution")
                && diagnostic.message.contains("unknown macro value `values`")
        }),
        "unexpected diagnostics: {diagnostics:?}"
    );
}

#[test]
fn expands_statement_macros_inside_expression_function_bodies() {
    let source = r#"
import type { ClassDeclaration } from "std/ast"

macro Bad(target: ClassDeclaration): ClassDeclaration {
  return quote {
    class Made {
      value(): Number {
        return "bad"
      }
    }
  }
}

const arrow = () => {
  @Bad
  class Original {}
}

const holder = class {
  run(): void {
    @Bad
    class Nested {}
  }
}
"#;

    let diagnostics = tsp::check(source).diagnostics;
    let phases_and_codes = diagnostics
        .iter()
        .map(|diagnostic| (diagnostic.phase, diagnostic.code()))
        .collect::<Vec<_>>();
    assert_eq!(
        phases_and_codes,
        [(CheckPhase::Resolve, "return-type-mismatch"); 2],
        "expected one generated declaration in each expression body to be resolved, got {diagnostics:?}"
    );
}
