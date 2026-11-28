use tsp::CheckPhase;

fn error_codes(source: &str) -> Vec<String> {
    tsp::check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Validate)
        .filter_map(|diagnostic| diagnostic.diagnostic.code)
        .collect()
}

fn resolve_codes(source: &str) -> Vec<String> {
    tsp::check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Resolve)
        .filter_map(|diagnostic| diagnostic.diagnostic.code)
        .collect()
}

fn check_ok(source: &str) {
    let diagnostics = tsp::check(source)
        .diagnostics
        .into_iter()
        .filter(|diagnostic| diagnostic.phase == CheckPhase::Validate)
        .collect::<Vec<_>>();
    assert!(
        diagnostics.is_empty(),
        "expected source to pass, diagnostics: {}",
        diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.message.as_str())
            .collect::<Vec<_>>()
            .join("; ")
    );
}

#[test]
fn rejects_duplicate_and_unreachable_match_arms() {
    let codes = error_codes("const value = match (input) { 1 => 1, 1 => 2, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes("const value = match (input) { 1 => 1, 1.0 => 2, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes("const value = match (input) { (1 || 1) => 1, _ => 0 }");
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes(
        "const value = match (input) { Result.None() => 0, Result.None() => 1, _ => 2 }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes("const value = match (input) { _ => 0, 1 => 1 }");
    assert!(codes.iter().any(|code| code == "unreachable-match-arm"));

    let codes = error_codes("const value = match (input) { binding => binding, _ => 0 }");
    assert!(codes.iter().any(|code| code == "unreachable-match-arm"));
}

#[test]
fn guarded_arms_do_not_make_later_arms_unreachable() {
    check_ok("const value = match (input) { 1 if (ready) => 1, 1 => 2, _ => 0 }");
    check_ok("const value = match (input) { _ if (ready) => 0, 1 => 1, _ => 2 }");
}

#[test]
fn rejects_duplicate_and_unreachable_type_match_arms() {
    let codes = error_codes(
        "interface Result<T> { return match (T) { 1 => Number, 1 => String, _ => never } }",
    );
    assert!(codes.iter().any(|code| code == "duplicate-match-pattern"));

    let codes = error_codes("interface Result<T> { return match (T) { _ => T, Number => never } }");
    assert!(codes.iter().any(|code| code == "unreachable-match-arm"));

    check_ok(
        "interface Result<T> { return match (T) { _ if (T instanceof Number) => T, Number => never, _ => T } }",
    );
}

#[test]
fn rejects_unknown_enum_members_in_runtime_and_type_matches() {
    let codes = resolve_codes(
        r#"
enum Direction {
  Up = 0,
  Down = 1,
}

const value = match (direction) {
  Direction.Missing => 0,
  _ => 1,
}
"#,
    );
    assert!(codes.iter().any(|code| code == "unknown-enum-member"));

    let codes = resolve_codes(
        r#"
enum Direction {
  Up = 0,
  Down = 1,
}

interface Result {
  return match (Direction) {
    Direction.Missing => Number,
    _ => String,
  }
}
"#,
    );
    assert!(codes.iter().any(|code| code == "unknown-enum-member"));
}
