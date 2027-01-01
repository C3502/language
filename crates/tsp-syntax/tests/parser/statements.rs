use super::common::*;

// ----------------------------------------------------------------------
// Statements (4.5)
// ----------------------------------------------------------------------

#[test]
fn parses_variable_statements_and_exports() {
    let file = parse_ok(
        r#"
        let simple = 1;
        const typed: Int = 1;
        using resource = open();
        await using asyncResource = open();
        export let exported = 1;
        export await using exportedAsync = open();
        const [a, , b, ...rest] = rows;
        let [, second] = pair;
        "#,
    );
    assert_eq!(file.items.len(), 8);
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(variable),
            ..
        }) => {
            assert_eq!(variable.kind, VariableKind::Let);
            assert!(!variable.is_export);
            assert!(!variable.is_await);
            assert!(matches!(variable.pattern, BindingPattern::Ident { .. }));
            assert!(variable.ty.is_none());
            assert!(variable.default.is_some());
        }
        other => panic!("expected variable, got {other:?}"),
    }
    assert!(matches!(
        &file.items[2],
        ModuleItem::Statement(Statement { kind: StmtKind::Variable(v), .. })
            if v.kind == VariableKind::Using
    ));
    assert!(matches!(
        &file.items[3],
        ModuleItem::Statement(Statement { kind: StmtKind::Variable(v), .. })
            if v.kind == VariableKind::Using && v.is_await
    ));
    assert!(matches!(
        &file.items[4],
        ModuleItem::Statement(Statement { kind: StmtKind::Variable(v), .. })
            if v.is_export
    ));
    assert!(matches!(
        &file.items[5],
        ModuleItem::Statement(Statement { kind: StmtKind::Variable(v), .. })
            if v.is_export && v.is_await && v.kind == VariableKind::Using
    ));
    match &file.items[6] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(variable),
            ..
        }) => match &variable.pattern {
            BindingPattern::Array { elements, rest, .. } => {
                assert_eq!(elements.len(), 3);
                assert!(elements[0].is_some());
                assert!(elements[1].is_none());
                assert!(elements[2].is_some());
                assert!(rest.is_some());
            }
            other => panic!("expected array binding pattern, got {other:?}"),
        },
        other => panic!("expected variable item, got {other:?}"),
    }
    match &file.items[7] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(variable),
            ..
        }) => match &variable.pattern {
            BindingPattern::Array { elements, rest, .. } => {
                assert_eq!(elements.len(), 2);
                assert!(elements[0].is_none());
                assert!(elements[1].is_some());
                assert!(rest.is_none());
            }
            other => panic!("expected array binding pattern, got {other:?}"),
        },
        other => panic!("expected variable item, got {other:?}"),
    }
}

#[test]
fn parses_variable_and_type_exports_inside_a_block() {
    let file = parse_ok(
        r#"
        {
            export let local = 1;
            export type Local = Int;
        }
        "#,
    );
    let block = match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Block(block),
            ..
        }) => block,
        other => panic!("expected a block statement, got {other:?}"),
    };
    assert_eq!(block.statements.len(), 2);
    assert!(matches!(
        &block.statements[0].kind,
        StmtKind::Variable(variable) if variable.is_export
    ));
    assert!(matches!(
        &block.statements[1].kind,
        StmtKind::TypeAlias(alias) if alias.is_export
    ));
}

#[test]
fn parses_control_flow_statements() {
    let file = parse_ok(
        r#"
        if (a) b(); else { c(); }
        outer: while (true) { break outer; continue outer; }
        inner: do { x--; } while (x > 0);
        for (let i = 0; i < 10; i++) { }
        for (; ; ) { }
        for (k in obj) { }
        for (let j: Int of xs) { }
        for await (const item of stream) { }
        while (flag) x = y;
        do x++; while (x < 10);
        "#,
    );
    assert_eq!(file.items.len(), 10);
    assert!(matches!(
        &file.items[0],
        ModuleItem::Statement(Statement {
            kind: StmtKind::If(IfStmt {
                else_branch: Some(_),
                ..
            }),
            ..
        })
    ));
    match &file.items[1] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::While(WhileStmt {
                label: Some(label), ..
            }),
            ..
        }) => {
            assert_eq!(ident_name(label), "outer");
        }
        other => panic!("expected labeled while, got {other:?}"),
    }
    match &file.items[2] {
        ModuleItem::Statement(Statement {
            kind:
                StmtKind::DoWhile(DoWhileStmt {
                    label: Some(label), ..
                }),
            ..
        }) => {
            assert_eq!(ident_name(label), "inner");
        }
        other => panic!("expected labeled do-while, got {other:?}"),
    }
    assert!(matches!(
        &file.items[3],
        ModuleItem::Statement(Statement {
            kind: StmtKind::For(ForStmt { init: Some(_), .. }),
            ..
        })
    ));
    assert!(matches!(
        &file.items[4],
        ModuleItem::Statement(Statement {
            kind: StmtKind::For(ForStmt {
                init: None,
                condition: None,
                update: None,
                ..
            }),
            ..
        })
    ));
    assert!(matches!(
        &file.items[5],
        ModuleItem::Statement(Statement {
            kind: StmtKind::ForIn(_),
            ..
        })
    ));
    assert!(matches!(
        &file.items[6],
        ModuleItem::Statement(Statement {
            kind: StmtKind::ForOf(ForOfStmt {
                is_await: false,
                ..
            }),
            ..
        })
    ));
    assert!(matches!(
        &file.items[7],
        ModuleItem::Statement(Statement {
            kind: StmtKind::ForOf(ForOfStmt { is_await: true, .. }),
            ..
        })
    ));
}

