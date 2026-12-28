//! Shared helpers for the recursive-descent + Pratt parser tests.
//!
//! The behavior-focused test modules import these helpers through `super::common`.

pub(crate) use tsp_diagnostics::SourceId;
pub(crate) use tsp_syntax::ast::*;
pub(crate) use tsp_syntax::{parse, parse_declaration, ParseResult};

pub(crate) const SOURCE: SourceId = SourceId(0);

pub(crate) fn parse_raw(source: &str) -> ParseResult {
    parse(SOURCE, source)
}

pub(crate) fn parse_declaration_raw(source: &str) -> ParseResult {
    parse_declaration(SOURCE, source)
}

pub(crate) fn render_messages(result: &ParseResult) -> String {
    result
        .diagnostics
        .iter()
        .map(|diagnostic| diagnostic.message.as_str())
        .collect::<Vec<_>>()
        .join("\n")
}

pub(crate) fn parse_ok(source: &str) -> SourceFile {
    let result = parse_raw(source);
    assert!(
        !result.diagnostics.has_errors(),
        "unexpected diagnostics for {source:?}:\n{}",
        render_messages(&result)
    );
    assert_spans_within(&result.file, source.len());
    result.file
}

pub(crate) fn parse_declaration_ok(source: &str) -> SourceFile {
    let result = parse_declaration_raw(source);
    assert!(
        !result.diagnostics.has_errors(),
        "unexpected diagnostics for {source:?}:\n{}",
        render_messages(&result)
    );
    assert_spans_within(&result.file, source.len());
    result.file
}

pub(crate) fn parse_err(source: &str, needle: &str) -> ParseResult {
    let result = parse_raw(source);
    assert!(
        result.diagnostics.has_errors(),
        "expected diagnostics for {source:?}, but parsing succeeded"
    );
    let messages = render_messages(&result);
    assert!(
        messages.contains(needle),
        "expected a diagnostic containing {needle:?} for {source:?}, got:\n{messages}"
    );
    result
}

pub(crate) fn parse_err_any(source: &str) -> ParseResult {
    let result = parse_raw(source);
    assert!(
        result.diagnostics.has_errors(),
        "expected diagnostics for {source:?}, but parsing succeeded"
    );
    result
}

pub(crate) fn assert_spans_within(file: &SourceFile, len: usize) {
    assert_eq!(file.source, SOURCE);
    assert!(file.span.start <= file.span.end);
    assert!(file.span.end as usize <= len);
    for item in &file.items {
        if let ModuleItem::Statement(statement) = item {
            assert_eq!(statement.span.source, SOURCE);
            assert!(statement.span.start <= statement.span.end);
            assert!(statement.span.end as usize <= len);
        }
    }
}

pub(crate) fn only_statement(source: &str) -> Statement {
    let mut file = parse_ok(source);
    assert_eq!(
        file.items.len(),
        1,
        "expected one statement in {source:?}, got {}",
        file.items.len()
    );
    match file.items.remove(0) {
        ModuleItem::Statement(statement) => statement,
        other => panic!("expected a statement, got {other:?}"),
    }
}

pub(crate) fn only_expr(source: &str) -> Expr {
    let statement = only_statement(source);
    match statement.kind {
        StmtKind::Expr { expr, .. } => expr,
        other => panic!("expected an expression statement, got {other:?}"),
    }
}

pub(crate) fn ident_name(ident: &Ident) -> &str {
    ident.name.as_str()
}

pub(crate) fn binary(expr: &Expr) -> (&BinaryOp, &Expr, &Expr) {
    match &expr.kind {
        ExprKind::Binary { op, left, right } => (op, left, right),
        other => panic!("expected binary expression, got {other:?}"),
    }
}
