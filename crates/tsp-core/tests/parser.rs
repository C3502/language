use tsp::ast::*;
use tsp::{parse, parse_syntax};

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
    let diagnostics = parse(source).expect_err("expected source to fail");
    diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>()
        .join("\n")
}

fn pattern_identifier_name(pattern: &BindingPattern) -> &str {
    pattern
        .as_identifier()
        .expect("expected an identifier binding")
        .name
        .as_str()
}

#[test]
fn parses_braces_in_statement_position_as_blocks() {
    for (source, statement_count) in [
        ("{}", 0),
        ("{ name }", 1),
        ("{ const value = 1 }", 1),
        ("{ method() {} }", 1),
        ("{ method()\n{} }", 2),
        ("{ [key](value) }", 1),
    ] {
        let file = parse_ok(source);
        let StatementKind::Block(block) = &file.statements[0].kind else {
            panic!("expected a block for {source}");
        };
        assert_eq!(block.statements.len(), statement_count, "{source}");
    }
}

#[test]
fn reports_invalid_tokens_inside_statement_blocks() {
    for (source, token) in [
        (r#"{ name: "Zero" }"#, ":"),
        ("{ [key]: 1 }", ":"),
        ("{ ...source }", "..."),
    ] {
        let diagnostics = parse_syntax(source).expect_err("expected invalid block contents");
        let [diagnostic] = diagnostics.as_slice() else {
            panic!("expected one syntax error for {source}, got {diagnostics:?}");
        };
        assert_eq!(
            &source[diagnostic.span.start..diagnostic.span.end],
            token,
            "{source}"
        );
        assert_eq!(diagnostic.code, None, "{source}");
    }
}

#[test]
fn parses_variable_declarations() {
    let source_file = parse_ok(
        r#"
const answer: Number = 42
let name: String = "Zero"
"#,
    );

    assert_eq!(source_file.statements.len(), 2);

    let StatementKind::Variable(answer) = &source_file.statements[0].kind else {
        panic!("expected a variable statement");
    };
    assert_eq!(answer.kind, VariableKind::Const);
    assert_eq!(answer.declarations.len(), 1);
    assert_eq!(
        pattern_identifier_name(&answer.declarations[0].pattern),
        "answer"
    );
    assert!(matches!(
        answer.declarations[0].type_node.as_ref().map(|node| &node.kind),
        Some(TypeNodeKind::Named { name, .. }) if name.name == "Number"
    ));
    assert!(matches!(
        answer.declarations[0].initializer.as_ref().map(|node| &node.kind),
        Some(ExpressionKind::NumberLiteral(value)) if value == "42"
    ));

    let StatementKind::Variable(name) = &source_file.statements[1].kind else {
        panic!("expected a variable statement");
    };
    assert_eq!(name.kind, VariableKind::Let);
    assert!(matches!(
        name.declarations[0].initializer.as_ref().map(|node| &node.kind),
        Some(ExpressionKind::StringLiteral(value)) if value.value == "Zero"
    ));
}

#[test]
fn parses_function_and_return_expression() {
    let source_file = parse_ok(
        r#"
function twice(value: Number): Number {
  return value + value
}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[0].kind else {
        panic!("expected a function declaration");
    };
    assert_eq!(function.name.name, "twice");
    assert_eq!(function.parameters.len(), 1);
    assert_eq!(
        pattern_identifier_name(&function.parameters[0].pattern),
        "value"
    );
    assert!(matches!(
        function.parameters[0]
            .type_node
            .as_ref()
            .map(|node| &node.kind),
        Some(TypeNodeKind::Named { name, .. }) if name.name == "Number"
    ));
    assert!(function.return_type.is_some());
    assert_eq!(function.body.statements.len(), 1);

    let StatementKind::Return(return_statement) = &function.body.statements[0].kind else {
        panic!("expected a return statement");
    };
    let Some(Expression {
        kind:
            ExpressionKind::Binary {
                operator: BinaryOperator::Add,
                left,
                right,
            },
        ..
    }) = return_statement.argument.as_ref()
    else {
        panic!("expected an addition expression");
    };
    assert!(matches!(left.kind, ExpressionKind::Identifier(ref name) if name.name == "value"));
    assert!(matches!(right.kind, ExpressionKind::Identifier(ref name) if name.name == "value"));
}

#[test]
fn parses_class_with_field_method_and_implements() {
    let source_file = parse_ok(
        r#"
class User implements Entity<User> {
  public name: String = "Zero"

  greet(other: Number): String {
    return this.name
  }
}
"#,
    );

    let StatementKind::Class(class) = &source_file.statements[0].kind else {
        panic!("expected a class declaration");
    };
    assert_eq!(class.name.name, "User");
    assert_eq!(class.implements.len(), 1);
    assert_eq!(class.members.len(), 2);

    let ClassMemberKind::Field(field) = &class.members[0].kind else {
        panic!("expected a class field");
    };
    assert_eq!(field.modifiers.access, Some(AccessModifier::Public));
    assert_eq!(
        field
            .name
            .as_identifier()
            .expect("expected an identifier field name")
            .name,
        "name"
    );
    assert!(field.initializer.is_some());

    let ClassMemberKind::Method(method) = &class.members[1].kind else {
        panic!("expected a class method");
    };
    assert_eq!(
        method
            .name
            .as_identifier()
            .expect("expected an identifier method name")
            .name,
        "greet"
    );
    assert_eq!(
        pattern_identifier_name(&method.parameters[0].pattern),
        "other"
    );

    let StatementKind::Return(return_statement) = &method.body.statements[0].kind else {
        panic!("expected a return statement");
    };
    let Some(Expression {
        kind:
            ExpressionKind::Member {
                object,
                property,
                optional: false,
            },
        ..
    }) = return_statement.argument.as_ref()
    else {
        panic!("expected a member expression");
    };
    assert!(matches!(&object.kind, ExpressionKind::This));
    assert_eq!(property.name, "name");
}

#[test]
fn parses_imports_and_exports() {
    let source_file = parse_ok(
        r#"
import { User as Person } from "./models"

export function greet(person: Person): String {
  return person.name
}
"#,
    );

    let StatementKind::Import(import) = &source_file.statements[0].kind else {
        panic!("expected an import declaration");
    };
    assert_eq!(import.source.value, "./models");
    assert_eq!(import.named_imports.len(), 1);
    assert_eq!(
        import.named_imports[0]
            .imported
            .as_identifier()
            .expect("expected an identifier import name")
            .name,
        "User"
    );
    assert_eq!(
        import.named_imports[0]
            .local
            .as_ref()
            .expect("expected an alias")
            .name,
        "Person"
    );

    let StatementKind::Export(export) = &source_file.statements[1].kind else {
        panic!("expected an export declaration");
    };
    let ExportKind::Declaration(declaration) = &export.kind else {
        panic!("expected an exported declaration");
    };
    assert!(matches!(declaration.kind, StatementKind::Function(_)));
}

#[test]
fn parses_arrow_function_and_exponentiation() {
    let source_file = parse_ok("const square = (value: Number) => value ** 2");

    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a variable statement");
    };
    let Some(Expression {
        kind: ExpressionKind::Arrow(arrow),
        ..
    }) = variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected an arrow function");
    };
    assert_eq!(arrow.parameters.len(), 1);
    assert_eq!(
        pattern_identifier_name(&arrow.parameters[0].pattern),
        "value"
    );

    let ArrowFunctionBody::Expression(body) = &arrow.body else {
        panic!("expected an expression body");
    };
    assert!(matches!(
        body.kind,
        ExpressionKind::Binary {
            operator: BinaryOperator::Exponent,
            ..
        }
    ));
}

