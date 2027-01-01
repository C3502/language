//! Contract coverage for `EffectCatchPattern`.

#[test]
fn inherited_node_contract() {
    super::assert_abstract_node_contract(tsp_macro::macro_ast::AstNodeKind::EffectCatchPattern);
}
