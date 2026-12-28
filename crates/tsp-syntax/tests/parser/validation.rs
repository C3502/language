use super::common::*;

// ----------------------------------------------------------------------
// Modifier validation, declaration files, and nesting depth
// ----------------------------------------------------------------------

fn assert_all_codes_e1xxx(result: &ParseResult, context: &str) {
    let diagnostics: Vec<_> = result.diagnostics.iter().collect();
    assert!(
        !diagnostics.is_empty(),
        "expected diagnostics for {context}"
    );
    for diagnostic in diagnostics {
        let code = diagnostic
            .code
            .as_deref()
            .unwrap_or_else(|| panic!("missing code for {context}: {diagnostic:?}"));
        assert!(
            code.starts_with("E1"),
            "expected E1xxx code for {context}, got {code}"
        );
    }
}

#[test]
fn rejects_readonly_get_and_set_accessors() {
    let getter = parse_err(
        "class C { readonly get x(): Int { return 1; } }",
        "class accessors cannot be readonly",
    );
    assert!(getter
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1101")));

    let setter = parse_err(
        "class C { readonly set x(value: Int) { } }",
        "class accessors cannot be readonly",
    );
    assert!(setter
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1101")));
}

#[test]
fn interface_default_requires_declaration_file() {
    for source in [
        "interface I { default m(): Int; }",
        "interface I { default get x(): Int; }",
        "interface I { default set x(value: Int); }",
        "interface I { default m(): Int { return 1; } }",
    ] {
        let result = parse_raw(source);
        let diagnostics: Vec<_> = result.diagnostics.iter().collect();
        assert!(
            diagnostics
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E1102")
                    && diagnostic.message.contains("declaration")),
            "expected E1102 for {source:?}, got {diagnostics:?}"
        );
    }

    for source in [
        "interface I { default m(): Int; }",
        "interface I { default get x(): Int; }",
        "interface I { default set x(value: Int); }",
        "interface I { default m(): Int { return 1; } }",
    ] {
        let result = parse_declaration_raw(source);
        assert!(
            !result.diagnostics.has_errors(),
            "declaration file should accept {source:?}: {}",
            render_messages(&result)
        );
    }
}

#[test]
fn normal_source_interface_default_implied_by_body() {
    let file = parse_ok(
        r#"
interface I {
  withBody(): Int { return 1; }
  withoutBody(): Int;
  get value(): Int { return 1; }
  get abstractValue(): Int;
}
"#,
    );
    let ModuleItem::Statement(Statement {
        kind: StmtKind::Decl(declaration),
        ..
    }) = &file.items[0]
    else {
        panic!("expected interface declaration");
    };
    let Declaration::Interface(interface) = declaration.as_ref() else {
        panic!("expected interface declaration");
    };
    let defaults: Vec<bool> = interface
        .members
        .iter()
        .map(|member| match member {
            InterfaceMember::Method { is_default, .. }
            | InterfaceMember::Getter { is_default, .. }
            | InterfaceMember::Setter { is_default, .. } => *is_default,
            _ => panic!("unexpected interface member"),
        })
        .collect();
    assert_eq!(defaults, vec![true, false, true, false]);
}

#[test]
fn deeply_nested_parenthesized_expressions_report_depth_limit() {
    let depth = 500;
    let source = format!("let x = {}1{};", "(".repeat(depth), ")".repeat(depth));
    let result = parse_raw(&source);
    let diagnostics: Vec<_> = result.diagnostics.iter().collect();
    assert_eq!(
        diagnostics.len(),
        1,
        "expected a single nesting diagnostic, got {diagnostics:?}"
    );
    assert_eq!(diagnostics[0].code.as_deref(), Some("E1103"));
    assert!(diagnostics[0].message.contains("nesting depth"));

    let deeper = format!("let x = {}1{};", "(".repeat(5_000), ")".repeat(5_000));
    let result = parse_raw(&deeper);
    assert_eq!(
        result
            .diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("E1103"))
            .count(),
        1
    );
}

#[test]
fn deeply_nested_unary_expressions_report_depth_limit() {
    let source = format!("let x = {}1;", "!".repeat(5_000));
    let result = parse_raw(&source);
    assert!(result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1103")));
}

#[test]
fn deeply_nested_types_report_depth_limit() {
    let source = format!("let x: {}Int{};", "(".repeat(5_000), ")".repeat(5_000));
    let result = parse_raw(&source);
    assert!(result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1103")));
}

#[test]
fn deeply_nested_blocks_report_depth_limit() {
    let source = format!("{}{}", "{".repeat(5_000), "}".repeat(5_000));
    let result = parse_raw(&source);
    assert!(result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1103")));
}

#[test]
fn deeply_nested_patterns_report_depth_limit() {
    let source = format!(
        "match (x) {{ {}1{} => 1 }};",
        "[".repeat(5_000),
        "]".repeat(5_000)
    );
    let result = parse_raw(&source);
    assert!(result
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E1103")));
}

#[test]
fn every_parser_diagnostic_carries_an_e1xxx_code() {
    let cases = [
        "let x = ;",
        "class C { readonly get x(): Int { return 1; } }",
        "interface I { default m(): Int; }",
        "interface I { default x: Int; }",
        "type T = Array<>;",
        "let x = { a: 1 };",
        "let x = 1 +;",
        "function f( { }",
        "import { from;",
        "let x = /bad;",
        "let x = 1 2;",
        "if (x) {",
    ];
    for case in cases {
        let result = parse_raw(case);
        assert_all_codes_e1xxx(&result, case);
    }
}

#[test]
fn parenthesized_arrows_do_not_commit_outer_parameter_speculation() {
    for source in [
        "(() => 41)",
        "((x: Int) => x)",
        "((x) => x)",
        "((x => x))",
        "(async () => 42)",
    ] {
        let mut expr = only_expr(source);
        let ExprKind::Paren(inner) = expr.kind else {
            panic!("expected outer parentheses: {source}")
        };
        expr = *inner;
        while let ExprKind::Paren(inner) = expr.kind {
            expr = *inner;
        }
        assert!(matches!(expr.kind, ExprKind::ArrowFunction(_)), "{source}");
    }
    for source in [
        "(() => 42)()",
        "((x: Int) => x + 1)(41)",
        "((a: Int, b: Int): Int => a + b)(1, 2)",
        "(async () => 42)()",
    ] {
        let ExprKind::Call { callee, .. } = only_expr(source).kind else {
            panic!("expected call: {source}")
        };
        assert!(
            matches!(callee.kind, ExprKind::Paren(inner) if matches!(inner.kind, ExprKind::ArrowFunction(_))),
            "{source}"
        );
    }
    for source in ["(1 + 2)", "((1))"] {
        assert!(
            matches!(only_expr(source).kind, ExprKind::Paren(_)),
            "{source}"
        );
    }
    parse_err_any("(x: Int) =>");
    parse_err_any("(a, b)");
}
