//! `NamespaceDeclaration`: named statement container.

use super::super::core::NodeState;
use super::super::source_bridge;
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};
use super::declaration::{render_braced, DeclarationFlags};
use super::identifier::IdentifierChild;
use super::statement::{statement_list, statement_list_value, StatementChild};
use tsp_diagnostics::SourceFile;
use tsp_sema::ModuleId;
use tsp_syntax::ast as syntax;

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct NamespaceDeclarationData {
    identifier: IdentifierChild,
    statements: Vec<StatementChild>,
    flags: DeclarationFlags,
}

impl NamespaceDeclarationData {
    pub(in crate::macro_ast) fn from_syntax(
        syntax: &syntax::NamespaceDeclaration,
        source: &SourceFile,
        module: Option<ModuleId>,
        visible_from: usize,
    ) -> Self {
        Self {
            identifier: source_bridge::qualified_identifier(&syntax.name, source, module),
            statements: source_bridge::namespace_items(&syntax.items, source, module, visible_from),
            flags: DeclarationFlags {
                is_exported: syntax.is_export,
                is_default_export: false,
            },
        }
    }

    pub(in crate::macro_ast) fn render(&self) -> String {
        let mut rendered = self.flags.render_prefix();
        rendered.push_str("namespace ");
        rendered.push_str(&self.identifier.render());
        rendered.push(' ');
        rendered.push_str(&render_braced(
            &self.statements,
            StatementChild::render,
            " ",
        ));
        rendered
    }

    pub(in crate::macro_ast) fn detach(&mut self) {
        self.identifier.detach();
        for statement in &mut self.statements {
            statement.detach();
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
    const OPERATION: &str = "NamespaceDeclaration.create";
    check_arity(OPERATION, args, 1, 2)?;
    let identifier = IdentifierChild::parse(OPERATION, &args[0])?;
    let statements = statement_list(OPERATION, args.get(1))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::NamespaceDeclaration,
        NodeState::NamespaceDeclaration(NamespaceDeclarationData {
            identifier,
            statements,
            flags: DeclarationFlags::default(),
        }),
    )))
}

fn read(node: &AstNode, member: &str) -> ValueResult {
    let NodeState::NamespaceDeclaration(data) = &node.state else {
        return Err(node.invalid(member, "not a namespace declaration"));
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
    let NodeState::NamespaceDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a namespace declaration"));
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
        "getIdentifier" => (0, 0),
        "setIdentifier" => (1, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::NamespaceDeclaration(data) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a namespace declaration"));
    };
    match member {
        "getIdentifier" => Ok(data.identifier.value()),
        "setIdentifier" => {
            data.identifier = IdentifierChild::parse(&operation, &args[0])?;
            Ok(receiver.clone())
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