#[test]
fn parses_try_catch_finally() {
    let file = parse_ok(
        r#"
        try { a(); } catch (e) { b(); } catch { c(); } catch (err) if (retry) { d(); } finally { e(); }
        try { a(); } finally { b(); }
        "#,
    );
    assert_eq!(file.items.len(), 2);
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Try(TryStmt {
                catches, finally, ..
            }),
            ..
        }) => {
            assert_eq!(catches.len(), 3);
            assert!(catches[0].pattern().is_some());
            assert!(catches[0].guard.is_none());
            assert!(catches[1].pattern().is_none());
            assert!(catches[2].pattern().is_some());
            assert!(catches[2].guard.is_some());
            assert!(finally.is_some());
        }
        other => panic!("expected try statement, got {other:?}"),
    }
    assert!(matches!(
        &file.items[1],
        ModuleItem::Statement(Statement { kind: StmtKind::Try(TryStmt { catches, finally: Some(_), .. }), .. })
            if catches.is_empty()
    ));
}

#[test]
fn parses_return_break_continue_and_asi() {
    let file = parse_ok(
        r#"
        function f(x: Int): Int {
          if (x > 0) return
          x
          return x
        }
        loop: while (true) {
          break
          continue loop
        }
        "#,
    );
    let function = match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Decl(decl),
            ..
        }) => match decl.as_ref() {
            Declaration::Function(function) => function,
            other => panic!("expected function, got {other:?}"),
        },
        other => panic!("expected function item, got {other:?}"),
    };
    let body = function.body.as_ref().expect("body");
    assert!(matches!(body.statements[0].kind, StmtKind::If(_)));
    match &body.statements[0].kind {
        StmtKind::If(if_stmt) => match &if_stmt.then_branch.kind {
            StmtKind::Return(ReturnStmt { value: None, .. }) => {}
            other => panic!("expected ASI return, got {other:?}"),
        },
        _ => unreachable!(),
    }
    assert!(matches!(body.statements[1].kind, StmtKind::Expr { .. }));
    assert!(matches!(
        body.statements[2].kind,
        StmtKind::Return(ReturnStmt {
            value: Some(ReturnValue::Expr(_)),
            ..
        })
    ));

    match &file.items[1] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::While(while_stmt),
            ..
        }) => {
            assert!(matches!(while_stmt.body.kind, StmtKind::Block(_)));
            match &while_stmt.body.kind {
                StmtKind::Block(block) => match &block.statements[0].kind {
                    StmtKind::Break(BreakStmt { label: None, .. }) => {}
                    other => panic!("expected label-less break after newline, got {other:?}"),
                },
                _ => unreachable!(),
            }
        }
        other => panic!("expected while, got {other:?}"),
    }
}

#[test]
fn parses_type_statements_at_statement_level() {
    let file = parse_ok(
        r#"
        type Local = Int;
        export type Exported<T> = Array<T>;
        "#,
    );
    assert_eq!(file.items.len(), 2);
    assert!(matches!(
        &file.items[0],
        ModuleItem::Statement(Statement {
            kind: StmtKind::TypeAlias(TypeAliasStmt {
                is_export: false,
                ..
            }),
            ..
        })
    ));
    assert!(matches!(
        &file.items[1],
        ModuleItem::Statement(Statement {
            kind: StmtKind::TypeAlias(TypeAliasStmt {
                is_export: true,
                ..
            }),
            ..
        })
    ));
}
