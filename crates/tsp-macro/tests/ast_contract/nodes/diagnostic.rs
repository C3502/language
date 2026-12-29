//! Contract coverage for `Diagnostic`.

use tsp_diagnostics::{Severity, Span};
use tsp_macro::macro_ast::{AstError, AstFactoryContext};
use tsp_macro::{expand_model, RuntimeValue};
use tsp_sema::SemanticModel;

#[test]
fn diagnostic_factory_defaults_getters_and_fluent_setters() {
    let mut factory = AstFactoryContext::default();
    let original = RuntimeValue::String("original".into());
    let current = RuntimeValue::String("updated".into());
    let code = RuntimeValue::String("W100".into());
    let node = factory
        .create("Identifier", &[RuntimeValue::String("target".into())])
        .unwrap();
    let diagnostic = factory
        .create("Diagnostic", std::slice::from_ref(&original))
        .unwrap();
    assert_eq!(
        crate::call_node(&diagnostic, "getMessage", &[]),
        Ok(original)
    );
    assert_eq!(
        crate::call_node(&diagnostic, "getSeverity", &[]),
        Ok(RuntimeValue::Int(1))
    );
    assert_eq!(
        crate::call_node(&diagnostic, "getCode", &[]),
        Ok(RuntimeValue::Undefined)
    );
    assert_eq!(
        crate::call_node(&diagnostic, "getNode", &[]),
        Ok(RuntimeValue::Undefined)
    );
    for (setter, getter, value) in [
        ("setMessage", "getMessage", current),
        ("setSeverity", "getSeverity", RuntimeValue::Int(2)),
        ("setCode", "getCode", code),
        ("setNode", "getNode", node),
    ] {
        assert_eq!(
            crate::call_node(&diagnostic, setter, std::slice::from_ref(&value)),
            Ok(diagnostic.clone())
        );
        assert_eq!(crate::call_node(&diagnostic, getter, &[]), Ok(value));
    }
    for (setter, getter) in [("setCode", "getCode"), ("setNode", "getNode")] {
        crate::call_node(&diagnostic, setter, &[]).unwrap();
        assert_eq!(
            crate::call_node(&diagnostic, getter, &[]),
            Ok(RuntimeValue::Undefined)
        );
    }
    assert!(matches!(
        crate::call_node(&diagnostic, "setSeverity", &[RuntimeValue::Int(3)]),
        Err(AstError::InvalidAstOperation { operation, .. }) if operation == "Diagnostic.setSeverity"
    ));
    assert!(matches!(
        crate::call_node(&diagnostic, "setNode", std::slice::from_ref(&diagnostic)),
        Err(AstError::InvalidAstOperation { operation, .. }) if operation == "Diagnostic.setNode"
    ));
}

#[test]
fn reports_point_to_the_linked_node_or_fall_back_to_the_invocation() {
    let source = r#"import { Diagnostic, DiagnosticSeverity, FunctionDeclaration, Node, useMacroContext } from "std/ast"
macro reportAt(fn: FunctionDeclaration): Node {
  const id = fn.getIdentifier()
  const context = useMacroContext()
  if (id !== undefined) {
    context.report(Diagnostic.create("linked", DiagnosticSeverity.Warning, "W100", id))
  }
  context.report(Diagnostic.create("fallback", DiagnosticSeverity.Info))
  return fn
}
@reportAt
function diagnosticTarget(): Int { return 42 }
"#;
    let model = SemanticModel::analyze_file("/diagnostic.tsp", source);
    let expanded = expand_model(&model);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let [linked, fallback] = expanded.diagnostics.as_slice() else {
        panic!("{:#?}", expanded.all_diagnostics());
    };
    let id = model.modules().module(model.modules().entry).source_id;
    for (diagnostic, severity, code, message, spelling) in [
        (
            linked,
            Severity::Warning,
            Some("W100"),
            "linked",
            "diagnosticTarget",
        ),
        (fallback, Severity::Info, None, "fallback", "@reportAt"),
    ] {
        assert_eq!(diagnostic.message, message);
        assert_eq!(diagnostic.severity, severity);
        assert_eq!(diagnostic.code.as_deref(), code);
        let start = source.find(spelling).unwrap() as u32;
        assert_eq!(
            diagnostic.labels[0].span,
            Span::new(id, start, start + spelling.len() as u32)
        );
        assert!(diagnostic.labels[0].is_primary);
    }
}
