//! Contract coverage for `InterfaceMember`.

#[test]
fn abstract_category_preserves_the_inherited_node_contract() {
    super::assert_abstract_node_contract(tsp_macro::macro_ast::AstNodeKind::InterfaceMember);
}
