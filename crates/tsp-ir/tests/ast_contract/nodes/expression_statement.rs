//! Contract coverage for `ExpressionStatement`.

#[test]
fn unsupported_rows_trap() {
    super::assert_unsupported_rows(tsp_ir::macro_ast::AstNodeKind::ExpressionStatement);
}
