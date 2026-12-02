use tsp::ast::*;
use tsp::{check, parse};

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

fn parse_error_messages(source: &str) -> Vec<String> {
    parse(source)
        .expect_err("expected source to fail parsing")
        .into_iter()
        .map(|diagnostic| diagnostic.to_string())
        .collect()
}

fn interface_type_computation(
    source_file: &SourceFile,
    index: usize,
) -> (&InterfaceDeclaration, &TypeComputationBlock) {
    let StatementKind::Interface(interface) = &source_file.statements[index].kind else {
        panic!("expected an interface at index {index}");
    };
    let type_computation = interface
        .type_computation
        .as_ref()
        .expect("expected a type computation block");
    (interface, type_computation)
}

#[test]
fn parses_the_confirmed_one_line_type_level_if() {
    let source =
        "interface Select<T> { if (T instanceof String) { return Number } else { return String } }";
    parse_ok(source);
    let result = check(source);
    assert!(
        result.is_empty(),
        "unexpected check diagnostics: {:?}",
        result.diagnostics
    );
}

#[test]
fn full_check_accepts_branch_local_types_and_match_yield() {
    let source = r#"
interface Unwrap<T> {
  if (T instanceof Promise<Number>) {
    type P = T
    return match (P) {
      Promise<infer V> => {
        yield V
      },
      _ => never,
    }
  } else {
    type Fallback = T
    return Fallback
  }
}
"#;
    let result = check(source);
    assert!(
        result.is_empty(),
        "unexpected check diagnostics: {:?}",
        result.diagnostics
    );
}

#[test]
fn parses_type_computation_if_else_and_comparisons() {
    let source_file = parse_ok(
        r#"
interface Select<T> {
  if (T instanceof String) {
    return Number
  } else {
    return String
  }
}

interface Equal<T, U> {
  if (T == U) {
    type Same = T
    return Same
  } else if (T instanceof Number) {
    return U
  } else {
    return never
  }
}
"#,
    );

    let (_, select) = interface_type_computation(&source_file, 0);
    let TypeComputationStatement::If(select_if) = &select.statements[0] else {
        panic!("expected a type-level if");
    };
    assert!(matches!(
        select_if.condition.kind,
        TypeNodeKind::Comparison {
            operator: TypeComparisonOperator::InstanceOf,
            ..
        }
    ));
    assert!(matches!(
        select_if.then_branch.statements.as_slice(),
        [TypeComputationStatement::Return(_)]
    ));
    let Some(select_else) = &select_if.else_branch else {
        panic!("expected an else branch");
    };
    assert!(matches!(
        select_else.as_ref(),
        TypeComputationStatement::Block(TypeComputationBlock { statements, .. })
            if matches!(statements.as_slice(), [TypeComputationStatement::Return(_)])
    ));

    let (_, equal) = interface_type_computation(&source_file, 1);
    let TypeComputationStatement::If(equal_if) = &equal.statements[0] else {
        panic!("expected a type-level if");
    };
    assert!(matches!(
        equal_if.condition.kind,
        TypeNodeKind::Comparison {
            operator: TypeComparisonOperator::Equal,
            ..
        }
    ));
    let Some(TypeComputationStatement::If(equal_else_if)) = equal_if.else_branch.as_deref() else {
        panic!("expected a recursive else-if branch");
    };
    assert!(matches!(
        equal_else_if.condition.kind,
        TypeNodeKind::Comparison {
            operator: TypeComparisonOperator::InstanceOf,
            ..
        }
    ));
    assert!(matches!(
        equal_else_if.else_branch.as_deref(),
        Some(TypeComputationStatement::Block(_))
    ));
}

#[test]
fn parses_comparison_conditions_with_composite_type_nodes() {
    let source_file = parse_ok(
        r#"
interface CompareObject<T> {
  if (T == { value: Number }) {
    return T
  } else {
    return Array<T>
  }
}
"#,
    );

    let (_, compare) = interface_type_computation(&source_file, 0);
    let TypeComputationStatement::If(if_statement) = &compare.statements[0] else {
        panic!("expected a type-level if");
    };
    let TypeNodeKind::Comparison { right, .. } = &if_statement.condition.kind else {
        panic!("expected a type-level comparison");
    };
    assert!(matches!(right.kind, TypeNodeKind::Object(_)));
}

#[test]
fn parses_nested_type_blocks_and_aliases() {
    let source_file = parse_ok(
        r#"
interface Resolve<T> {
  if (T instanceof String) {
    type Result = String
    return Result
  } else if (T instanceof Number) {
    type Result = Number
    if (Result == Number) {
      return Result
    } else {
      return T
    }
  } else {
    {
      type Result = T
      return Result
    }
  }
}

interface Scoped<T> {
  {
    type Result = T
    return Result
  }
}
"#,
    );

    let (_, resolve) = interface_type_computation(&source_file, 0);
    let TypeComputationStatement::If(resolve_if) = &resolve.statements[0] else {
        panic!("expected a type-level if");
    };
    let Some(TypeComputationStatement::If(nested_else_if)) = resolve_if.else_branch.as_deref()
    else {
        panic!("expected a nested else-if");
    };
    let TypeComputationStatement::If(nested_if) = &nested_else_if.then_branch.statements[1] else {
        panic!("expected a nested if in the branch");
    };
    assert!(nested_if.else_branch.is_some());

    let (_, scoped) = interface_type_computation(&source_file, 1);
    assert!(matches!(
        scoped.statements.as_slice(),
        [TypeComputationStatement::Block(_)]
    ));
}

