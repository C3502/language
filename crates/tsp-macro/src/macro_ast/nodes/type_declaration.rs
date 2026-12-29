//! `TypeDeclaration`: type-computation block with optional bound.

use super::super::core::NodeState;
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::declaration::{render_type_parameters, DeclarationFlags};
use super::identifier::IdentifierChild;
use super::statement::{type_parameter_list_value, BlockChild, TypeParameterChild};
use super::type_node::{optional_type, TypeChild};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct TypeDeclarationData {
    identifier: IdentifierChild,
    body: BlockChild,
    bound: Option<TypeChild>,
    type_parameters: Vec<TypeParameterChild>,
    flags: DeclarationFlags,
}

impl TypeDeclarationData {
    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::TypeDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
        _visible_from: usize,
    ) -> Self {
        Self {
            identifier: source_bridge::identifier(&syntax.name, source, module),
            body: source_bridge::type_block_node(&syntax.block, source, module),
            bound: syntax
                .ty
                .as_ref()
                .map(|ty| source_bridge::type_node(ty, source, module)),
            type_parameters: source_bridge::type_parameters(&syntax.type_params, source, module),
            flags: DeclarationFlags {
                is_exported: syntax.is_export,
                is_default_export: false,
            },
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = self.flags.render_prefix();
        rendered.push_str("type ");
        rendered.push_str(&self.identifier.render());
        rendered.push_str(&render_type_parameters(
            &self.type_parameters,
            TypeParameterChild::render,
        ));
        if let Some(bound) = &self.bound {
            rendered.push_str(": ");
            rendered.push_str(&bound.render());
        }
        rendered.push(' ');
        rendered.push_str(&self.body.render());
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.identifier.detach();
        self.body.detach();
        if let Some(bound) = &mut self.bound {
            bound.detach();
        }
        for parameter in &mut self.type_parameters {
            parameter.detach();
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
    const OPERATION: &str = "TypeDeclaration.create";
    check_arity(OPERATION, args, 2, 3)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let body = BlockChild::parse(OPERATION, &args[1])?;
    let bound = optional_type(OPERATION, args.get(2))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::TypeDeclaration,
        NodeState::TypeDeclaration(TypeDeclarationData {
            identifier,
            body,
            bound,
            type_parameters: Vec::new(),
            flags: DeclarationFlags::default(),
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::TypeDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not a type declaration"));
    };
    if let Some(flag) = data.flags.read(member) {
        return Ok(RuntimeValue::Bool(flag));
    }
    match member {
        "typeParameters" => Ok(type_parameter_list_value(&data.type_parameters)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::TypeDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a type declaration"));
    };
    let RuntimeValue::Bool(flag) = value else {
        return Err(AstError::invalid(operation, "expected Boolean"));
    };
    if data.flags.write(member, flag) {
        Ok(())
    } else {
        Err(AstError::unsupported(operation))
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
        "getIdentifier" | "getBound" | "getBody" => (0, 0),
        "setIdentifier" | "setBody" => (1, 1),
        "setBound" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::TypeDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a type declaration"));
    };
    match member {
        "getIdentifier" => Ok(data.identifier.value()),
        "setIdentifier" => {
            data.identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        "getBound" => Ok(data
            .bound
            .as_ref()
            .map_or(RuntimeValue::Undefined, TypeChild::value)),
        "setBound" => {
            data.bound = optional_type(&operation, args.first())?;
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
