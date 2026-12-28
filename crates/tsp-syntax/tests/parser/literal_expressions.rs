use super::common::*;

#[test]
fn parses_literals_arrays_regex_and_templates() {
    let expr = only_expr("[1, , 3, ...rest];");
    match &expr.kind {
        ExprKind::Array(elements) => {
            assert_eq!(elements.len(), 4);
            assert!(elements[0].is_some());
            assert!(elements[1].is_none());
            assert!(elements[2].is_some());
            assert!(elements[3]
                .as_ref()
                .is_some_and(|element| element.is_spread));
        }
        other => panic!("expected array literal, got {other:?}"),
    }

    let file = parse_ok(
        r#"
        let pattern = /ab+c/gi;
        let className = /[/]/;
        let divided = a / b / c;
        a /= 2;
        "#,
    );
    match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(v),
            ..
        }) => match &v.default.as_ref().expect("default").kind {
            ExprKind::Literal(Literal {
                kind: LiteralKind::RegExp { pattern, flags },
                ..
            }) => {
                assert_eq!(pattern, "ab+c");
                assert_eq!(flags, "gi");
            }
            other => panic!("expected regex literal, got {other:?}"),
        },
        other => panic!("expected variable, got {other:?}"),
    }
    match &file.items[1] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(v),
            ..
        }) => {
            assert!(matches!(
                &v.default.as_ref().expect("default").kind,
                ExprKind::Literal(Literal {
                    kind: LiteralKind::RegExp { .. },
                    ..
                })
            ));
        }
        other => panic!("expected variable, got {other:?}"),
    }
    match &file.items[2] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(v),
            ..
        }) => {
            let expr = v.default.as_ref().expect("default");
            let (op, left, _) = binary(expr);
            assert_eq!(*op, BinaryOp::Divide);
            assert!(matches!(
                &left.kind,
                ExprKind::Binary {
                    op: BinaryOp::Divide,
                    ..
                }
            ));
        }
        other => panic!("expected variable, got {other:?}"),
    }
    assert!(matches!(
        &file.items[3],
        ModuleItem::Statement(Statement {
            kind: StmtKind::Expr {
                expr: Expr {
                    kind: ExprKind::Assign {
                        op: AssignOp::DivideAssign,
                        ..
                    },
                    ..
                },
                ..
            },
            ..
        })
    ));

    let template = only_expr("`a${1}b${2}c`;");
    match &template.kind {
        ExprKind::Template(template) => {
            assert!(template.tag.is_none());
            assert_eq!(template.parts.len(), 5);
            assert!(matches!(template.parts[1], TemplatePart::Interpolation(_)));
        }
        other => panic!("expected template, got {other:?}"),
    }

    let template = only_expr("tag<Int>`hello ${name} world`;");
    match &template.kind {
        ExprKind::Template(template) => {
            assert!(template.tag.is_some());
            assert_eq!(template.type_args.len(), 1);
            assert_eq!(template.parts.len(), 3);
            match &template.parts[1] {
                TemplatePart::Interpolation(interpolation) => {
                    assert!(!interpolation.is_spread);
                    assert!(matches!(interpolation.expr.kind, ExprKind::Ident(_)));
                }
                other => panic!("expected interpolation, got {other:?}"),
            }
        }
        other => panic!("expected tagged template, got {other:?}"),
    }

    // Literals of every kind.
    for (source, expected_kind) in [
        ("0x2a;", "int"),
        ("1.5e3;", "float"),
        ("\"text\";", "string"),
        ("true;", "bool"),
        ("null;", "null"),
        ("undefined;", "undefined"),
    ] {
        let expr = only_expr(source);
        match (&expr.kind, expected_kind) {
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::Int(_),
                    ..
                }),
                "int",
            ) => {}
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::Float(_),
                    ..
                }),
                "float",
            ) => {}
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::String(_),
                    ..
                }),
                "string",
            ) => {}
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::Boolean(_),
                    ..
                }),
                "bool",
            ) => {}
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::Null,
                    ..
                }),
                "null",
            ) => {}
            (
                ExprKind::Literal(Literal {
                    kind: LiteralKind::Undefined,
                    ..
                }),
                "undefined",
            ) => {}
            other => panic!("unexpected literal {other:?} for {expected_kind}"),
        }
    }
}

