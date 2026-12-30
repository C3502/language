use super::common::*;

#[test]
fn accepts_identifier_member_index_and_parenthesized_assignment_targets() {
    for source in [
        "value = 1;",
        "object.member = 1;",
        "values[index] = 1;",
        "((object.member)) = 1;",
        "[first, , ...tail] = rows;",
        "([a, [b, c]] = rows);",
        "++value;",
        "object.member++;",
        "values[index]--;",
        "for (value in values) {}",
        "for (object.member of values) {}",
        "for ((values[index]) in values) {}",
    ] {
        parse_ok(source);
    }
}

#[test]
fn rejects_non_lvalue_assignment_and_update_targets_without_dropping_ast() {
    for (source, needle) in [
        ("1 = 2;", "invalid assignment target"),
        ("++1;", "invalid update operand"),
        ("foo()++;", "invalid update operand"),
        ("for (1 + 2 in xs) {}", "invalid `for...in` target"),
    ] {
        let result = parse_err(source, needle);
        assert_eq!(
            result.file.items.len(),
            1,
            "AST was not preserved for {source:?}"
        );
    }
}

#[test]
fn rejects_optional_chain_assignment_and_update_targets() {
    for (source, needle) in [
        ("c?.x = 1;", "invalid assignment target"),
        ("c?.x++;", "invalid update operand"),
        ("(c?.x) = 1;", "invalid assignment target"),
        ("xs?.[0] = 2;", "invalid assignment target"),
        ("for (c?.x in xs) {}", "invalid `for...in` target"),
    ] {
        parse_err(source, needle);
    }
}
