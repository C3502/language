use tsp::{check, CheckPhase};

fn resolve_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(
        diagnostics.is_empty(),
        "expected source to resolve:\n{source}\ndiagnostics: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

#[test]
fn prelude_union_members_are_exhaustive_by_named_type_patterns() {
    resolve_ok(
        r#"
import type { Union } from "std"

interface M {
  return match (Union<Number, String>) {
    Number => String,
    String => Boolean,
  }
}
"#,
    );
}

#[test]
fn a_missing_prelude_union_member_is_still_non_exhaustive() {
    let diagnostics = check(
        r#"
import type { Union } from "std"

interface M {
  return match (Union<Number, String>) {
    Number => String,
  }
}
"#,
    )
    .diagnostics;
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Resolve
                && diagnostic.diagnostic.code.as_deref() == Some("non-exhaustive-match")
                && diagnostic.diagnostic.message.contains("`String`")
        }),
        "expected a non-exhaustive match reporting `String`, got {diagnostics:?}"
    );
}
