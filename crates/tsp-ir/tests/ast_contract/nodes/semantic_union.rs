//! Contract coverage for `Type.Union`.

#[test]
fn unsupported_rows_trap() {
    super::assert_unsupported_rows(tsp_ir::macro_ast::AstNodeKind::TypeUnion);
}
