//! Contract coverage for `Type.TypeParameter`.

#[test]
fn unsupported_rows_trap() {
    super::assert_unsupported_rows(tsp_ir::macro_ast::AstNodeKind::TypeTypeParameter);
}
