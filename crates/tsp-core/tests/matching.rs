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
fn parses_match_patterns_guards_and_blocks() {
    let source_file = parse_ok(
        r#"
const result = match (value) {
  200 => "ok",
  (name: Number) if (name > 0) => name,
  ((value: Error) || (value: String)) => value,
  [first, second, ...rest] => first,
  Result.Ok(value) => value,
  Result.None() => 0,
  NaN => 0,
  Infinity => 1,
  -Infinity => 2,
  -1 => 3,
  _ => {
    yield fallback
  },
}
"#,
    );

    let StatementKind::Variable(variable) = &source_file.statements[0].kind else {
        panic!("expected a variable");
    };
    let Some(Expression {
        kind: ExpressionKind::Match(match_expression),
        ..
    }) = variable.declarations[0].initializer.as_ref()
    else {
        panic!("expected a match expression");
    };
    assert_eq!(match_expression.arms.len(), 11);
    assert!(match_expression.arms[1].guard.is_some());
    assert!(matches!(
        match_expression.arms[2].pattern.kind,
        PatternKind::Or(_)
    ));
    assert!(matches!(
        match_expression.arms[3].pattern.kind,
        PatternKind::Array(_)
    ));
    assert!(matches!(
        match_expression.arms[4].pattern.kind,
        PatternKind::Enum { .. }
    ));
    assert!(matches!(
        match_expression.arms[10].body,
        MatchArmBody::Block(_)
    ));
}

#[test]
fn parses_catch_patterns_guards_and_catch_all() {
    let source_file = parse_ok(
        r#"
function run(): Number {
  try {
    execute()
  } catch (error: IOError) {
    return 1
  } catch ((error: ParseError) || (error: TypeError)) if (true) {
    return 2
  } catch (error: RangeError) {
    return 3
  } catch {
    return 0
  }
}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[0].kind else {
        panic!("expected a function");
    };
    let StatementKind::Try(try_statement) = &function.body.statements[0].kind else {
        panic!("expected a try statement");
    };
    assert_eq!(try_statement.catch_clauses.len(), 4);
    assert!(try_statement.catch_clauses[0]
        .parameter
        .as_ref()
        .and_then(|parameter| parameter.pattern.as_ref())
        .is_some());
    assert!(try_statement.catch_clauses[1]
        .parameter
        .as_ref()
        .and_then(|parameter| parameter.guard.as_ref())
        .is_some());
    assert!(try_statement.catch_clauses[3].parameter.is_none());
}

#[test]
fn parses_generators_yield_and_yield_delegate() {
    let source_file = parse_ok(
        r#"
function* values(): Generator<Number> {
  yield 1
  yield* [2, 3]
  yield match (value) {
    1 => 2,
    _ => 3,
  }
}

async function* asyncValues(): Generator<Number> {
  yield await load()
}

const generator = function* () {
  yield* items
}
"#,
    );

    let StatementKind::Function(function) = &source_file.statements[0].kind else {
        panic!("expected a generator function");
    };
    assert!(function.is_generator);
    assert!(matches!(
        function.body.statements[0].kind,
        StatementKind::Expression(_)
    ));

    let StatementKind::Function(async_function) = &source_file.statements[1].kind else {
        panic!("expected an async generator");
    };
    assert!(async_function.is_async);
    assert!(async_function.is_generator);

    let StatementKind::Variable(variable) = &source_file.statements[2].kind else {
        panic!("expected a generator expression binding");
    };
    assert!(matches!(
        variable.declarations[0]
            .initializer
            .as_ref()
            .map(|value| &value.kind),
        Some(ExpressionKind::Function(_))
    ));
}

#[test]
fn pattern_bindings_require_a_valid_identifier() {
    for pattern in ["var", "switch", "[delete]"] {
        let source = format!("const n = match (value) {{ {pattern} => 0 }}");
        let errors = tsp::parse_syntax(&source).unwrap_err();
        assert_eq!(errors.len(), 1, "{errors:?}");
        let span = errors[0].span;
        assert_eq!(
            &source[span.start..span.end],
            pattern.trim_matches(['[', ']'])
        );
    }
    parse_ok("const n = match (value) { Kind.default => 1, _ => 0 }");
}
