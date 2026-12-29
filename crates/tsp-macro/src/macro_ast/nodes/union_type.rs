//! `UnionType`: member types combined with `|`.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue, ValueResult,
};
use super::type_node::{children_value, type_list, TypeNodeData};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "UnionType.create";
    check_arity(OPERATION, args, 0, 1)?;
    let types = type_list(OPERATION, args.first())?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::UnionType,
        NodeState::TypeNode(TypeNodeData::Union { types }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::TypeNode(TypeNodeData::Union { types }) = &node.state else {
        return Err(node.invalid(member, "not a union type"));
    };
    match member {
        "types" => Ok(children_value(types.iter().map(|ty| {
            ty.value()
                .ast_handle()
                .expect("a TypeChild always contains an AST handle")
        }))),
        _ => Err(node.unsupported(member)),
    }
}
