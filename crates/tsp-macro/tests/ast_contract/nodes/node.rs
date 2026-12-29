//! Contract coverage for `Node`.

use tsp_diagnostics::{SourceId, Span};
use tsp_ir::lower_program;
use tsp_macro::macro_ast::{AstError, AstNodeKind};
use tsp_macro::{eval_named, expand_model, EvalCapabilities, EvalError, RuntimeValue};
use tsp_sema::SemanticModel;

#[test]
fn node_exposes_only_its_three_declared_methods() {
    let source = "function f(): Int { return 12 }";
    let span = Span::new(SourceId(0), 0, source.len() as u32);
    let node = crate::bridged_node(AstNodeKind::Node, source, span.start, span.end);
    let handle = node.ast_handle().unwrap();
    for member in ["getSourcePosition", "clone", "toString"] {
        assert!(matches!(
            handle.borrow().get_member(&node, member),
            Ok(RuntimeValue::BoundMethod { .. })
        ));
    }
    for member in ["name", "text", "kind", "getIdentifier"] {
        assert!(node.get_field(member).is_none());
        assert_eq!(
            handle.borrow().get_member(&node, member),
            Err(AstError::undeclared("Node", member))
        );
        assert_eq!(
            handle
                .borrow_mut()
                .set_member(member, RuntimeValue::Undefined),
            Err(AstError::undeclared("Node", member))
        );
    }
    assert_eq!(
        crate::call_node(&node, "toString", &[]),
        Ok(RuntimeValue::String(source.into()))
    );
    assert_eq!(
        crate::call_node(&node, "clone", &[])
            .unwrap()
            .ast_node()
            .unwrap()
            .source_span(),
        Some(span)
    );
}

#[test]
fn macro_can_render_and_locate_a_node_through_the_base_contract() {
    let source = r#"import type { Node } from "std/ast"
macro inspect(fn: Node): Node {
  const render = fn.toString
  const position = fn.getSourcePosition()
  if ((position?.getLine() ?? 0) === 8) { return quote { ${render()} } }
  return quote { function ${"target"}(): Int { return 0 } }
}
@inspect
function target(): Int { return 42 }
function main(): Int { return target() }
"#;
    let model = SemanticModel::analyze_file("/node.tsp", source);
    let expanded = expand_model(&model);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let program = lower_program(&expanded.model);
    assert_eq!(
        eval_named(&program, "main", vec![], EvalCapabilities::compile_time()),
        Ok(RuntimeValue::Int(42))
    );
}

#[test]
fn evaluator_never_falls_back_to_dynamic_ast_properties_or_indexes() {
    let model = SemanticModel::analyze_file(
        "/unchecked.tsp",
        r#"import type { Node } from "std/ast"
function read(node: Node): void { node.name }
function write(node: Node): void { node.name = "changed" }
function indexRead(node: Node): void { node["name"] }
function indexWrite(node: Node): void { node["name"] = "changed" }
"#,
    );
    assert!(
        model.has_errors(),
        "the static checker must reject these bodies"
    );
    // Deliberately lower rejected bodies to exercise the independent runtime
    // guard, which must never turn a missing AST property into Undefined.
    let program = lower_program(&model);
    let value = crate::bridged_node(AstNodeKind::Node, "", 0, 0);
    for method in ["read", "write", "indexRead", "indexWrite"] {
        let error = eval_named(
            &program,
            method,
            vec![value.clone()],
            EvalCapabilities::compile_time(),
        )
        .unwrap_err();
        let EvalError::Trap(message) = error else {
            panic!("{method}: {error:?}")
        };
        let expected = if method.starts_with("index") {
            "AST values do not declare an index signature"
        } else {
            "property `name` is not declared on `Node`"
        };
        assert!(message.contains(expected), "{method}: {message}");
    }
}

#[test]
fn ill_typed_macro_does_not_execute_or_prevent_valid_expansion_elsewhere() {
    let source = r#"import { Diagnostic, Node, useMacroContext } from "std/ast"
macro invalid(fn: Node): void {
  useMacroContext().report(Diagnostic.create("must not be executed"))
  fn.name
}
macro valid(fn: Node): Node {
  return quote { export function generated(): Int { return 42 } }
}
@invalid
function untouched(): void {}
@valid
function replaced(): void {}
function read(): Int { return generated() }
"#;
    let expanded = expand_model(&SemanticModel::analyze_file("/invalid.tsp", source));
    assert!(
        expanded.diagnostics.is_empty(),
        "{:#?}",
        expanded.diagnostics
    );
    let diagnostics = expanded.model.diagnostics();
    let [diagnostic] = diagnostics.as_slice() else {
        panic!("{diagnostics:#?}")
    };
    assert_eq!(diagnostic.code.as_deref(), Some("E3043"));
    let span = diagnostic.labels[0].span;
    let text = expanded.model.sources().get(span.source).text();
    assert_eq!(&text[span.start as usize..span.end as usize], "name");
    assert!(text.contains("@invalid\nfunction untouched"));
    assert!(text.contains("export function generated(): Int"));
}
