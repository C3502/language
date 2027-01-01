//! Contract coverage for `EffectDeclaration`.

#[test]
fn inherited_node_contract() {
    super::assert_abstract_node_contract(tsp_macro::macro_ast::AstNodeKind::EffectDeclaration);
}
