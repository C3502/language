use tsp::ast::*;
use tsp::parse;

fn parse_ok(source: &str) -> SourceFile {
    parse(source).unwrap_or_else(|diagnostics| {
        panic!(
            "expected source to parse, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        )
    })
}

#[test]
fn parses_abstract_classes_optional_members_and_accessors() {
    let source_file = parse_ok(
        r#"
abstract class Base {
  public readonly value?: Number
  abstract run(value: Number): void

  get name(): String {
    return "base"
  }

  set name(value: String) {
    this.value = Number(value)
  }
}
"#,
    );

    let StatementKind::Class(class) = &source_file.statements[0].kind else {
        panic!("expected a class");
    };
    assert!(class.is_abstract);
    assert_eq!(class.members.len(), 4);

    let ClassMemberKind::Field(field) = &class.members[0].kind else {
        panic!("expected an optional field");
    };
    assert!(field.optional);
    assert!(field.modifiers.is_readonly);

    let ClassMemberKind::Method(method) = &class.members[1].kind else {
        panic!("expected an abstract method");
    };
    assert!(method.modifiers.is_abstract);

    assert!(matches!(class.members[2].kind, ClassMemberKind::Getter(_)));
    assert!(matches!(class.members[3].kind, ClassMemberKind::Setter(_)));
}

#[test]
fn parses_function_and_class_annotations() {
    let source_file = parse_ok(
        r#"
import { AnnotationTarget, Target } from "std"

annotation Trace {}
annotation Cache { constructor(value: String) {} }

@Trace
@Cache("parse")
function parse(@Inject source: String): Number {
  return Number(source)
}

@Target(AnnotationTarget.ClassDeclaration)
annotation Route {
  constructor(public path: String) {}
}

@Route("/users")
class User {
  @Inject
  field: String = ""
}

@Target(AnnotationTarget.ClassFieldDeclaration)
@Target(AnnotationTarget.FunctionParameterDeclaration)
annotation Inject {}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[3].kind else {
        panic!("expected a function");
    };
    assert_eq!(function.annotations.len(), 2);
    assert_eq!(function.parameters[0].annotations.len(), 1);

    let StatementKind::Annotation(annotation) = &source_file.statements[4].kind else {
        panic!("expected an annotation declaration");
    };
    assert!(annotation.constructor.is_some());

    let StatementKind::Class(class) = &source_file.statements[5].kind else {
        panic!("expected a class");
    };
    assert_eq!(class.annotations.len(), 1);
    assert_eq!(class.members[0].annotations.len(), 1);
}

#[test]
fn parses_macros_and_plain_operator_interfaces() {
    let source_file = parse_ok(
        r#"
export interface Additive {
  associativity: "left"
}

export interface Multiplication<Operand = this, Output = this> {
  multiply(operand: Operand): Output
}

export macro Serializable(declaration: ClassDeclaration): ClassDeclaration {
  return declaration
}
"#,
    );

    assert_eq!(source_file.statements.len(), 3);
    let StatementKind::Export(export) = &source_file.statements[1].kind else {
        panic!("expected an exported interface");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported declaration");
    };
    let StatementKind::Interface(interface) = &declaration.kind else {
        panic!("expected an interface");
    };
    assert!(interface.annotations.is_empty());
    assert_eq!(interface.members.len(), 1);

    let StatementKind::Export(export) = &source_file.statements[2].kind else {
        panic!("expected an exported macro");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported declaration");
    };
    assert!(matches!(declaration.kind, StatementKind::Macro(_)));
}
