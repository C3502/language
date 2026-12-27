//! Contract coverage for `Declaration`.

#[test]
fn unsupported_rows_trap() {
    super::assert_unsupported_rows(tsp_ir::macro_ast::AstNodeKind::Declaration);
}