#[test]
fn parses_conditional_expression_with_assignment_precedence() {
    let source_file = parse_ok("const selected = value > 0 ? value : -value + 1");

    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a variable statement");
    };
    let Some(Expression {
        kind:
            ExpressionKind::Conditional {
                condition,
                when_true,
                when_false,
            },
        ..
    }) = variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected a conditional expression");
    };
    assert!(matches!(
        condition.kind,
        ExpressionKind::Binary {
            operator: BinaryOperator::Greater,
            ..
        }
    ));
    assert!(matches!(
        when_true.kind,
        ExpressionKind::Identifier(ref name) if name.name == "value"
    ));
    assert!(matches!(
        when_false.kind,
        ExpressionKind::Binary {
            operator: BinaryOperator::Add,
            ..
        }
    ));
}

#[test]
fn parses_async_and_generic_arrow_functions() {
    let source_file = parse_ok(
        r#"
const load = async (value: Number): Promise<Number> => await Promise.resolve(value)
const identity = <T>(value: T): T => value
"#,
    );

    let StatementKind::Variable(load) = &source_file.statements[0].kind else {
        panic!("expected a variable statement");
    };
    let Some(Expression {
        kind: ExpressionKind::Arrow(load),
        ..
    }) = load.declarations[0].initializer.as_ref()
    else {
        panic!("expected an async arrow function");
    };
    assert!(load.is_async);
    assert!(load.type_parameters.is_empty());

    let StatementKind::Variable(identity) = &source_file.statements[1].kind else {
        panic!("expected a variable statement");
    };
    let Some(Expression {
        kind: ExpressionKind::Arrow(identity),
        ..
    }) = identity.declarations[0].initializer.as_ref()
    else {
        panic!("expected a generic arrow function");
    };
    assert!(!identity.is_async);
    assert_eq!(identity.type_parameters[0].name.name, "T");
}

