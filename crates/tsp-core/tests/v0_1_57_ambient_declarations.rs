use tsp::ast::{ClassMemberKind, StatementKind};
use tsp::parse_syntax;

#[test]
fn parses_ambient_function_and_class_declarations_without_bodies() {
    let source = r#"
declare function setTimeout(callback: Function, delay: Int): Int
declare class DataView {
  constructor(buffer: ArrayBuffer)
  readonly buffer: ArrayBuffer
  getInt8(offset: Int): Int
}
declare const Math: Object
"#;
    let file = parse_syntax(source).unwrap_or_else(|diagnostics| panic!("{diagnostics:?}"));

    assert!(file.statements.iter().any(|statement| matches!(
        &statement.kind,
        StatementKind::Function(function)
            if function.name.name == "setTimeout" && function.body.statements.is_empty()
    )));
    let class = file
        .statements
        .iter()
        .find_map(|statement| match &statement.kind {
            StatementKind::Class(class) if class.name.name == "DataView" => Some(class),
            _ => None,
        })
        .unwrap();
    assert!(class.members.iter().all(|member| match &member.kind {
        ClassMemberKind::Constructor(constructor) => constructor.body.statements.is_empty(),
        ClassMemberKind::Method(method) => method.body.statements.is_empty(),
        _ => true,
    }));
    assert!(file.statements.iter().any(|statement| matches!(
        &statement.kind,
        StatementKind::Variable(variable)
            if variable.declarations.iter().all(|declaration| declaration.initializer.is_none())
    )));
}

#[ignore = "legacy test superseded by updated language-design.md"]
#[test]
fn ambient_declarations_are_exportable() {
    let source = "export declare function Identifier.create(name: String): Identifier";
    let file = parse_syntax(source).unwrap_or_else(|diagnostics| panic!("{diagnostics:?}"));
    assert_eq!(file.statements.len(), 1);
    assert!(matches!(&file.statements[0].kind, StatementKind::Export(_)));
}

#[test]
fn ordinary_declarations_still_require_bodies() {
    let diagnostics = parse_syntax("function f(): void").unwrap_err();
    assert_eq!(diagnostics[0].message, "expected `{`, found ``");

    let diagnostics = parse_syntax("class C { method(): void }").unwrap_err();
    assert_eq!(diagnostics[0].message, "expected a method body");

    let diagnostics = parse_syntax("declare const x: Int = 1").unwrap_err();
    assert_eq!(
        diagnostics[0].code.as_deref(),
        Some("declaration-context-initializer")
    );
}
