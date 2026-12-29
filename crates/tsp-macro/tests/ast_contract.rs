//! Executable inventory and per-interface tests for the Wave 1 AST contract.

macro_rules! assert_runtime_eq {
    ($actual:expr, $expected:expr $(,)?) => {{
        let actual = $actual;
        let expected: Result<tsp_macro::RuntimeValue, tsp_macro::macro_ast::AstError> =
            Ok($expected);
        match (actual, expected) {
            (Ok(actual), Ok(expected)) => $crate::assert_runtime_value_eq(&actual, &expected),
            (Err(actual), Err(expected)) => assert_eq!(actual, expected),
            (actual, expected) => panic!("runtime values differ: {actual:?} != {expected:?}"),
        }
    }};
}

#[path = "ast_contract/nodes/mod.rs"]
mod nodes;
#[path = "ast_contract/semantic_support.rs"]
mod semantic_support;

use std::collections::{BTreeSet, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use serde_json::Value;
use tsp_diagnostics::{SourceId, SourceMap, Span};
use tsp_ir::lower_program;
use tsp_macro::macro_ast::{AstError, AstFactoryContext, AstNode, AstNodeKind, CONTRACT_MANIFEST};
use tsp_macro::{eval_named, expand_model, EvalCapabilities, EvalError, RuntimeValue};
use tsp_sema::SemanticModel;
use tsp_syntax::ast::{Declaration, ModuleItem, NamespaceItem, Statement, StmtKind};

const DECLARATIONS: &str = include_str!("../../../stdlib/std/ast.d.tsp");

fn assert_runtime_value_eq(actual: &RuntimeValue, expected: &RuntimeValue) {
    if let (Some(actual), Some(expected)) = (actual.ast_handle(), expected.ast_handle()) {
        assert!(
            std::rc::Rc::ptr_eq(&actual, &expected),
            "AST handles differ: {actual:?} != {expected:?}"
        );
        return;
    }
    if let (Some(actual), Some(expected)) = (actual.as_sequence(), expected.as_sequence()) {
        let actual = actual.borrow();
        let expected = expected.borrow();
        assert_eq!(actual.len(), expected.len(), "sequence lengths differ");
        for (actual, expected) in actual.iter().zip(expected.iter()) {
            assert_runtime_value_eq(actual, expected);
        }
        return;
    }
    assert_eq!(actual, expected);
}

fn manifest() -> &'static Value {
    static MANIFEST: OnceLock<Value> = OnceLock::new();
    MANIFEST.get_or_init(|| serde_json::from_str(CONTRACT_MANIFEST).unwrap())
}

#[test]
fn manifest_reports_all_direct_and_inherited_rows_implemented() {
    let manifest = manifest();
    let counts = &manifest["counts"];
    assert_eq!(counts["directMemberRows"], 833);
    assert_eq!(counts["implementedDirectMemberRows"], 833);
    assert_eq!(counts["inheritedMemberRows"], 1692);
    assert_eq!(counts["implementedInheritedMemberRows"], 1692);
    for interface in manifest["interfaces"].as_array().unwrap() {
        for member in interface["members"]
            .as_array()
            .unwrap()
            .iter()
            .chain(interface["inherited"].as_array().unwrap())
        {
            assert_eq!(
                member["status"],
                "implemented",
                "{}.{}",
                interface["name"].as_str().unwrap(),
                member["name"].as_str().unwrap()
            );
        }
    }
}

fn call_node(
    receiver: &RuntimeValue,
    method: &str,
    args: &[RuntimeValue],
) -> Result<RuntimeValue, AstError> {
    receiver
        .ast_handle()
        .unwrap()
        .borrow_mut()
        .call(receiver, method, args)
}

fn make_node(owner: &str, args: &[RuntimeValue]) -> RuntimeValue {
    make_result(owner, args).unwrap_or_else(|error| panic!("{owner}.create failed: {error:?}"))
}

fn make_result(owner: &str, args: &[RuntimeValue]) -> Result<RuntimeValue, AstError> {
    AstFactoryContext::default().create(owner, args)
}