#[test]
fn line_break_after_return_ends_the_return_statement() {
    let source_file = parse_ok(
        r#"
function inspect(): void {
  return
  1
}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[0].kind else {
        panic!("expected a function declaration");
    };
    let StatementKind::Return(return_statement) = &function.body.statements[0].kind else {
        panic!("expected a return statement");
    };
    assert!(return_statement.argument.is_none());
    assert!(matches!(
        function.body.statements[1].kind,
        StatementKind::Expression(_)
    ));
}

#[test]
fn line_break_before_update_operators_ends_the_previous_statement() {
    let source_file = parse_ok(
        r#"
let value = 1
value
++value
value
--value
"#,
    );

    assert_eq!(source_file.statements.len(), 5);
    assert!(matches!(
        source_file.statements[2].kind,
        StatementKind::Expression(ExpressionStatement {
            expression: Expression {
                kind: ExpressionKind::Update { prefix: true, .. },
                ..
            },
            ..
        })
    ));
    assert!(matches!(
        source_file.statements[4].kind,
        StatementKind::Expression(ExpressionStatement {
            expression: Expression {
                kind: ExpressionKind::Update {
                    prefix: true,
                    operator: UpdateOperator::Decrement,
                    ..
                },
                ..
            },
            ..
        })
    ));
}

#[test]
fn spans_cover_the_original_source_text() {
    let source = "function twice(value: Number): Number { return value }";
    let source_file = parse_ok(source);
    let span = source_file.statements[0].span;

    assert_eq!(&source[span.start..span.end], source);
}

#[test]
fn rejects_removed_syntax_at_the_first_token() {
    for (source, token) in [
        ("var count = 0", "var"),
        ("switch (value) {}", "switch"),
        ("with (value) {}", "with"),
        ("throw(Error(\"boom\"))", "throw"),
        ("const value = delete other", "delete"),
        ("const value = void other", "void"),
        ("const value = typeof other", "typeof"),
        ("case 1: value", "case"),
        ("default: value", "default"),
    ] {
        let diagnostics = tsp::parse_syntax(source).expect_err("expected a syntax error");
        let [diagnostic] = diagnostics.as_slice() else {
            panic!("expected one syntax error, got {diagnostics:?}");
        };
        assert_eq!(
            diagnostic.message,
            format!("expected an expression, found `{token}`")
        );
        assert_eq!(&source[diagnostic.span.start..diagnostic.span.end], token);
    }
}

#[test]
fn rejects_object_literals_in_expression_position() {
    for source in [
        "const user = {}",
        "const user = { name }",
        r#"const user = { name: "Zero" }"#,
        "const user = { [name]: value }",
        "const user = { ...other }",
        "const user = { method() {} }",
        "({ method() {} })",
        "const createUser = () => ({ name })",
        "function createUser() { return { name } }",
        "createUser({ name })",
    ] {
        let diagnostics = tsp::parse_syntax(source).expect_err("expected a syntax error");
        let [diagnostic] = diagnostics.as_slice() else {
            panic!("expected one syntax error, got {diagnostics:?}");
        };
        assert_eq!(
            diagnostic.message, "expected an expression, found `{`",
            "{source}"
        );
        assert_eq!(
            &source[diagnostic.span.start..diagnostic.span.end],
            "{",
            "{source}"
        );
        assert_eq!(diagnostic.code, None, "{source}");
    }
}

#[test]
fn rejects_definite_assignment_assertions_at_parse_time() {
    for source in [
        "class C { value!: Number }",
        "class C { value!: Number = 1 }",
        "class C { override!: Number }",
        "abstract class C { abstract value!: Number }",
        "interface I { value!: Number }",
    ] {
        let diagnostics = tsp::parse_syntax(source).expect_err("expected a syntax error");
        let [diagnostic] = diagnostics.as_slice() else {
            panic!("expected one syntax error, got {diagnostics:?}");
        };
        assert_eq!(diagnostic.code, None, "{source}: {diagnostic:?}");
        assert!(
            diagnostic.message.contains("`!`"),
            "{source}: {}",
            diagnostic.message
        );
        assert!(
            !diagnostic.message.to_ascii_lowercase().contains("removed"),
            "{source}: {}",
            diagnostic.message
        );
    }
}

#[test]
fn rejects_all_removed_syntax_without_explanatory_diagnostics() {
    for source in [
        "const value = { name: 1 }",
        "switch (value) {}",
        "throw Error(\"failure\")",
        "var value = 1",
        "with (value) {}",
        "delete value",
        "const value = typeof other",
        "const value = maybe!",
        "declare module \"missing\" {}",
        "const { name } = value",
        "function destructure({ value }: Options): void {}",
        "const value = input satisfies Number",
        "const value = input as const",
        "class C { value!: Number }",
    ] {
        let diagnostics = tsp::parse_syntax(source).expect_err("expected a syntax error");
        assert!(
            diagnostics
                .iter()
                .all(|diagnostic| !diagnostic.message.to_ascii_lowercase().contains("removed")),
            "{source}: {diagnostics:#?}"
        );
    }
}

#[test]
fn parses_quote_expressions_and_rejects_explicit_categories() {
    let source_file = parse_ok(
        r#"
const type: TypeNode = quote {
  Array<String>
}
"#,
    );
    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a variable statement");
    };
    assert!(matches!(
        variable.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::Quote(_))
    ));

    let message = parse_error_message("const type: TypeNode = quote<TypeNode> { Array<String> }");
    assert!(message.contains("expected `{` after `quote`, found `<`"));
}

