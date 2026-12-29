//! Contract coverage for `QuoteExpression`.

use tsp_ir::lower_program;
use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNodeKind};
use tsp_macro::{eval_named, expand_model, EvalCapabilities, RuntimeValue};
use tsp_sema::SemanticModel;

#[test]
fn quote_expression_factory_members_render_and_clone_detachment() {
    let mut factory = AstFactoryContext::default();
    let body = crate::identifier("original");
    let node = factory
        .create("QuoteExpression", std::slice::from_ref(&body))
        .unwrap();

    assert_eq!(
        node.ast_node().unwrap().kind(),
        AstNodeKind::QuoteExpression
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), body.clone());
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("original".into())
    );

    let copy = crate::call_node(&node, "clone", &[]).unwrap();
    crate::call_node(&body, "setName", &[RuntimeValue::String("changed".into())]).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("changed".into())
    );
    assert_runtime_eq!(
        crate::call_node(&copy, "toString", &[]),
        RuntimeValue::String("original".into())
    );

    let arrow = crate::make_node("ArrowFunctionExpression", &[]);
    assert_runtime_eq!(
        crate::call_node(&node, "setBody", std::slice::from_ref(&arrow)),
        node.clone()
    );
    assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), arrow);
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("() => {}".into())
    );

    let literal = crate::int_literal(7);
    crate::call_node(&node, "setBody", std::slice::from_ref(&literal)).unwrap();
    assert_runtime_eq!(
        crate::call_node(&node, "toString", &[]),
        RuntimeValue::String("7".into())
    );
}

#[test]
fn quote_expression_rejects_non_node_bodies_and_bad_arity() {
    for result in [
        crate::make_result("QuoteExpression", &[]),
        crate::make_result(
            "QuoteExpression",
            &[crate::identifier("a"), crate::identifier("b")],
        ),
        crate::make_result("QuoteExpression", &[RuntimeValue::String("body".into())]),
        crate::make_result("QuoteExpression", &[RuntimeValue::Int(1)]),
    ] {
        crate::assert_invalid(result, "QuoteExpression.create");
    }

    let node = crate::make_node("QuoteExpression", &[crate::identifier("body")]);
    crate::assert_invalid(
        crate::call_node(&node, "setBody", &[]),
        "QuoteExpression.setBody",
    );
    crate::assert_invalid(
        crate::call_node(
            &node,
            "setBody",
            &[RuntimeValue::String("not-a-node".into())],
        ),
        "QuoteExpression.setBody",
    );
    crate::assert_invalid(
        crate::call_node(&node, "getBody", &[RuntimeValue::Undefined]),
        "QuoteExpression.getBody",
    );
    crate::assert_undeclared(
        crate::call_node(&node, "getExpression", &[]),
        "QuoteExpression",
        "getExpression",
    );
    assert!(matches!(
        crate::set_property(&node, "body", crate::identifier("replacement")),
        Err(AstError::UndeclaredMember { .. })
    ));
}

#[test]
fn raw_quote_is_checked_only_after_it_generates_code() {
    let source = r#"import type { Node } from "std/ast"
macro emit(target: Node): Node {
  return quote { export function generated(fn: Node): void { fn.name } }
}
@emit
function target(): void {}
"#;
    let raw = SemanticModel::analyze_file("/quote.tsp", source);
    assert!(raw.diagnostics().is_empty(), "{:#?}", raw.diagnostics());
    let expanded = expand_model(&raw);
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
    assert!(
        expanded
            .quote_mappings_for("/quote.tsp")
            .iter()
            .any(|origin| {
                origin.expanded_start <= span.start && origin.expanded_end >= span.end
            }),
        "expected generated diagnostic text to retain its authored quote origin"
    );
}

#[test]
fn nested_quote_spread_preserves_hygiene_and_exact_origins() {
    let source = r#"import type { Node } from "std/ast"
macro emit(target: Node): Node {
  const declaration = quote { const local: Int = ${19}; }
  const result = quote { return local + ${23}; }
  return quote { export function generated(): Int { ${...[declaration, result]} } }
}
@emit
function target(): void {}
function read(): Int { return generated() }
"#;
    let expanded = expand_model(&SemanticModel::analyze_file("/nested.tsp", source));
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let model = &expanded.model;
    let text = model
        .sources()
        .get(model.modules().module(model.modules().entry).source_id)
        .text();
    assert!(text.contains("const __tsp_hyg_"), "{text}");
    assert_eq!(
        eval_named(
            &lower_program(model),
            "read",
            vec![],
            EvalCapabilities::compile_time()
        ),
        Ok(RuntimeValue::Int(42))
    );
    let mappings = expanded.quote_mappings_for("/nested.tsp");
    for snippet in ["const ", "return "] {
        let offset =
            (source.find(&format!("quote {{ {snippet}")).unwrap() + "quote { ".len()) as u32;
        assert!(
            mappings.iter().any(|mapping| {
                if mapping.origin_start <= offset
                    && mapping.origin_end >= offset + snippet.len() as u32
                {
                    let at = (mapping.expanded_start + offset - mapping.origin_start) as usize;
                    return text.get(at..at + snippet.len()) == Some(snippet);
                }
                false
            }),
            "{snippet}: {mappings:?}"
        );
    }
}
