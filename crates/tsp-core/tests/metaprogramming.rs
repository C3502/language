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
fn parses_templates_dynamic_imports_and_checked_casts() {
    let source_file = parse_ok(
        r#"
const message = `Hello ${name} and ${count + 1}`
const module = import("./models")
const value = input as Number
const nested = input as Namespace.Type<Number>
"#,
    );

    let StatementKind::Variable(template) = &source_file.statements[0].kind else {
        panic!("expected a template binding");
    };
    let Some(Expression {
        kind: ExpressionKind::Template(template),
        ..
    }) = template.declarations[0].initializer.as_ref()
    else {
        panic!("expected a template literal");
    };
    assert_eq!(template.quasis.len(), 3);
    assert_eq!(template.expressions.len(), 2);

    let StatementKind::Variable(dynamic_import) = &source_file.statements[1].kind else {
        panic!("expected a dynamic import binding");
    };
    assert!(matches!(
        dynamic_import.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::Import(_))
    ));

    let StatementKind::Variable(cast) = &source_file.statements[2].kind else {
        panic!("expected a cast binding");
    };
    assert!(matches!(
        cast.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::As { .. })
    ));
}

#[test]
fn parses_dynamic_imports_in_statement_position() {
    let source_file = parse_ok(
        r#"
import("./models")
if (ready) import("./runtime")
"#,
    );

    let StatementKind::Expression(import) = &source_file.statements[0].kind else {
        panic!("expected a dynamic import expression statement");
    };
    assert!(matches!(import.expression.kind, ExpressionKind::Import(_)));

    let StatementKind::If(branch) = &source_file.statements[1].kind else {
        panic!("expected an if statement");
    };
    assert!(matches!(
        branch.then_branch.kind,
        StatementKind::Expression(ExpressionStatement {
            expression: Expression {
                kind: ExpressionKind::Import(_),
                ..
            },
            ..
        })
    ));
}

#[test]
fn parses_quote_interpolation_and_factory_calls() {
    let source_file = parse_ok(
        r#"
const type: TypeNode = quote {
  Array<String>
}

const name = createIdentifier("User")
const declaration: ClassDeclaration = quote {
  class ${name} {}
}

const generated = quote {
  class Generated {
    ${...declaration.members}
  }
}
"#,
    );

    let StatementKind::Variable(type_node) = &source_file.statements[0].kind else {
        panic!("expected a quote binding");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(quote),
        ..
    }) = type_node.declarations[0].initializer.as_ref()
    else {
        panic!("expected a quote");
    };
    assert!(matches!(quote.body.items[0], QuoteItem::Syntax(_)));

    let StatementKind::Variable(declaration) = &source_file.statements[2].kind else {
        panic!("expected a declaration quote");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(quote),
        ..
    }) = declaration.declarations[0].initializer.as_ref()
    else {
        panic!("expected a quote");
    };
    assert!(quote.body.items.iter().any(
        |item| matches!(item, QuoteItem::Interpolation(interpolation) if !interpolation.is_spread)
    ));

    let StatementKind::Variable(generated) = &source_file.statements[3].kind else {
        panic!("expected a generated quote");
    };
    let Some(Expression {
        kind: ExpressionKind::Quote(quote),
        ..
    }) = generated.declarations[0].initializer.as_ref()
    else {
        panic!("expected a quote");
    };
    assert!(quote.body.items.iter().any(
        |item| matches!(item, QuoteItem::Interpolation(interpolation) if interpolation.is_spread)
    ));
}

#[test]
fn parses_trailing_closures_and_chains() {
    let source_file = parse_ok(
        r#"
execute(async () => { await sleep(1000) })
Column {
  Text("Hello")
  Button("Continue").onClick { navigate() }.width(200)
}
  .padding(24)
"#,
    );

    let StatementKind::Expression(execute) = &source_file.statements[0].kind else {
        panic!("expected an execute call");
    };
    assert!(matches!(
        execute.expression.kind,
        ExpressionKind::Call { .. }
    ));

    let StatementKind::Expression(column) = &source_file.statements[1].kind else {
        panic!("expected a trailing-closure call");
    };
    let ExpressionKind::Call { callee, .. } = &column.expression.kind else {
        panic!("expected the chained padding call");
    };
    let ExpressionKind::Member {
        object,
        property,
        optional: false,
    } = &callee.kind
    else {
        panic!("expected a member access in the chain");
    };
    assert_eq!(property.name, "padding");
    let ExpressionKind::Call {
        arguments,
        trailing_closure,
        ..
    } = &object.kind
    else {
        panic!("expected a trailing-closure call");
    };
    assert!(arguments.is_empty());
    assert!(trailing_closure.is_some());
}

#[test]
fn parses_generic_calls_and_constructors() {
    let source_file = parse_ok(
        r#"
const box = new Box<Number>(1)
const value = identity<Number>(1)
const nested = factory<Namespace.Type<Number>>()
"#,
    );

    let StatementKind::Variable(constructed) = &source_file.statements[0].kind else {
        panic!("expected a new expression binding");
    };
    assert!(matches!(
        constructed.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::New {
            type_arguments,
            ..
        }) if type_arguments.len() == 1
    ));
}