fn get_property(node: &RuntimeValue, property: &str) -> Result<RuntimeValue, AstError> {
    let handle = node.ast_handle().unwrap();
    let borrowed = handle.borrow();
    borrowed.get_member(node, property)
}

fn set_property(node: &RuntimeValue, property: &str, value: RuntimeValue) -> Result<(), AstError> {
    node.ast_handle()
        .unwrap()
        .borrow_mut()
        .set_member(property, value)
}

fn assert_invalid<T: std::fmt::Debug>(result: Result<T, AstError>, operation: &str) {
    assert!(
        matches!(
            result,
            Err(AstError::InvalidAstOperation { operation: ref actual, .. }) if actual == operation
        ),
        "expected invalid {operation}, got {result:?}"
    );
}

fn assert_undeclared<T: std::fmt::Debug>(result: Result<T, AstError>, kind: &str, member: &str) {
    assert!(
        matches!(
            result,
            Err(AstError::UndeclaredMember {
                kind: ref actual_kind,
                member: ref actual_member,
            }) if actual_kind == kind && actual_member == member
        ),
        "expected undeclared {kind}.{member}, got {result:?}"
    );
}

fn identifier(name: &str) -> RuntimeValue {
    make_node("Identifier", &[RuntimeValue::String(name.into())])
}

fn keyword_type(kind: i64) -> RuntimeValue {
    make_node("KeywordType", &[RuntimeValue::Int(kind)])
}

fn literal_type(value: RuntimeValue) -> RuntimeValue {
    make_node("LiteralType", &[value])
}

fn int_literal(value: i64) -> RuntimeValue {
    make_node("IntLiteral", &[RuntimeValue::Int(value)])
}

fn string_literal(value: &str) -> RuntimeValue {
    make_node("StringLiteral", &[RuntimeValue::String(value.into())])
}

fn wildcard_pattern() -> RuntimeValue {
    make_node("WildcardPattern", &[])
}

fn identifier_pattern(name: &str, is_mutable: bool) -> RuntimeValue {
    make_node(
        "IdentifierPattern",
        &[identifier(name), RuntimeValue::Bool(is_mutable)],
    )
}

fn literal_pattern(literal: RuntimeValue) -> RuntimeValue {
    make_node("LiteralPattern", &[literal])
}

fn type_reference(name: &str, arguments: &[RuntimeValue]) -> RuntimeValue {
    let target = identifier(name);
    let flat = RuntimeValue::array(arguments.to_vec());
    make_node("TypeReference", &[target, flat])
}

fn bridged_node(kind: AstNodeKind, text: &str, start: u32, end: u32) -> RuntimeValue {
    let mut sources = SourceMap::new();
    let id = sources.add_file("/target.tsp", text);
    let span = Span::new(id, start, end);
    let source = sources.get(id);
    RuntimeValue::ast(AstNode::bridged(
        kind,
        source.slice(span).into(),
        span,
        source,
    ))
}

fn assert_abstract_node_contract(kind: AstNodeKind) {
    let name = kind.contract_name();
    let receiver = bridged_node(kind, "syntax", 0, 6);

    assert_runtime_eq!(
        call_node(&receiver, "toString", &[]),
        RuntimeValue::String("syntax".into())
    );
    let copy = call_node(&receiver, "clone", &[]).unwrap();
    let receiver_handle = receiver.ast_handle().unwrap();
    let copy_handle = copy.ast_handle().unwrap();
    assert!(
        !std::rc::Rc::ptr_eq(&receiver_handle, &copy_handle),
        "{name}.clone must return a detached node"
    );
    assert_runtime_eq!(
        call_node(&copy, "toString", &[]),
        RuntimeValue::String("syntax".into())
    );

    let position = call_node(&receiver, "getSourcePosition", &[]).unwrap();
    assert_eq!(
        position.ast_node().unwrap().kind(),
        AstNodeKind::SourcePosition
    );
    assert_runtime_eq!(call_node(&position, "getStart", &[]), RuntimeValue::Int(0));
    assert_runtime_eq!(call_node(&position, "getEnd", &[]), RuntimeValue::Int(6));

    let operation = format!("{name}.toString");
    assert_invalid(
        call_node(&receiver, "toString", &[RuntimeValue::Int(1)]),
        &operation,
    );
    assert_undeclared(
        get_property(&receiver, "undeclaredField"),
        name,
        "undeclaredField",
    );
    assert_undeclared(
        call_node(&receiver, "undeclaredMethod", &[]),
        name,
        "undeclaredMethod",
    );
}

