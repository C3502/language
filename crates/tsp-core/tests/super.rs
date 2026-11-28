use tsp::ast::*;
use tsp::{parse, resolve_source};

fn resolve_ok(source: &str) {
    if let Err(diagnostics) = resolve_source(source) {
        panic!(
            "expected name resolution to pass, diagnostics: {}",
            diagnostics
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

fn assert_resolve_error_contains(source: &str, expected: &str) {
    let messages = resolve_source(source)
        .expect_err("expected name resolution to fail")
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>();
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected an error containing {expected:?}, got {messages:?}"
    );
}

#[test]
fn parses_super_calls_and_member_access() {
    let source_file = parse(
        r#"
class Child extends Base {
  constructor() {
    super()
  }

  read(): Number {
    return super.read()
  }
}
"#,
    )
    .expect("expected super expressions to parse");

    let StatementKind::Class(class) = &source_file.statements[0].kind else {
        panic!("expected a class declaration");
    };
    let ClassMemberKind::Constructor(constructor) = &class.members[0].kind else {
        panic!("expected a constructor");
    };
    let StatementKind::Expression(super_call) = &constructor.body.statements[0].kind else {
        panic!("expected a super call");
    };
    let ExpressionKind::Call { callee, .. } = &super_call.expression.kind else {
        panic!("expected a call expression");
    };
    assert!(matches!(callee.kind, ExpressionKind::Super));
}

#[test]
fn resolves_super_only_from_class_member_contexts() {
    resolve_ok(
        r#"
class Base {
  read(): Number {
    return 1
  }
}
class Child extends Base {
  value: Number = super.read()

  constructor() {
    super()
  }

  read(): Number {
    const captured = () => super.read()
    return captured()
  }
}
"#,
    );

    assert_resolve_error_contains("super.read()", "`super` is only available");
    assert_resolve_error_contains(
        r#"
class Base {}
class Child extends Base {
  read(): Number {
    function inner(): Number {
      return super.read()
    }

    return inner()
  }
}
"#,
        "`super` is only available",
    );
}
