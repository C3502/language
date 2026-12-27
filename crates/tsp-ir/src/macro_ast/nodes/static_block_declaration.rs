//! `StaticBlockDeclaration`: a class initializer block.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::annotation::{annotation_list_value, annotation_prefix, AnnotationChild};
use super::class_member::ClassMemberData;
use super::statement::BlockChild;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct StaticBlockData {
    pub(in crate::macro_ast) body: BlockChild,
    pub(in crate::macro_ast) annotations: Vec<AnnotationChild>,
}

impl StaticBlockData {
    pub(in crate::macro_ast) fn annotations(&self) -> &[AnnotationChild] {
        &self.annotations
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = annotation_prefix(&self.annotations);
        rendered.push_str("static ");
        rendered.push_str(&self.body.render());
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.body.detach();
        for annotation in &mut self.annotations {
            annotation.detach();
        }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "StaticBlockDeclaration.create";
    check_arity(OPERATION, args, 0, 1)?;
    let body = match args.first() {
        None | Some(RuntimeValue::Undefined) => BlockChild::empty(),
        Some(value) => BlockChild::parse(OPERATION, value)?,
    };
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::StaticBlockDeclaration,
        NodeState::ClassMember(ClassMemberData::StaticBlock(StaticBlockData {
            body,
            annotations: Vec::new(),
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ClassMember(ClassMemberData::StaticBlock(data)) = &node.state else {
        return Err(node.invalid(member, "not a static block declaration"));
    };
    match member {
        "annotations" => Ok(annotation_list_value(&data.annotations)),
        _ => Err(node.unsupported(member)),
    }
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getBody" => (0, 0),
        "setBody" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ClassMember(ClassMemberData::StaticBlock(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a static block declaration",
        ));
    };
    match member {
        "getBody" => Ok(data.body.value()),
        "setBody" => {
            data.body = BlockChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
