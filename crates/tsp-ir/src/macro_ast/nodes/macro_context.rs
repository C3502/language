//! The `MacroContext` instance provided by the evaluator's expansion host.

use std::borrow::Cow;

use tsp_diagnostics::{Diagnostic, Label};

use super::super::core::NodeState;
use super::super::{
    check_arity, has_context_method, AstError, NodeOperations, RuntimeValue, ValueResult,
};
use crate::MacroHost;

pub(in crate::macro_ast) const OPERATIONS: NodeOperations = NodeOperations::UNSUPPORTED;

pub(crate) fn invoke_host(
    host: &mut MacroHost,
    member: &str,
    args: &[RuntimeValue],
) -> ValueResult {
    if !has_context_method(member) {
        return Err(AstError::undeclared("MacroContext", member));
    }
    let operation = format!("MacroContext.{member}");
    match member {
        "getPlatformTarget" => {
            check_arity(&operation, args, 0, 0)?;
            Ok(RuntimeValue::Int(host.platform_target()))
        }
        "getArchitectureTarget" => {
            check_arity(&operation, args, 0, 0)?;
            Ok(RuntimeValue::Int(host.architecture_target()))
        }
        "report" => {
            check_arity(&operation, args, 1, 1)?;
            let diagnostic = args[0].ast_node();
            let Some(NodeState::Diagnostic(diagnostic)) = diagnostic.map(|node| node.state) else {
                return Err(AstError::invalid(operation, "expected Diagnostic"));
            };
            let span = diagnostic
                .node
                .and_then(|node| node.ast_node())
                .and_then(|node| node.source_span())
                .unwrap_or(host.call_span);
            host.report(Diagnostic {
                severity: diagnostic.severity,
                code: diagnostic.code.map(Cow::Owned),
                labels: vec![Label {
                    span,
                    message: Some(diagnostic.message.clone()),
                    is_primary: true,
                }],
                message: diagnostic.message,
                notes: Vec::new(),
            });
            Ok(RuntimeValue::Undefined)
        }
        _ => Err(AstError::unsupported(operation)),
    }
}