#[test]
fn parses_arrow_functions_and_generators() {
    let arrow = only_expr("x => x + 1;");
    match &arrow.kind {
        ExprKind::ArrowFunction(arrow) => {
            assert!(!arrow.is_async);
            assert!(matches!(arrow.params, ArrowFnParams::Ident(_)));
            assert!(matches!(arrow.body, ArrowBody::Expr(_)));
        }
        other => panic!("expected arrow, got {other:?}"),
    }

    let arrow = only_expr("async x => await x;");
    match &arrow.kind {
        ExprKind::ArrowFunction(arrow) => {
            assert!(arrow.is_async);
            assert!(matches!(arrow.body, ArrowBody::Expr(_)));
        }
        other => panic!("expected async arrow, got {other:?}"),
    }

    let arrow = only_expr("(x: Int, y: Int): Int => x + y;");
    match &arrow.kind {
        ExprKind::ArrowFunction(arrow) => {
            assert!(arrow.return_type.is_some());
            match &arrow.params {
                ArrowFnParams::List { params, .. } => assert_eq!(params.len(), 2),
                other => panic!("expected parameter list, got {other:?}"),
            }
        }
        other => panic!("expected arrow, got {other:?}"),
    }

    let arrow = only_expr("<T>(x: T) => x;");
    match &arrow.kind {
        ExprKind::ArrowFunction(arrow) => match &arrow.params {
            ArrowFnParams::List { type_params, .. } => assert_eq!(type_params.len(), 1),
            other => panic!("expected parameter list, got {other:?}"),
        },
        other => panic!("expected arrow, got {other:?}"),
    }

    let arrow = only_expr("x => { return x; };");
    assert!(matches!(
        &arrow.kind,
        ExprKind::ArrowFunction(ArrowFnExpr {
            body: ArrowBody::Block(_),
            ..
        })
    ));

    let generator = only_expr("async function* <T>(x: T): T { yield x; };");
    match &generator.kind {
        ExprKind::GeneratorFunction(generator) => {
            assert!(generator.is_async);
            assert_eq!(generator.type_params.len(), 1);
            assert!(generator.return_type.is_some());
        }
        other => panic!("expected generator function expression, got {other:?}"),
    }

    // Newline between parameters and `=>` is rejected by the
    // `[no LineTerminator here]` rule.
    parse_err_any("let f = (x)\n=> x;");
}

#[test]
fn parses_match_expressions_and_patterns() {
    let file = parse_ok(
        r#"
        let out = match (value) {
          0 => "zero",
          -1 => "minus one",
          1 if (flag) => "one",
          _ => { let x = value; x },
          (n: Int) => n,
          (let m: Int) => m,
          (1 || 2) => "or",
          ((x: Int) || (x: String)) => "typed or",
          [a, , ...rest] => "array",
          Color.Red => "enum constant",
          Result.Ok(v) => v,
          Ok(v) => v,
          NaN => 0,
          Infinity => 1,
          -Infinity => 2,
          "text" => 3,
          true => 4,
          null => 5,
          undefined => 6,
          Named => 7
        };
        "#,
    );
    let variable = match &file.items[0] {
        ModuleItem::Statement(Statement {
            kind: StmtKind::Variable(variable),
            ..
        }) => variable,
        other => panic!("expected variable, got {other:?}"),
    };
    let expr = variable.default.as_ref().expect("default");
    let match_expr = match &expr.kind {
        ExprKind::Match(match_expr) => match_expr,
        other => panic!("expected match expression, got {other:?}"),
    };
    assert_eq!(match_expr.arms.len(), 20);
    assert!(match_expr.arms[2].guard.is_some());
    assert!(matches!(match_expr.arms[3].body, MatchArmBody::Block(_)));
    assert!(matches!(
        match_expr.arms[0].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        match_expr.arms[1].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        &match_expr.arms[4].pattern.kind,
        PatternKind::Type { is_mutable: false, name, .. } if ident_name(name) == "n"
    ));
    assert!(matches!(
        &match_expr.arms[5].pattern.kind,
        PatternKind::Type { is_mutable: true, name, .. } if ident_name(name) == "m"
    ));
    assert!(matches!(
        &match_expr.arms[6].pattern.kind,
        PatternKind::Or(elements) if elements.len() == 2
    ));
    assert!(matches!(
        &match_expr.arms[7].pattern.kind,
        PatternKind::Or(elements) if elements.len() == 2
    ));
    match &match_expr.arms[8].pattern.kind {
        PatternKind::Array { elements, rest } => {
            assert_eq!(elements.len(), 2);
            assert!(elements[0].is_some());
            assert!(elements[1].is_none());
            assert!(rest.is_some());
        }
        other => panic!("expected array pattern, got {other:?}"),
    }
    match &match_expr.arms[9].pattern.kind {
        PatternKind::Enum { path, args } => {
            assert_eq!(path.parts.len(), 2);
            assert!(args.is_none());
        }
        other => panic!("expected enum pattern, got {other:?}"),
    }
    match &match_expr.arms[10].pattern.kind {
        PatternKind::Enum { path, args } => {
            assert_eq!(path.parts.len(), 2);
            assert_eq!(args.as_ref().map(Vec::len), Some(1));
        }
        other => panic!("expected tagged enum pattern, got {other:?}"),
    }
    match &match_expr.arms[11].pattern.kind {
        PatternKind::Enum { path, args } => {
            assert_eq!(path.parts.len(), 1);
            assert_eq!(args.as_ref().map(Vec::len), Some(1));
        }
        other => panic!("expected tagged enum pattern, got {other:?}"),
    }
    assert!(matches!(
        match_expr.arms[12].pattern.kind,
        PatternKind::FloatConstant(FloatConstant::NaN)
    ));
    assert!(matches!(
        match_expr.arms[13].pattern.kind,
        PatternKind::FloatConstant(FloatConstant::Infinity)
    ));
    assert!(matches!(
        match_expr.arms[14].pattern.kind,
        PatternKind::FloatConstant(FloatConstant::NegInfinity)
    ));
    assert!(matches!(
        match_expr.arms[15].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        match_expr.arms[16].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        match_expr.arms[17].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        match_expr.arms[18].pattern.kind,
        PatternKind::Literal(_)
    ));
    assert!(matches!(
        match_expr.arms[19].pattern.kind,
        PatternKind::Ident {
            is_mutable: false,
            ..
        }
    ));
}

