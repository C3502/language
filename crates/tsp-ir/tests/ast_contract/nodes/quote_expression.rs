//! Contract coverage for `QuoteExpression`.

use tsp_ir::{eval_named, expand_model, lower_program, EvalCapabilities, RuntimeValue};
use tsp_sema::SemanticModel;

#[test]
fn unsupported_rows_trap() {
    super::assert_unsupported_rows(tsp_ir::macro_ast::AstNodeKind::QuoteExpression);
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
