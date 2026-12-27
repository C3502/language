//! `ExportDefaultDeclaration`: default-exported expression.

use super::super::core::NodeState;
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::declaration::DeclarationFlags;
use super::type_node::ExpressionChild;
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct ExportDefaultDeclarationData {
    expression: ExpressionChild,
    flags: DeclarationFlags,
}

impl ExportDefaultDeclarationData {
    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::ExportDefaultDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
    ) -> Self {
        Self {
            expression: source_bridge::expression(&syntax.expr, source, module),
            flags: DeclarationFlags {
                is_exported: true,
                is_default_export: true,
            },
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        format!("export default {};", self.expression.render())
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.expression.detach();
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    invoke: Some(invoke),
    factory: Some(factory),
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "ExportDefaultDeclaration.create";
    check_arity(OPERATION, args, 1, 1)?;
    let expression = ExpressionChild::parse(OPERATION, &args[0])?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::ExportDefaultDeclaration,
        NodeState::ExportDefaultDeclaration(ExportDefaultDeclarationData {
            expression,
            flags: DeclarationFlags {
                is_exported: true,
                is_default_export: true,
            },
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::ExportDefaultDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not an export-default declaration"));
    };
    data.flags
        .read(member)
        .map(RuntimeValue::Bool)
        .ok_or_else(|| node.unsupported(member))
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::ExportDefaultDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not an export-default declaration",
        ));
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
        "getExpression" => (0, 0),
        "setExpression" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::ExportDefaultDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not an export-default declaration",
        ));
    };
    match member {
        "getExpression" => Ok(data.expression.value()),
        "setExpression" => {
            data.expression = ExpressionChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
