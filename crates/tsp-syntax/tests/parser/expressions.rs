use super::common::*;

// ----------------------------------------------------------------------
// Expressions and Pratt precedence (4.6)
// ----------------------------------------------------------------------

#[test]
fn pratt_precedence_and_associativity() {
    let expr = only_expr("a + b * c;");
    let (op, left, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::Add);
    assert!(matches!(&left.kind, ExprKind::Ident(ident) if ident.name == "a"));
    let (op, _, _) = binary(right);
    assert_eq!(*op, BinaryOp::Multiply);

    let expr = only_expr("a ** b ** c;");
    let (op, left, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::Exponent);
    assert!(matches!(&left.kind, ExprKind::Ident(_)));
    assert!(matches!(
        &right.kind,
        ExprKind::Binary {
            op: BinaryOp::Exponent,
            ..
        }
    ));

    let expr = only_expr("a - b - c;");
    let (op, left, _) = binary(&expr);
    assert_eq!(*op, BinaryOp::Subtract);
    assert!(matches!(
        &left.kind,
        ExprKind::Binary {
            op: BinaryOp::Subtract,
            ..
        }
    ));

    let expr = only_expr("a = b = c;");
    match &expr.kind {
        ExprKind::Assign {
            op: AssignOp::Assign,
            left,
            right,
        } => {
            assert!(matches!(&left.kind, ExprKind::Ident(_)));
            assert!(matches!(
                &right.kind,
                ExprKind::Assign {
                    op: AssignOp::Assign,
                    ..
                }
            ));
        }
        other => panic!("expected assignment, got {other:?}"),
    }

    let expr = only_expr("a ? b : c ? d : e;");
    match &expr.kind {
        ExprKind::Conditional {
            then_branch,
            else_branch,
            ..
        } => {
            assert!(matches!(&then_branch.kind, ExprKind::Ident(_)));
            assert!(matches!(&else_branch.kind, ExprKind::Conditional { .. }));
        }
        other => panic!("expected conditional, got {other:?}"),
    }

    // Precedence layers: ?? < || < && < | < ^ < & < equality < relational
    // < shift < additive < multiplicative < **.
    let expr = only_expr("a || b ?? c;");
    let (op, left, _) = binary(&expr);
    assert_eq!(*op, BinaryOp::NullishCoalescing);
    assert!(matches!(
        &left.kind,
        ExprKind::Binary {
            op: BinaryOp::LogicalOr,
            ..
        }
    ));

    let expr = only_expr("a ?? b || c;");
    let (op, _, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::NullishCoalescing);
    assert!(matches!(
        &right.kind,
        ExprKind::Binary {
            op: BinaryOp::LogicalOr,
            ..
        }
    ));

    let expr = only_expr("a + b < c * d;");
    let (op, left, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::LessThan);
    assert!(matches!(
        &left.kind,
        ExprKind::Binary {
            op: BinaryOp::Add,
            ..
        }
    ));
    assert!(matches!(
        &right.kind,
        ExprKind::Binary {
            op: BinaryOp::Multiply,
            ..
        }
    ));

    let expr = only_expr("a << b + c;");
    let (op, _, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::ShiftLeft);
    assert!(matches!(
        &right.kind,
        ExprKind::Binary {
            op: BinaryOp::Add,
            ..
        }
    ));

    let expr = only_expr("a & b == c;");
    let (op, _, right) = binary(&expr);
    assert_eq!(*op, BinaryOp::BitwiseAnd);
    assert!(matches!(
        &right.kind,
        ExprKind::Binary {
            op: BinaryOp::Equal,
            ..
        }
    ));
}

#[test]
fn parses_exponentiation_right_associatively_without_diagnostics() {
    let result = parse_raw("2 ** 3 ** 2;");
    assert!(
        !result.diagnostics.has_errors(),
        "unexpected diagnostics:\n{}",
        render_messages(&result)
    );

    let statement = &result.file.items[0];
    let ModuleItem::Statement(statement) = statement else {
        panic!("expected an expression statement");
    };
    let StmtKind::Expr { expr, .. } = &statement.kind else {
        panic!("expected an expression");
    };
    let (op, left, right) = binary(expr);
    assert_eq!(*op, BinaryOp::Exponent);
    assert!(matches!(left.kind, ExprKind::Literal(_)));
    assert!(matches!(
        right.kind,
        ExprKind::Binary {
            op: BinaryOp::Exponent,
            ..
        }
    ));
}

#[test]
fn deeply_right_associative_exponentiation_reports_depth_limit() {
    let source = format!("let x = {};", ["1"; 5_000].join(" ** "));
    let result = parse_raw(&source);

    assert_eq!(
        result
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("E1103"))
            .count(),
        1,
        "expected one E1103 diagnostic, got:\n{}",
        render_messages(&result)
    );
}

#[test]
fn parses_relational_instanceof_and_as() {
    let expr = only_expr("a instanceof T;");
    match &expr.kind {
        ExprKind::InstanceOf { expr, ty } => {
            assert!(matches!(&expr.kind, ExprKind::Ident(_)));
            assert!(matches!(&ty.kind, TypeKind::Reference(_)));
        }
        other => panic!("expected instanceof, got {other:?}"),
    }

    let expr = only_expr("a + b as Array<Int>;");
    match &expr.kind {
        ExprKind::As { expr, ty } => {
            assert!(matches!(
                &expr.kind,
                ExprKind::Binary {
                    op: BinaryOp::Add,
                    ..
                }
            ));
            match &ty.kind {
                TypeKind::Reference(reference) => {
                    assert_eq!(ident_name(&reference.name.parts[0]), "Array");
                    assert_eq!(reference.type_args.len(), 1);
                }
                other => panic!("expected type reference, got {other:?}"),
            }
        }
        other => panic!("expected as expression, got {other:?}"),
    }

    let expr = only_expr("a as T as U;");
    assert!(matches!(&expr.kind, ExprKind::As { .. }));

    // A tighter binary operator directly after `as Type` is not part of the
    // relational grammar layer and must be rejected instead of silently
    // re-associating.
    parse_err("a as T + b;", "expected `;`");
}

