use super::common::*;

// Explicit-semicolon tail markers and `using` loop targets (P1-1, P0-3)
// ----------------------------------------------------------------------

fn expr_statement_has_semicolon(statement: &Statement) -> bool {
    match &statement.kind {
        StmtKind::Expr { has_semicolon, .. } => *has_semicolon,
        other => panic!("expected an expression statement, got {other:?}"),
    }
}

fn block_semicolon_flags(statement: &Statement) -> Vec<bool> {
    match &statement.kind {
        StmtKind::Block(block) => block
            .statements
            .iter()
            .map(expr_statement_has_semicolon)
            .collect(),
        other => panic!("expected a block statement, got {other:?}"),
    }
}

#[test]
fn records_explicit_semicolons_on_expression_statements() {
    assert!(expr_statement_has_semicolon(&only_statement("1;")));
    assert!(expr_statement_has_semicolon(&only_statement(
        "1; // trailing"
    )));
    assert!(!expr_statement_has_semicolon(&only_statement("1")));
    assert!(!expr_statement_has_semicolon(&only_statement("1\n")));

    assert_eq!(block_semicolon_flags(&only_statement("{ 1; }")), [true]);
    assert_eq!(block_semicolon_flags(&only_statement("{ 1 }")), [false]);
    assert_eq!(block_semicolon_flags(&only_statement("{ 1\n }")), [false]);
    // U+2028 (line separator) is trivia that forces ASI, not an explicit `;`.
    assert_eq!(
        block_semicolon_flags(&only_statement("{ 1\u{2028}2 }")),
        [false, false]
    );
    assert_eq!(
        block_semicolon_flags(&only_statement("{ 1\u{00A0}; 2 }")),
        [true, false]
    );
}

fn for_variable_target(source: &str) -> VariableDeclaration {
    match only_statement(source).kind {
        StmtKind::For(for_stmt) => match for_stmt.init.expect("for initializer").as_ref() {
            ForTarget::Variable(declaration) => declaration.clone(),
            other => panic!("expected a variable initializer, got {other:?}"),
        },
        other => panic!("expected a for statement, got {other:?}"),
    }
}

fn for_of_variable_target(source: &str) -> (bool, VariableDeclaration) {
    match only_statement(source).kind {
        StmtKind::ForOf(for_of) => match for_of.target.as_ref() {
            ForTarget::Variable(declaration) => (for_of.is_await, declaration.clone()),
            other => panic!("expected a variable target, got {other:?}"),
        },
        other => panic!("expected a for...of statement, got {other:?}"),
    }
}

#[test]
fn records_using_and_await_using_on_loop_declarations() {
    let classic = for_variable_target("for (using resource = open(); false; ) { }");
    assert_eq!(classic.kind, VariableKind::Using);
    assert!(!classic.is_await);

    let classic_await = for_variable_target("for (await using resource = open(); false; ) { }");
    assert_eq!(classic_await.kind, VariableKind::Using);
    assert!(classic_await.is_await);

    let (loop_await, target) = for_of_variable_target("for (using item of items) { }");
    assert!(!loop_await);
    assert_eq!(target.kind, VariableKind::Using);
    assert!(!target.is_await);

    let (loop_await, target) = for_of_variable_target("for (await using item of items) { }");
    assert!(!loop_await);
    assert_eq!(target.kind, VariableKind::Using);
    assert!(target.is_await);

    let (loop_await, target) = for_of_variable_target("for await (using item of items) { }");
    assert!(loop_await);
    assert_eq!(target.kind, VariableKind::Using);
    assert!(!target.is_await);

    let (loop_await, target) = for_of_variable_target("for await (await using item of items) { }");
    assert!(loop_await);
    assert_eq!(target.kind, VariableKind::Using);
    assert!(target.is_await);

    parse_err(
        "for (using key in object) { }",
        "`using` declarations are only allowed in `for...of`",
    );
}

#[test]
fn rejects_loop_declaration_initializers_in_for_in_and_for_of() {
    for (source, needle) in [
        (
            "for (const x = items of items) { }",
            "`for...of` declarations cannot have an initializer",
        ),
        (
            "for (let x: Int = 1 of items) { }",
            "`for...of` declarations cannot have an initializer",
        ),
        (
            "for (using resource = open() of items) { }",
            "`for...of` declarations cannot have an initializer",
        ),
        (
            "for (const key = \"a\" in object) { }",
            "`for...in` declarations cannot have an initializer",
        ),
        (
            "for (let key: String = \"a\" in object) { }",
            "`for...in` declarations cannot have an initializer",
        ),
    ] {
        let result = parse_err(source, needle);
        assert!(
            result
                .diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E1100")),
            "expected an E1100 diagnostic for {source:?}, got: {:?}",
            result
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.code.clone())
                .collect::<Vec<_>>()
        );
    }

    parse_ok("for (const x of items) { }");
    parse_ok("for (const key in object) { }");
    parse_ok("for (let index: Int = 0; index < 3; index++) { }");
}