#[test]
fn accepts_contextual_type_as_an_identifier() {
    let source_file = parse_ok("const type: Number = 1");
    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a variable statement");
    };
    assert_eq!(
        pattern_identifier_name(&variable.declarations[0].pattern),
        "type"
    );
}

#[test]
fn parses_type_only_import_export_and_namespace_export() {
    let source_file = parse_ok(
        r#"
import type { Account } from "./models"
export type { Account }
export * as Models from "./models"
"#,
    );

    let StatementKind::Import(import) = &source_file.statements[0].kind else {
        panic!("expected an import declaration");
    };
    assert!(import.is_type_only);
    assert!(!import.named_imports[0].is_type_only);

    let StatementKind::Export(export) = &source_file.statements[1].kind else {
        panic!("expected an export declaration");
    };
    assert!(matches!(
        &export.kind,
        ExportKind::Named {
            is_type_only: true,
            ..
        }
    ));

    let StatementKind::Export(export) = &source_file.statements[2].kind else {
        panic!("expected an export declaration");
    };
    assert!(matches!(
        &export.kind,
        ExportKind::All {
            namespace: Some(namespace),
            ..
        } if namespace
            .as_identifier()
            .is_some_and(|identifier| identifier.name == "Models")
    ));
}

#[test]
fn parses_constructor_parameter_properties_and_arrow_return_type() {
    let source_file = parse_ok(
        r#"
class User {
  constructor(public id: Number) {}
}

const identity = (value: Number): Number => value
"#,
    );

    let StatementKind::Class(class) = &source_file.statements[0].kind else {
        panic!("expected a class declaration");
    };
    let ClassMemberKind::Constructor(constructor) = &class.members[0].kind else {
        panic!("expected a constructor");
    };
    assert_eq!(
        pattern_identifier_name(&constructor.parameters[0].pattern),
        "id"
    );
    assert_eq!(
        constructor.parameters[0].modifiers,
        vec![ParameterModifier::Public]
    );

    let StatementKind::Variable(variable) = &source_file.statements[1].kind else {
        panic!("expected a variable statement");
    };
    let Some(Expression {
        kind: ExpressionKind::Arrow(arrow),
        ..
    }) = variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected an arrow function");
    };
    assert!(arrow.return_type.is_some());
}
