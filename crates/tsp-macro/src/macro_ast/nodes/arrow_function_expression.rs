//! `ArrowFunctionExpression`: optional async/type parameters and expression or block body.

use super::super::core::NodeState;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::expression::ExpressionData;
use super::parameter::{parameter_list, parameter_list_value, ParameterChild};
use super::statement::{
    type_parameter_list, type_parameter_list_value, BlockChild, ExpressionOrBlockChild,
    TypeParameterChild,
};
use super::type_node::{
    children_value, optional_bool, optional_type, render_with_effects, required_bool, type_list,
    TypeChild,
};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ArrowFunctionData {
    pub(in crate::macro_ast) parameters: Vec<ParameterChild>,
    pub(in crate::macro_ast) body: ExpressionOrBlockChild,
    pub(in crate::macro_ast) type_parameters: Vec<TypeParameterChild>,
    pub(in crate::macro_ast) return_type: Option<TypeChild>,
    pub(in crate::macro_ast) with_effects: Vec<TypeChild>,
    pub(in crate::macro_ast) is_async: bool,
    /// Parser-only spelling for the `x => x` form. The public AST exposes a
    /// parameter list, so factories and edits use the canonical `(x) => x`
    /// form; source bridging keeps this bit to preserve the parser's
    /// `ArrowFnParams::Ident` variant during a deep round trip.
    pub(in crate::macro_ast) is_single_identifier: bool,
}

impl ArrowFunctionData {
    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = String::new();
        if self.is_async {
            rendered.push_str("async ");
        }
        if !self.type_parameters.is_empty() {
            rendered.push('<');
            rendered.push_str(
                &self
                    .type_parameters
                    .iter()
                    .map(TypeParameterChild::render)
                    .collect::<Vec<_>>()
                    .join(", "),
            );
            rendered.push('>');
        }
        if self.is_single_identifier && self.parameters.len() == 1 {
            rendered.push_str(&self.parameters[0].render());
        } else {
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
        }
        if let Some(return_type) = &self.return_type {
            rendered.push_str(": ");
            rendered.push_str(&return_type.render());
        }
        rendered.push_str(&render_with_effects(&self.with_effects));
        rendered.push_str(" => ");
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
        for effect in &mut self.with_effects {
            effect.detach();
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
    const OPERATION: &str = "ArrowFunctionExpression.create";
    check_arity(OPERATION, args, 0, 5)?;
    let parameters = parameter_list(OPERATION, args.first())?;
    let body = match args.get(1) {
        None | Some(RuntimeValue::Undefined) => ExpressionOrBlockChild::Block(BlockChild::empty()),
        Some(value) => ExpressionOrBlockChild::parse(OPERATION, value)?,
    };
    let type_parameters = type_parameter_list(OPERATION, args.get(2))?;
    let is_async = optional_bool(OPERATION, "isAsync", args.get(3))?;
    let with_effects = type_list(OPERATION, args.get(4))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ArrowFunctionExpression,
        NodeState::Expression(ExpressionData::ArrowFunction(ArrowFunctionData {
            parameters,
            body,
            type_parameters,
            return_type: None,
            with_effects,
            is_async,
            is_single_identifier: false,
        })),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::Expression(ExpressionData::ArrowFunction(data)) = &node.state else {
        return Err(node.invalid(member, "not an arrow function expression"));
    };
    match member {
        "isAsync" => Ok(RuntimeValue::Bool(data.is_async)),
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        "parameters" => Ok(parameter_list_value(&data.parameters)),
        "withEffects" => Ok(children_value(
            data.with_effects.iter().map(TypeChild::handle),
        )),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::Expression(ExpressionData::ArrowFunction(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not an arrow function expression",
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
    let NodeState::Expression(ExpressionData::ArrowFunction(data)) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not an arrow function expression",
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
            data.body = ExpressionOrBlockChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
