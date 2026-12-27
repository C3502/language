//! `GeneratorFunctionExpression`: optional async/type parameters and a block body.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::ExpressionData;
use super::parameter::{parameter_list, parameter_list_value, ParameterChild};
use super::statement::{
    type_parameter_list, type_parameter_list_value, BlockChild, TypeParameterChild,
};
use super::type_node::{optional_bool, optional_type, required_bool, TypeChild};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct GeneratorFunctionData {
    pub(in crate::macro_ast) parameters: Vec<ParameterChild>,
    pub(in crate::macro_ast) body: BlockChild,
    pub(in crate::macro_ast) type_parameters: Vec<TypeParameterChild>,
    pub(in crate::macro_ast) return_type: Option<TypeChild>,
    pub(in crate::macro_ast) is_async: bool,
}

impl GeneratorFunctionData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = String::new();
        if self.is_async {
            rendered.push_str("async ");
        }
        rendered.push_str("function*");
        if !self.type_parameters.is_empty() {
            rendered.push_str(" <");
            rendered.push_str(
                &self
                    .type_parameters
                    .iter()
                    .map(TypeParameterChild::render)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            rendered.push('>');
        } else {
            rendered.push(' ');
        }
        rendered.push('(');
        rendered.push_str(
            &self
                .parameters
                .iter()
                .map(ParameterChild::render)
                .collect::<Vec<_>>()
                .join(", "),
        );
        rendered.push(')');
        if let Some(return_type) = &self.return_type {
            rendered.push_str(": ");
            rendered.push_str(&return_type.render());
        }
        rendered.push(' ');
        rendered.push_str(&self.body.render());
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        for parameter in &mut self.parameters {
            parameter.detach();
        }
        self.body.detach();
        for parameter in &mut self.type_parameters {
            parameter.detach();
        }
        if let Some(return_type) = &mut self.return_type {
            return_type.detach();
        }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "GeneratorFunctionExpression.create";
    check_arity(OPERATION, args, 0, 4)?;
    let parameters = parameter_list(OPERATION, args.first())?;
    let body = match args.get(1) {
        None | Some(RuntimeValue::Undefined) => BlockChild::empty(),
        Some(value) => BlockChild::parse(OPERATION, value)?,
    };
    let type_parameters = type_parameter_list(OPERATION, args.get(2))?;
    let is_async = optional_bool(OPERATION, "isAsync", args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::GeneratorFunctionExpression,
        NodeState::Expression(ExpressionData::GeneratorFunction(GeneratorFunctionData {
            parameters,
            body,
            type_parameters,
            return_type: None,
            is_async,
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::GeneratorFunction(data)) = &node.state else {
        return Err(node.invalid(member, "not a generator function expression"));
    };
    match member {
        "isAsync" => Ok(RuntimeValue::Bool(data.is_async)),
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        "parameters" => Ok(parameter_list_value(&data.parameters)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Expression(ExpressionData::GeneratorFunction(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a generator function expression",
        ));
    };
    match member {
        "isAsync" => {
            data.is_async = required_bool(&operation, "isAsync", &value)?;
            Ok(())
        }
        _ => Err(AstError::unsupported(operation)),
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
        "getReturnType" | "getBody" => (0, 0),
        "setReturnType" => (0, 1),
        "setBody" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Expression(ExpressionData::GeneratorFunction(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a generator function expression",
        ));
    };
    match member {
        "getReturnType" => Ok(data
            .return_type
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setReturnType" => {
            data.return_type = optional_type(&operation, args.first())?;
            Ok(receiver.clone())
        }
        "getBody" => Ok(data.body.value()),
        "setBody" => {
            data.body = BlockChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