#[test]
fn allows_if_with_a_trailing_type_return() {
    parse_ok(
        r#"
interface Select<T> {
  if (T instanceof String) {
    return Number
  }
  type Fallback = String
  return Fallback
}
"#,
    );
}

#[test]
fn supports_type_match_and_yield_inside_type_computation_branches() {
    let source_file = parse_ok(
        r#"
interface Unwrap<T> {
  if (T instanceof Promise<Number>) {
    return match (T) {
      Promise<infer V> => {
        yield V
      },
      _ => never,
    }
  } else {
    return T
  }
}
"#,
    );

    let (_, unwrap) = interface_type_computation(&source_file, 0);
    let TypeComputationStatement::If(if_statement) = &unwrap.statements[0] else {
        panic!("expected a type-level if");
    };
    let [TypeComputationStatement::Return(return_type)] =
        if_statement.then_branch.statements.as_slice()
    else {
        panic!("expected a return in the branch");
    };
    let TypeNodeKind::Match(match_expression) = &return_type.type_node.kind else {
        panic!("expected a type-level match");
    };
    assert!(matches!(
        match_expression.arms[0].body,
        TypeMatchArmBody::Block(TypeMatchBlock { ref statements, .. })
            if matches!(statements.as_slice(), [TypeMatchBlockStatement::Yield { .. }])
    ));
}

#[test]
fn does_not_misclassify_ordinary_interface_members_named_if() {
    let source_file = parse_ok(
        r#"
interface ContractField {
  if: Boolean
}

interface ContractMethod {
  if(value: Number): Number
}

interface ContractDefaultMethod {
  if(value: String): String {
    return value
  }
}
"#,
    );

    for statement in source_file.statements.iter().take(3) {
        let StatementKind::Interface(interface) = &statement.kind else {
            panic!("expected an interface");
        };
        assert!(interface.type_computation.is_none());
    }
}

#[test]
fn rejects_type_computation_interfaces_without_a_return_path() {
    for source in [
        r#"
interface MissingElse<T> {
  if (T instanceof String) {
    return String
  }
}
"#,
        r#"
interface MissingNestedElse<T> {
  if (T instanceof String) {
    return String
  } else if (T instanceof Number) {
    return Number
  }
}
"#,
        r#"
interface EmptyBranches<T> {
  if (T == String) {
  } else {
  }
}
"#,
        r#"
interface NoReturn<T> {
  type Hidden = T
}
"#,
    ] {
        let messages = parse_error_messages(source);
        assert!(
            messages.iter().any(|message| {
                message.contains("must return a type on all normal paths")
                    || message.contains("with a `return` member")
            }),
            "unexpected diagnostics: {messages:?}"
        );
    }
}

#[test]
fn rejects_statements_after_return_never_in_the_same_block() {
    for source in [
        r#"
interface Direct<T> {
  return never
  return T
}
"#,
        r#"
interface Alias<T> {
  return never
  type Hidden = T
}
"#,
        r#"
interface Nested<T> {
  if (T instanceof String) {
    return never
    return String
  } else {
    return Number
  }
}
"#,
    ] {
        let messages = parse_error_messages(source);
        assert!(
            messages
                .iter()
                .any(|message| { message.contains("unreachable statement after `return never`") }),
            "unexpected diagnostics: {messages:?}"
        );
    }
}

#[test]
fn rejects_statements_after_yield_in_the_same_type_match_block() {
    for source in [
        r#"
interface YieldThenReturn<T> {
  return match (T) {
    Promise<infer V> => {
      yield V
      return never
    },
    _ => never,
  }
}
"#,
        r#"
interface YieldThenExpression<T> {
  return match (T) {
    Promise<infer V> => {
      yield V
      V
    },
    _ => never,
  }
}
"#,
    ] {
        let messages = parse_error_messages(source);
        assert!(
            messages.iter().any(|message| {
                message.contains("unreachable statement after `yield` in a type match block")
            }),
            "unexpected diagnostics: {messages:?}"
        );
    }
}

#[test]
fn rejects_mixing_type_computation_forms_with_other_interface_forms() {
    for source in [
        r#"
interface FieldMix<T> {
  if (T instanceof String) {
    return String
  } else {
    return Number
  }
  value: Number
}
"#,
        r#"
interface CallMix<T> {
  if (T instanceof String) {
    return String
  } else {
    return Number
  }
  (value: T): T
}
"#,
        r#"
interface ConstructMix<T> {
  if (T instanceof String) {
    return String
  } else {
    return Number
  }
  new (): T
}
"#,
        r#"
interface MethodMix<T> {
  return T
  value(): T
}
"#,
        r#"
interface ExtendsMix<T> extends Base<T> {
  return T
}
"#,
    ] {
        let messages = parse_error_messages(source);
        assert!(
            messages.iter().any(|message| {
                message.contains("type calculation interfaces may only contain")
                    || message.contains("type calculation interfaces cannot extend")
            }),
            "unexpected diagnostics: {messages:?}"
        );
    }
}

#[test]
fn rejects_invalid_statements_inside_type_computation_branches() {
    for (source, expected) in [
        (
            r#"
interface InvalidVariable<T> {
  if (T instanceof String) {
    const Hidden = T
    return Hidden
  } else {
    return Number
  }
}
"#,
            "expected `type`, `return`, `if`, or a block",
        ),
        (
            r#"
interface InvalidMember<T> {
  if (T instanceof String) {
    value: Number
    return String
  } else {
    return Number
  }
}
"#,
            "expected `type`, `return`, `if`, or a block",
        ),
    ] {
        let messages = parse_error_messages(source);
        assert!(
            messages.iter().any(|message| message.contains(expected)),
            "unexpected diagnostics: {messages:?}"
        );
    }
}