#[test]
fn recovers_enum_pattern_after_bare_dot_without_cascading_parser_errors() {
    let file = parse_ok(
        r#"
        let out = match (value) {
          ArchitectureTarget. => "target",
          _ => "other"
        };
        "#,
    );
    let statement = match &file.items[0] {
        ModuleItem::Statement(statement) => statement,
        other => panic!("expected statement, got {other:?}"),
    };
    let StmtKind::Variable(variable) = &statement.kind else {
        panic!("expected variable statement");
    };
    let Some(expr) = variable.default.as_ref() else {
        panic!("expected match initializer");
    };
    let ExprKind::Match(match_expr) = &expr.kind else {
        panic!("expected match initializer");
    };
    let PatternKind::Enum { path, args } = &match_expr.arms[0].pattern.kind else {
        panic!("expected enum pattern");
    };
    assert!(args.is_none());
    assert_eq!(path.parts.len(), 2);
    assert!(path.parts[1].name.is_empty());
    assert!(path.parts[1].span.is_empty());
}

#[test]
fn parses_import_expression_and_quote() {
    let expr = only_expr("import(\"./module\");");
    assert!(matches!(
        expr.kind,
        ExprKind::Import(ref source) if source == "\"./module\""
    ));
    parse_ok("namespace N { import(\"./module\"); }");

    let expr = only_expr(
        r#"
        quote {
          let x = 1;
          if (x) { foo(); }
          ${name}
          ${...rest}
        }
        "#,
    );
    match &expr.kind {
        ExprKind::Quote(quote) => {
            let raw_count = quote
                .parts
                .iter()
                .filter(|part| matches!(part, QuotePart::Raw(_)))
                .count();
            let interpolations: Vec<_> = quote
                .parts
                .iter()
                .filter_map(|part| match part {
                    QuotePart::Interpolation(interpolation) => Some(interpolation),
                    QuotePart::Raw(_) => None,
                })
                .collect();
            assert!(raw_count >= 1);
            assert_eq!(interpolations.len(), 2);
            assert!(!interpolations[0].is_spread);
            assert!(matches!(interpolations[0].expr.kind, ExprKind::Ident(_)));
            assert!(interpolations[1].is_spread);
            assert!(matches!(interpolations[1].expr.kind, ExprKind::Ident(_)));
        }
        other => panic!("expected quote expression, got {other:?}"),
    }
}

#[test]
fn parses_match_expression_with_only_wildcard_and_empty_arms() {
    let expr = only_expr("match (x) { };");
    match &expr.kind {
        ExprKind::Match(match_expr) => assert!(match_expr.arms.is_empty()),
        other => panic!("expected match, got {other:?}"),
    }
    let expr = only_expr("match (x) { _ => 1 };");
    assert!(matches!(
        &expr.kind,
        ExprKind::Match(MatchExpr { arms, .. })
            if arms.len() == 1 && matches!(arms[0].pattern.kind, PatternKind::Wildcard)
    ));
}