#[test]
fn parses_unary_prefix_and_postfix() {
    let expr = only_expr("-!~+a;");
    let mut current = &expr;
    for _ in 0..4 {
        match &current.kind {
            ExprKind::Unary { operand, .. } => current = operand,
            other => panic!("expected unary, got {other:?}"),
        }
    }
    assert!(matches!(current.kind, ExprKind::Ident(_)));
    assert!(matches!(
        only_expr("++a;").kind,
        ExprKind::Update {
            prefix: true,
            op: UpdateOp::Increment,
            ..
        }
    ));
    assert!(matches!(
        only_expr("a--;").kind,
        ExprKind::Update {
            prefix: false,
            op: UpdateOp::Decrement,
            ..
        }
    ));
    assert!(matches!(
        only_expr("await a + b;").kind,
        ExprKind::Binary {
            op: BinaryOp::Add,
            ..
        }
    ));

    // A newline before `++` prevents the postfix form and starts a new
    // statement instead.
    let top_level = parse_ok("a\n++b");
    assert_eq!(top_level.items.len(), 2);

    let file = parse_ok("{ a\n++b }");
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Block(block),
            ..
        }) => {
            assert_eq!(block.statements.len(), 2);
            assert!(matches!(block.statements[0].kind, StmtKind::Expr { .. }));
            assert!(matches!(
                block.statements[1].kind,
                StmtKind::Expr {
                    expr: Expr {
                        kind: ExprKind::Update { prefix: true, .. },
                        ..
                    },
                    ..
                }
            ));
        }
        other => panic!("expected block, got {other:?}"),
    }
}

#[test]
fn parses_postfix_calls_members_and_closures() {
    let expr = only_expr("foo(1) { bar() }");
    match &expr.kind {
        ExprKind::Call {
            args,
            trailing_closure: Some(closure),
            ..
        } => {
            assert_eq!(args.len(), 1);
            assert_eq!(closure.statements.len(), 1);
        }
        other => panic!("expected call with trailing closure, got {other:?}"),
    }

    let expr = only_expr("Column { Text(\"hi\") }.padding(8);");
    match &expr.kind {
        ExprKind::Call { callee, args, .. } => {
            assert_eq!(args.len(), 1);
            match &callee.kind {
                ExprKind::Member {
                    object,
                    property,
                    optional: false,
                } => {
                    assert_eq!(ident_name(property), "padding");
                    assert!(matches!(
                        &object.kind,
                        ExprKind::Call {
                            trailing_closure: Some(_),
                            ..
                        }
                    ));
                }
                other => panic!("expected member call, got {other:?}"),
            }
        }
        other => panic!("expected call, got {other:?}"),
    }

    let expr = only_expr("foo<Int>(1) { }");
    match &expr.kind {
        ExprKind::Call {
            type_args,
            args,
            trailing_closure: Some(_),
            ..
        } => {
            assert_eq!(type_args.len(), 1);
            assert_eq!(args.len(), 1);
        }
        other => panic!("expected generic call, got {other:?}"),
    }

    let expr = only_expr("foo<Int> { }");
    assert!(matches!(
        &expr.kind,
        ExprKind::Call { type_args, args, trailing_closure: Some(_), .. }
            if type_args.len() == 1 && args.is_empty()
    ));

    // A newline before `{` prevents a trailing closure; the block becomes its
    // own statement.
    let file = parse_ok("foo(1)\n{ bar() }");
    assert_eq!(file.items.len(), 2);
    assert!(matches!(
        &file.items[0],
        ModuleItem::Statement(Statement {
            kind: StmtKind::Expr {
                expr: Expr {
                    kind: ExprKind::Call {
                        trailing_closure: None,
                        ..
                    },
                    ..
                },
                ..
            },
            ..
        })
    ));
    assert!(matches!(
        &file.items[1],
        ModuleItem::Statement(Statement {
            kind: StmtKind::Block(_),
            ..
        })
    ));

    let expr = only_expr("a?.b?.[c]?.<Int>(1);");
    match &expr.kind {
        ExprKind::Call {
            callee,
            is_optional,
            type_args,
            ..
        } => {
            assert!(is_optional);
            assert_eq!(type_args.len(), 1);
            match &callee.kind {
                ExprKind::Index { optional: true, .. } => {}
                other => panic!("expected optional index, got {other:?}"),
            }
        }
        other => panic!("expected optional call, got {other:?}"),
    }

    // `<` after an identifier is a comparison unless generic type arguments
    // are followed by a call/template/closure.
    let expr = only_expr("a < b > c;");
    let (op, left, _) = binary(&expr);
    assert_eq!(*op, BinaryOp::GreaterThan);
    assert!(matches!(
        &left.kind,
        ExprKind::Binary {
            op: BinaryOp::LessThan,
            ..
        }
    ));

    let expr = only_expr("new Foo<Int>(1) { init() };");
    match &expr.kind {
        ExprKind::Call {
            is_new,
            type_args,
            args,
            trailing_closure: Some(_),
            ..
        } => {
            assert!(is_new);
            assert_eq!(type_args.len(), 1);
            assert_eq!(args.len(), 1);
        }
        other => panic!("expected new expression, got {other:?}"),
    }
    assert!(matches!(
        only_expr("new Foo;").kind,
        ExprKind::Call { is_new: true, args, .. } if args.is_empty()
    ));
}
