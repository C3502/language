use tsp::{check, parse_syntax, resolve, CheckPhase};

fn has_diagnostic_code(
    diagnostics: &[tsp::CheckDiagnostic],
    phase: CheckPhase,
    code: &str,
) -> bool {
    diagnostics.iter().any(|diagnostic| {
        diagnostic.phase == phase && diagnostic.diagnostic.code.as_deref() == Some(code)
    })
}

#[test]
fn rejects_conditions_without_a_confirmed_boolean_form() {
    for source in [
        r#"
interface Identity<T> {
  if (T) {
    return T
  } else {
    return T
  }
}
"#,
        r#"
interface Named<T> {
  if (Number) {
    return T
  } else {
    return T
  }
}
"#,
        r#"
interface Parenthesized<T> {
  if ((T)) {
    return T
  } else {
    return T
  }
}
"#,
        r#"
interface Guarded<T> {
  return match (T) {
    _ if (T) => T,
    _ => Number,
  }
}
"#,
    ] {
        let result = check(source);
        assert!(
            has_diagnostic_code(
                &result.diagnostics,
                CheckPhase::Validate,
                "type-computation-condition",
            ),
            "expected a type computation condition diagnostic for:\n{source}\ngot: {:?}",
            result
                .diagnostics
                .iter()
                .map(|diagnostic| (
                    diagnostic.phase,
                    diagnostic.diagnostic.code.as_deref(),
                    diagnostic.diagnostic.to_string()
                ))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn resolver_reports_unsupported_conditions_instead_of_skipping_them() {
    let source_file = parse_syntax(
        r#"
interface Identity<T> {
  if (T) {
    return T
  } else {
    return T
  }
}

const resolved: Identity<Number> = 1
"#,
    )
    .expect("the condition syntax itself should parse");
    let resolution = resolve(&source_file);
    assert!(
        resolution
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.code.as_deref() == Some("type-computation-condition") }),
        "expected the resolver to report the unsupported condition, got: {:?}",
        resolution
            .diagnostics
            .iter()
            .map(|diagnostic| (diagnostic.code.as_deref(), diagnostic.to_string()))
            .collect::<Vec<_>>()
    );
}

#[test]
fn accepts_boolean_literals_and_confirmed_comparison_conditions() {
    let result = check(
        r#"
interface Always<T> {
  if (true) {
    return T
  } else {
    return Number
  }
}

interface AlwaysFalse<T> {
  if (false) {
    return Number
  } else {
    return T
  }
}

interface IsString<T> {
  if (T instanceof String) {
    return String
  } else {
    return T
  }
}

interface Equal<T, U> {
  if (T == U) {
    return T
  } else {
    return U
  }
}

const always: Always<Number> = 1
const falseBranch: AlwaysFalse<Number> = 1
const instance: IsString<String> = "value"
const equal: Equal<Number, Number> = 1
const unequal: Equal<Number, String> = "value"
"#,
    );
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result
            .diagnostics
            .iter()
            .map(|diagnostic| (
                diagnostic.phase,
                diagnostic.diagnostic.code.as_deref(),
                diagnostic.diagnostic.to_string()
            ))
            .collect::<Vec<_>>()
    );
}

#[test]
fn keeps_recursive_type_computations_and_transparent_unions_working() {
    let result = check(
        r#"
import { Error, Union } from "std"
import { Promise } from "std/async"

interface Unwrap<T> {
  return match (T) {
    Promise<infer V, infer E> => Unwrap<V>,
    _ => T,
  }
}

interface PreserveUnion<T> {
  if (T == Union<Number, String>) {
    return T
  } else {
    return T
  }
}

type Nested = Unwrap<Promise<Promise<Number, Error>, Error>>
type Transparent = PreserveUnion<Union<Number, String>>

const value: Nested = 1
const numberUnion: Transparent = 1
const stringUnion: Transparent = "value"
"#,
    );
    assert!(
        result.diagnostics.is_empty(),
        "unexpected diagnostics: {:?}",
        result
            .diagnostics
            .iter()
            .map(|diagnostic| (
                diagnostic.phase,
                diagnostic.diagnostic.code.as_deref(),
                diagnostic.diagnostic.to_string()
            ))
            .collect::<Vec<_>>()
    );
}