#[derive(Default)]
struct ContractNames {
    interfaces: BTreeSet<String>,
    factories: BTreeSet<String>,
}

fn declared_names(statement: &Statement, prefix: &str, result: &mut ContractNames) {
    let StmtKind::Decl(declaration) = &statement.kind else {
        return;
    };
    match declaration.as_ref() {
        Declaration::Namespace(namespace) if namespace.is_export => {
            let name = namespace
                .name
                .parts
                .iter()
                .map(|part| part.name.as_str())
                .collect::<Vec<_>>()
                .join(".");
            let prefix = format!("{prefix}{name}.");
            for item in &namespace.items {
                if let NamespaceItem::Statement(statement) = item {
                    declared_names(statement, &prefix, result);
                }
            }
        }
        Declaration::Interface(interface) if interface.is_export => {
            assert!(result
                .interfaces
                .insert(format!("{prefix}{}", interface.name.name)));
        }
        Declaration::Function(function)
            if !prefix.is_empty()
                && function
                    .name
                    .as_ref()
                    .is_some_and(|name| name.name == "create") =>
        {
            assert!(result.factories.insert(format!("{prefix}create")));
        }
        _ => {}
    }
}

#[test]
fn every_declared_factory_is_in_the_manifest_and_dispatches_or_traps_by_name() {
    let parsed = tsp_syntax::parse_declaration(SourceId(0), DECLARATIONS);
    assert!(!parsed.diagnostics.has_errors(), "{:?}", parsed.diagnostics);
    let mut declared = ContractNames::default();
    for item in &parsed.file.items {
        if let ModuleItem::Statement(statement) = item {
            declared_names(statement, "", &mut declared);
        }
    }
    let interfaces = manifest()["interfaces"].as_array().unwrap();
    let interface_names: BTreeSet<_> = interfaces
        .iter()
        .map(|row| row["name"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        interfaces.len(),
        interface_names.len(),
        "duplicate interface rows"
    );
    assert_eq!(declared.interfaces, interface_names);

    let factories = manifest()["factories"].as_array().unwrap();
    let inventoried: BTreeSet<_> = factories
        .iter()
        .map(|factory| factory["operation"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(factories.len(), inventoried.len(), "duplicate factory rows");
    assert_eq!(declared.factories, inventoried);
    let mut context = AstFactoryContext::default();
    for factory in factories {
        let operation = factory["operation"].as_str().unwrap();
        let owner = operation.strip_suffix(".create").unwrap();
        match factory["status"].as_str() {
            Some("unsupported") => {
                assert_eq!(
                    context.create(owner, &[]),
                    Err(AstError::unsupported(operation))
                );
            }
            Some("implemented") => {
                // The positive signature/behavior probes live in the owning
                // node test files; here we ensure the row reaches its factory.
                assert!(
                    match context.create(owner, &[]) {
                        Ok(value) => value.ast_handle().is_some(),
                        Err(AstError::InvalidAstOperation {
                            operation: actual, ..
                        }) => actual == operation,
                        Err(_) => false,
                    },
                    "{operation} does not reach its implementation"
                );
            }
            status => panic!("unknown status for {operation}: {status:?}"),
        }
    }
}

#[test]
fn per_node_test_tree_mirrors_the_runtime_and_readonly_aliases_resolve() {
    fn files(directory: &Path) -> BTreeSet<String> {
        std::fs::read_dir(directory)
            .unwrap()
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name().into_string().ok()?;
                if name.ends_with(".rs") && name != "mod.rs" {
                    return Some(name);
                }
                if entry.file_type().ok()?.is_dir() && entry.path().join("mod.rs").is_file() {
                    return Some(format!("{name}.rs"));
                }
                None
            })
            .collect()
    }
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let runtime = files(&root.join("src/macro_ast/nodes"));
    assert_eq!(runtime, files(&root.join("tests/ast_contract/nodes")));
    let mut kinds = HashSet::new();
    for row in manifest()["interfaces"].as_array().unwrap() {
        let name = row["name"].as_str().unwrap();
        let kind =
            AstNodeKind::from_contract_name(name).unwrap_or_else(|| panic!("no kind for {name}"));
        assert_eq!(
            kind.is_syntax_node(),
            row["inheritsNode"].as_bool().unwrap(),
            "{name}"
        );
        if name == kind.contract_name() {
            assert!(kinds.insert(kind), "duplicate runtime kind for {name}");
        } else {
            assert_eq!(name.replacen("Readonly", "", 1), kind.contract_name());
        }
    }
    assert_eq!(runtime.len(), kinds.len());
    assert_eq!(
        runtime.len() as u64,
        manifest()["counts"]["runtimeKinds"].as_u64().unwrap()
    );
}

#[test]
fn declared_ast_enum_values_dispatch_or_trap_by_name() {
    let mut source = String::new();
    let enums = manifest()["enums"].as_array().unwrap();
    for row in enums {
        let name = row["name"].as_str().unwrap();
        source.push_str(&format!("import {{ {name} }} from \"std/ast\"\n"));
        for variant in row["variants"].as_array().unwrap() {
            let member = variant["name"].as_str().unwrap();
            source.push_str(&format!(
                "function {name}_{member}(): {name} {{ return {name}.{member} }}\n"
            ));
        }
    }
    let model = SemanticModel::analyze_file("/enums.tsp", &source);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    let program = lower_program(&model);
    for row in enums {
        let name = row["name"].as_str().unwrap();
        for variant in row["variants"].as_array().unwrap() {
            let member = variant["name"].as_str().unwrap();
            let result = eval_named(
                &program,
                &format!("{name}_{member}"),
                vec![],
                EvalCapabilities::compile_time(),
            );
            if row["status"] == "implemented" {
                assert_eq!(
                    result,
                    Ok(RuntimeValue::Int(variant["value"].as_i64().unwrap())),
                    "{name}.{member}"
                );
            } else {
                assert_eq!(
                    result,
                    Err(EvalError::Trap(
                        AstError::unsupported(format!("{name}.{member}")).to_string()
                    ))
                );
            }
        }
    }
}

#[test]
fn implemented_factory_executes_inside_a_macro() {
    let expression = "ClassDeclaration.create(Identifier.create(\"Example\"))";
    let source = format!(
        r#"
import {{ ClassDeclaration, Identifier, Node }} from "std/ast"
macro probe(fn: Node): Node {{
  const declaration = {expression}
  return quote {{ ${{declaration}} ${{fn}} }}
}}
@probe
function target(): Int {{ return 0 }}
"#
    );
    let model = SemanticModel::analyze_file("/contract.tsp", &source);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    let expanded = expand_model(&model);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let model = &expanded.model;
    let entry = model.modules().module(model.modules().entry);
    let source = model.sources().get(entry.source_id).text();
    assert!(source.contains("class Example {}"), "{source}");
}

#[test]
fn macro_context_get_source_file_returns_the_active_source() {
    let source = r#"
import { Diagnostic, DiagnosticSeverity, Node, useMacroContext } from "std/ast"
macro probe(fn: Node): Node {
  const file = useMacroContext().getSourceFile()
  useMacroContext().report(
    Diagnostic.create(file.getSourcePath(), DiagnosticSeverity.Info, "SF")
  )
  return fn
}
@probe
function target(): Int { return 0 }
"#;
    let model = SemanticModel::analyze_file("/contract-source.tsp", source);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    let expanded = expand_model(&model);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let [diagnostic] = expanded.diagnostics.as_slice() else {
        panic!("{:#?}", expanded.all_diagnostics());
    };
    assert_eq!(diagnostic.code.as_deref(), Some("SF"));
    assert_eq!(diagnostic.message, "/contract-source.tsp");
}

#[test]
fn macro_pipeline_types_live_in_tsp_driver() {
    let model = tsp_sema::SemanticModel::analyze_file("pipeline.tsp", "let value = 1;");
    let expanded = tsp_macro::expand_model(&model);
    assert_eq!(expanded.model.modules().len(), model.modules().len());
}
