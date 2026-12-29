//! Contract coverage for inherited iteration-statement operations.

use tsp_macro::RuntimeValue;
use tsp_sema::SemanticModel;

#[test]
fn all_iteration_statements_inherit_label_and_body_operations() {
    let manifest = crate::manifest();
    for interface in [
        "IterationStatement",
        "ReadonlyIterationStatement",
        "WhileStatement",
        "ReadonlyWhileStatement",
        "DoWhileStatement",
        "ReadonlyDoWhileStatement",
        "ForStatement",
        "ReadonlyForStatement",
        "ForInStatement",
        "ReadonlyForInStatement",
        "ForOfStatement",
        "ReadonlyForOfStatement",
    ] {
        let row = manifest["interfaces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["name"] == interface)
            .unwrap_or_else(|| panic!("missing {interface} manifest row"));
        let mut matched = 0;
        for member in row["members"]
            .as_array()
            .unwrap()
            .iter()
            .chain(row["inherited"].as_array().unwrap())
        {
            let name = member["name"].as_str().unwrap();
            if matches!(name, "getLabel" | "setLabel" | "getBody" | "setBody") {
                matched += 1;
                assert_eq!(member["status"], "implemented", "{interface}.{name}");
            }
        }
        assert!(matched > 0, "{interface} has no iteration base rows");
    }

    let block = || crate::make_node("BlockStatement", &[]);
    let nodes = vec![
        (
            "WhileStatement",
            crate::make_node("WhileStatement", &[crate::identifier("ok"), block()]),
        ),
        (
            "DoWhileStatement",
            crate::make_node("DoWhileStatement", &[crate::identifier("ok"), block()]),
        ),
        (
            "ForStatement",
            crate::make_node(
                "ForStatement",
                &[
                    RuntimeValue::Undefined,
                    RuntimeValue::Undefined,
                    RuntimeValue::Undefined,
                    block(),
                ],
            ),
        ),
        (
            "ForInStatement",
            crate::make_node(
                "ForInStatement",
                &[
                    crate::identifier_pattern("key", false),
                    crate::identifier("source"),
                    block(),
                ],
            ),
        ),
        (
            "ForOfStatement",
            crate::make_node(
                "ForOfStatement",
                &[
                    crate::identifier_pattern("item", false),
                    crate::identifier("source"),
                    block(),
                ],
            ),
        ),
    ];

    for (kind, node) in nodes {
        assert_runtime_eq!(
            crate::call_node(&node, "getLabel", &[]),
            RuntimeValue::Undefined
        );
        assert_eq!(
            crate::call_node(&node, "getBody", &[])
                .unwrap()
                .ast_node()
                .unwrap()
                .kind(),
            tsp_macro::macro_ast::AstNodeKind::BlockStatement,
            "{kind}.getBody"
        );
        let label = crate::identifier("outer");
        crate::call_node(&node, "setLabel", std::slice::from_ref(&label)).unwrap();
        assert_runtime_eq!(crate::call_node(&node, "getLabel", &[]), label.clone());
        let replacement = block();
        crate::call_node(&node, "setBody", std::slice::from_ref(&replacement)).unwrap();
        assert_runtime_eq!(crate::call_node(&node, "getBody", &[]), replacement.clone());
    }
}

#[test]
fn readonly_iteration_view_exposes_reads_but_not_mutation() {
    let source = r#"
import { Identifier, ReadonlyIterationStatement } from "std/ast"

function inspect(loop: ReadonlyIterationStatement): Boolean {
  return loop.getLabel() === undefined && loop.getBody() !== undefined
}

function mutate(loop: ReadonlyIterationStatement): void {
  loop.setLabel(Identifier.create("next"))
}
"#;
    let model = SemanticModel::analyze_file("/readonly-iteration.tsp", source);
    let diagnostics = model.diagnostics();
    assert!(
        !diagnostics.is_empty(),
        "readonly setter should be rejected"
    );
}
