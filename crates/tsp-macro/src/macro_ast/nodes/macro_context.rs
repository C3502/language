//! The `MacroContext` instance provided by the evaluator's expansion host.

use std::borrow::Cow;

use tsp_diagnostics::{Diagnostic, Label};

use super::super::core::{HostState, NodeState};
use super::super::{
    check_arity, has_context_method, AstError, NodeOperations, RuntimeValue, ValueResult,
};
use super::{source_file, type_checker};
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
        "getTypeChecker" => {
            check_arity(&operation, args, 0, 0)?;
            let snapshot = host.type_checker().ok_or_else(|| {
                AstError::invalid(
                    &operation,
                    "semantic type-checker snapshot is unavailable in this macro host",
                )
            })?;
            Ok(type_checker::value(snapshot))
        }
        "getSourceFile" => {
            check_arity(&operation, args, 0, 0)?;
            let snapshot = host.source_file().ok_or_else(|| {
                AstError::invalid(
                    &operation,
                    "source file snapshot is unavailable in this macro host",
                )
            })?;
            Ok(source_file::value(snapshot))
        }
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
            let Some(NodeState::Host(HostState::Diagnostic(diagnostic))) =
                diagnostic.map(|node| node.state)
            else {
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

#[cfg(test)]
mod tests {
    use tsp_diagnostics::{SourceId, Span};
    use tsp_sema::CompilationTarget;

    use super::*;

    #[test]
    fn get_source_file_rejects_arguments_before_checking_host_state() {
        let mut host = MacroHost::new(CompilationTarget::host(), Span::new(SourceId(0), 0, 0));
        assert_eq!(
            invoke_host(&mut host, "getSourceFile", &[RuntimeValue::Int(1)]),
            Err(AstError::invalid(
                "MacroContext.getSourceFile",
                "expected 0 argument(s), got 1",
            ))
        );
    }

    #[test]
    fn get_type_checker_reports_a_missing_legacy_snapshot() {
        let mut host = MacroHost::new(CompilationTarget::host(), Span::new(SourceId(0), 0, 0));
        assert_eq!(
            invoke_host(&mut host, "getTypeChecker", &[]),
            Err(AstError::invalid(
                "MacroContext.getTypeChecker",
                "semantic type-checker snapshot is unavailable in this macro host",
            ))
        );
    }
}
