//! Foundation `Diagnostic`: validated diagnostic data and fluent mutation.

use tsp_diagnostics::Severity;

use super::super::core::{HostState, NodeState};
use super::super::{
    check_arity, AstError, AstFactoryContext, AstNode, AstNodeKind, NodeOperations, RuntimeValue,
    ValueResult,
};

#[derive(Clone, Debug)]
pub(in crate::macro_ast) struct DiagnosticData {
    pub(super) message: String,
    pub(super) severity: Severity,
    pub(super) code: Option<String>,
    pub(super) node: Option<RuntimeValue>,
}

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations {
    invoke: Some(invoke),
    factory: Some(factory),
    ..NodeOperations::UNSUPPORTED
};

fn factory(_context: &mut AstFactoryContext, args: &[RuntimeValue]) -> ValueResult {
    const OPERATION: &str = "Diagnostic.create";
    check_arity(OPERATION, args, 1, 4)?;
    let RuntimeValue::String(message) = &args[0] else {
        return Err(AstError::invalid(OPERATION, "expected String message"));
    };
    let severity = match args.get(1) {
        None | Some(RuntimeValue::Undefined) => Severity::Error,
        Some(value) => parse_severity(OPERATION, value)?,
    };
    let code = optional_code(OPERATION, args.get(2))?;
    let node = optional_node(OPERATION, args.get(3))?;
    Ok(RuntimeValue::ast(AstNode::new(
        AstNodeKind::Diagnostic,
        NodeState::Host(HostState::Diagnostic(DiagnosticData {
            message: message.clone(),
            severity,
            code,
            node,
        })),
    )))
}

fn invoke(
    node: &mut AstNode,
    receiver: &RuntimeValue,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    let operation = node.operation(member);
    let (min, max) = match member {
        "getMessage" | "getSeverity" | "getCode" | "getNode" => (0, 0),
        "setMessage" | "setSeverity" => (1, 1),
        "setCode" | "setNode" => (0, 1),
        _ => return Err(AstError::unsupported(operation)),
    };
    check_arity(&operation, args, min, max)?;
    let NodeState::Host(HostState::Diagnostic(data)) = &mut node.state else {
        return Err(AstError::invalid(operation, "not a diagnostic"));
    };
    match member {
        "getMessage" => return Ok(RuntimeValue::String(data.message.clone())),
        "getSeverity" => {
            return Ok(RuntimeValue::Int(match data.severity {
                Severity::Info => 0,
                Severity::Error => 1,
                Severity::Warning => 2,
            }))
        }
        "getCode" => {
            return Ok(data
                .code
                .clone()
                .map_or(RuntimeValue::Undefined, RuntimeValue::String))
        }
        "getNode" => return Ok(data.node.clone().unwrap_or(RuntimeValue::Undefined)),
        "setMessage" => {
            let RuntimeValue::String(message) = &args[0] else {
                return Err(AstError::invalid(operation, "expected String message"));
            };
            data.message.clone_from(message);
        }
        "setSeverity" => data.severity = parse_severity(&operation, &args[0])?,
        "setCode" => data.code = optional_code(&operation, args.first())?,
        "setNode" => data.node = optional_node(&operation, args.first())?,
        _ => return Err(AstError::unsupported(operation)),
    }
    Ok(receiver.clone())
}

fn parse_severity(operation: &str, value: &RuntimeValue) -> Result<Severity, AstError> {
    match value {
        RuntimeValue::Int(0) => Ok(Severity::Info),
        RuntimeValue::Int(1) => Ok(Severity::Error),
        RuntimeValue::Int(2) => Ok(Severity::Warning),
        _ => Err(AstError::invalid(
            operation,
            "expected DiagnosticSeverity.Info, Error or Warning",
        )),
    }
}

fn optional_code(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<String>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(RuntimeValue::String(value)) => Ok(Some(value.clone())),
        _ => Err(AstError::invalid(
            operation,
            "expected String code or undefined",
        )),
    }
}

fn optional_node(
    operation: &str,
    value: Option<&RuntimeValue>,
) -> Result<Option<RuntimeValue>, AstError> {
    match value {
        None | Some(RuntimeValue::Undefined) => Ok(None),
        Some(value)
            if value.ast_handle().is_some_and(|handle| {
                handle
                    .try_borrow()
                    .is_ok_and(|node| node.kind().is_syntax_node())
            }) =>
        {
            Ok(Some(value.clone()))
        }
        _ => Err(AstError::invalid(
            operation,
            "expected a syntax Node or undefined",
        )),
    }
}
