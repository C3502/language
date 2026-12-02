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

fn parse_error_message(source: &str) -> String {
    parse(source)
        .expect_err("expected source to fail parsing")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>()
        .join("\n")
}

fn variable_type(source_file: &SourceFile, index: usize) -> &TypeNode {
    let StatementKind::Variable(variable) = &source_file.statements[index].kind else {
        panic!("expected a variable statement");
    };
    variable.declarations[0]
        .type_node
        .as_ref()
        .expect("expected a type annotation")
}

#[test]
fn parses_literal_types() {
    let source_file = parse_ok(
        r#"
const text: "ok" = "ok"
const count: 42 = 42
const enabled: true = true
const disabled: false = false
const absent: null = null
const missing: undefined = undefined
"#,
    );

    assert!(matches!(
        variable_type(&source_file, 0).kind,
        TypeNodeKind::Literal(TypeLiteral::String(ref value)) if value.value == "ok"
    ));
    assert!(matches!(
        variable_type(&source_file, 1).kind,
        TypeNodeKind::Literal(TypeLiteral::Number(ref value)) if value == "42"
    ));
    assert!(matches!(
        variable_type(&source_file, 2).kind,
        TypeNodeKind::Literal(TypeLiteral::Boolean(true))
    ));
    assert!(matches!(
        variable_type(&source_file, 3).kind,
        TypeNodeKind::Literal(TypeLiteral::Boolean(false))
    ));
    assert!(matches!(
        variable_type(&source_file, 4).kind,
        TypeNodeKind::Literal(TypeLiteral::Null)
    ));
    assert!(matches!(
        variable_type(&source_file, 5).kind,
        TypeNodeKind::Literal(TypeLiteral::Undefined)
    ));
}

#[test]
fn parses_type_queries() {
    let source_file = parse_ok(
        r#"
let model: typeof Namespace.Model

function load(): typeof import("./models") {
  return model
}
"#,
    );

    let TypeNodeKind::TypeQuery(query) = &variable_type(&source_file, 0).kind else {
        panic!("expected a type query");
    };
    let TypeQueryOperand::EntityName(entity) = &query.operand else {
        panic!("expected an entity-name type query");
    };
    assert_eq!(
        entity
            .segments
            .iter()
            .map(|segment| segment.name.as_str())
            .collect::<Vec<_>>(),
        ["Namespace", "Model"]
    );

    let StatementKind::Function(function) = &source_file.statements[1].kind else {
        panic!("expected a function declaration");
    };
    let Some(return_type) = &function.return_type else {
        panic!("expected a return type");
    };
    let TypeNodeKind::TypeQuery(query) = &return_type.kind else {
        panic!("expected a type query");
    };
    assert!(matches!(
        query.operand,
        TypeQueryOperand::Import(ref source) if source.value == "./models"
    ));
}

#[test]
fn parses_function_conditional_mapped_tuple_and_qualified_types() {
    let source_file = parse_ok(
        r#"
const callback: (value: Number, optional?: String, ...rest: Number[]) => Promise<Number> = load
const conditional: T extends Promise<infer V> ? V : never = value
const mapped: { readonly [K in Key]?: Value } = value
const tuple: [first: Number, second?: String, ...rest: Boolean[]] = value
const qualified: Namespace.Type<Number> = value
const readonlyArray: readonly Number[] = value
const constructed: BoxConstructor = Box
interface BoxConstructor { new <T>(value: T): Box<T> }
"#,
    );

    assert!(matches!(
        variable_type(&source_file, 0).kind,
        TypeNodeKind::Function(_)
    ));
    assert!(matches!(
        variable_type(&source_file, 1).kind,
        TypeNodeKind::Conditional { .. }
    ));
    assert!(matches!(
        variable_type(&source_file, 2).kind,
        TypeNodeKind::Mapped(_)
    ));
    assert!(matches!(
        variable_type(&source_file, 3).kind,
        TypeNodeKind::Tuple(_)
    ));
    assert!(matches!(
        variable_type(&source_file, 4).kind,
        TypeNodeKind::Qualified { .. }
    ));
    assert!(matches!(
        variable_type(&source_file, 5).kind,
        TypeNodeKind::Readonly(_)
    ));
    assert!(matches!(
        variable_type(&source_file, 6).kind,
        TypeNodeKind::Named { ref name, .. } if name.name == "BoxConstructor"
    ));

    let StatementKind::Interface(constructor) = &source_file.statements[7].kind else {
        panic!("expected a named constructor interface");
    };
    assert!(matches!(
        constructor.members[0].kind,
        InterfaceMemberKind::ConstructSignature(_)
    ));
}

#[test]
fn rejects_invalid_tuple_rest_placement() {
    for source in [
        "type Bad = [Number, ...String[], Boolean]",
        "type Bad = [...Number[], ...String[]]",
    ] {
        assert!(
            parse(source).is_err(),
            "expected tuple rest placement to fail: {source}"
        );
    }

    for source in [
        "type Good = [Number, ...String[]]",
        "type Good = [first: Number, ...rest: String[]]",
    ] {
        parse(source).unwrap_or_else(|diagnostics| {
            panic!(
                "expected tuple type to parse:\n{source}\ndiagnostics: {}",
                diagnostics
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            )
        });
    }
}

#[test]
fn rejects_removed_type_operators() {
    let keyof_error = parse_error_message("const value: keyof Type = input");
    assert!(keyof_error.contains("expected a type, found `keyof`"));

    let any_error = parse_error_message("const value: any = input");
    assert!(any_error.contains("expected a type, found `any`"));
}
