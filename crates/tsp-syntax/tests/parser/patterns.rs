use super::common::*;

// ----------------------------------------------------------------------
// Patterns (4.8)
// ----------------------------------------------------------------------

#[test]
fn parses_type_patterns_in_let_and_parameters() {
    let file = parse_ok(
        r#"
        function f(@inject public readonly x?: Int, ...rest: String[]): Unit { }
        let g = (x: Int): Int => x;
        "#,
    );
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::Function(function) => {
                let params = &function.params;
                assert_eq!(params.len(), 2);
                assert_eq!(params[0].annotations.len(), 1);
                assert_eq!(params[0].access, Some(AccessModifier::Public));
                assert!(params[0].is_readonly);
                assert!(params[0].is_optional);
                assert!(params[1].is_rest);
            }
            other => panic!("expected function, got {other:?}"),
        },
        other => panic!("expected function item, got {other:?}"),
    }
}

#[test]
fn parses_array_binding_and_catch_patterns() {
    let file = parse_ok(
        r#"
        try { a(); } catch ([code, , ...rest]) { }
        try { a(); } catch ((e: Error)) { }
        "#,
    );
    assert_eq!(file.items.len(), 2);
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Try(try_stmt),
            ..
        }) => {
            match try_stmt.catches[0]
                .pattern
                .as_ref()
                .expect("pattern")
                .kind
                .clone()
            {
                PatternKind::Array { elements, rest } => {
                    assert_eq!(elements.len(), 2);
                    assert!(elements[1].is_none());
                    assert!(rest.is_some());
                }
                other => panic!("expected array pattern, got {other:?}"),
            }
        }
        other => panic!("expected try, got {other:?}"),
    }
    match &file.items[1] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Try(try_stmt),
            ..
        }) => {
            assert!(matches!(
                try_stmt.catches[0].pattern.as_ref().expect("pattern").kind,
                PatternKind::Type { .. }
            ));
        }
        other => panic!("expected try, got {other:?}"),
    }
}
