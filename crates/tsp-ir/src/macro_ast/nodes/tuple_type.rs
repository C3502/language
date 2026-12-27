//! `TupleType`: ordered tuple elements, optionally readonly.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::type_node::{
    children_value, optional_bool, required_bool, tuple_element_list, TypeNodeData,
};

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "TupleType.create";
    check_arity(OPERATION, args, 0, 2)?;
    let elements = tuple_element_list(OPERATION, args.first())?;
    let is_readonly = optional_bool(OPERATION, "isReadonly", args.get(1))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TupleType,
        NodeState::TypeNode(TypeNodeData::Tuple {
            elements,
            is_readonly,
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::TypeNode(TypeNodeData::Tuple {
        elements,
        is_readonly,
    }) = &node.state
    else {
        return Err(node.invalid(member, "not a tuple type"));
    };
    match member {
        "elements" => Ok(children_value(elements.iter().map(|element| {
            element
                .value()
                .ast_handle()
                .expect("a TupleElementChild always contains an AST handle")
        }))),
        "isReadonly" => Ok(RuntimeValue::Bool(*is_readonly)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::TypeNode(TypeNodeData::Tuple { is_readonly, .. }) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a tuple type"));
    };
    match member {
        "isReadonly" => {
            *is_readonly = required_bool(&operation, "isReadonly", &value)?;
            Ok(())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
