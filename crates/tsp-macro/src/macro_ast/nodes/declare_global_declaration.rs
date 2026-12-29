//! `DeclareGlobalDeclaration`: global ambient statement block.

use super::super::core::NodeState;
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::declaration::{render_braced, DeclarationFlags};
use super::statement::{statement_list, statement_list_value, StatementChild};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct DeclareGlobalDeclarationData {
    statements: Vec<StatementChild>,
    flags: DeclarationFlags,
}

impl DeclareGlobalDeclarationData {
    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::DeclareGlobalDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
    ) -> Self {
        Self {
            statements: source_bridge::statements(&syntax.statements, source, module),
            flags: DeclarationFlags::default(),
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = self.flags.render_prefix();
        rendered.push_str("declare global ");
        rendered.push_str(&render_braced(
            &self.statements,
            StatementChild::render,
            " ",
        ));
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        for statement in &mut self.statements {
            statement.detach();
        }
    }
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    read: Some(read),
    write: Some(write),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "DeclareGlobalDeclaration.create";
    check_arity(OPERATION, args, 0, 1)?;
    let statements = statement_list(OPERATION, args.first())?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::DeclareGlobalDeclaration,
        NodeState::DeclareGlobalDeclaration(DeclareGlobalDeclarationData {
            statements,
            flags: DeclarationFlags::default(),
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::DeclareGlobalDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not a declare-global declaration"));
    };
    if let Some(flag) = data.flags.read(member) {
        return Ok(RuntimeValue::Bool(flag));
    }
    match member {
        "statements" => Ok(statement_list_value(&data.statements)),
        _ => Err(node.unsupported(member)),
    }
}

fn write(node: &mut AstNode, member: &str, value: RuntimeValue) -> Result<(), AstError> {
    let operation = node.operation(member);
    let NodeState::DeclareGlobalDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(
            operation,
            "not a declare-global declaration",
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
