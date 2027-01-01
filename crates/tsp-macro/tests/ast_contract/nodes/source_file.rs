//! Contract coverage for `SourceFile`.

use tsp_diagnostics::{Severity, SourceId, Span};
use tsp_ir::lower_program;
use tsp_macro::macro_ast::AstError;
use tsp_macro::{expand_model, EvalCapabilities, EvalError, Evaluator, MacroHost};
use tsp_sema::{CompilationTarget, SemanticModel};
use tsp_syntax::ast::{Declaration, ModuleItem, StmtKind};

fn expand(path: &str, source: &str) -> tsp_macro::ExpandedModel {
    let model = SemanticModel::analyze_file(path, source);
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    expand_model(&model)
}

fn reported<'a>(
    expanded: &'a tsp_macro::ExpandedModel,
    code: &str,
) -> Vec<&'a tsp_diagnostics::Diagnostic> {
    expanded
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some(code))
        .collect()
}

#[test]
fn path_text_position_clone_and_render_use_the_immutable_snapshot() {
    let path = "/source-file.tsp";
    let source = r#"import { Diagnostic, DiagnosticSeverity, Node, useMacroContext } from "std/ast"
macro inspect(fn: Node): Node {
  const context = useMacroContext()
  const file = context.getSourceFile()
  const copy = file.clone()
  const position = file.getSourcePosition()
  const copyPosition = copy.getSourcePosition()
  if (position !== undefined && copyPosition !== undefined) {
    context.report(Diagnostic.create(file.getSourcePath(), DiagnosticSeverity.Info, "SF_PATH"))
    context.report(Diagnostic.create(file.getSourceText(), DiagnosticSeverity.Info, "SF_TEXT"))
    context.report(Diagnostic.create(file.toString(), DiagnosticSeverity.Info, "SF_RENDER"))
    context.report(Diagnostic.create(copy.toString(), DiagnosticSeverity.Info, "SF_CLONE"))
    context.report(Diagnostic.create(
      `${position.getStart()}:${position.getEnd()}:${position.getLine()}:${position.getColumn()}`,
      DiagnosticSeverity.Info,
      "SF_POS"
    ))
    context.report(Diagnostic.create(
      `${copyPosition.getStart()}:${copyPosition.getEnd()}:${copyPosition.getLine()}:${copyPosition.getColumn()}`,
      DiagnosticSeverity.Info,
      "SF_CLONE_POS"
    ))
  }
  if (file.statements === copy.statements) {
    context.report(Diagnostic.create("shared", DiagnosticSeverity.Info, "SF_SHARED"))
  }
  return fn
}
@inspect
function target(): Int { return 0 }
"#;
    let expanded = expand(path, source);
    assert!(!expanded.has_errors(), "{:#?}", expanded.all_diagnostics());
    let message = |code| {
        let diagnostics = reported(&expanded, code);
        let [diagnostic] = diagnostics.as_slice() else {
            panic!("missing {code}: {:#?}", expanded.all_diagnostics());
        };
        assert_eq!(diagnostic.severity, Severity::Info);
        diagnostic.message.as_str()
    };
    let root = format!("0:{}:1:1", source.len());
    assert_eq!(message("SF_PATH"), path);
    assert_eq!(message("SF_TEXT"), source);
    assert_eq!(message("SF_RENDER"), source);
    assert_eq!(message("SF_CLONE"), source);
    assert_eq!(message("SF_POS"), root);
    assert_eq!(message("SF_CLONE_POS"), root);
    assert!(reported(&expanded, "SF_SHARED").is_empty());
}

fn item_kind(item: &ModuleItem) -> &'static str {
    match item {
        ModuleItem::Import(_) => "ImportDeclaration",
        ModuleItem::Export(_) => "ExportDeclaration",
        ModuleItem::ExportDefault(_) => "ExportDefaultDeclaration",
        ModuleItem::Statement(statement) => match &statement.kind {
            StmtKind::Block(_) => "BlockStatement",
            StmtKind::Variable(_) => "VariableStatement",
            StmtKind::TypeAlias(_) => "TypeStatement",
            StmtKind::If(_) => "IfStatement",
            StmtKind::While(_) => "WhileStatement",
            StmtKind::DoWhile(_) => "DoWhileStatement",
            StmtKind::For(_) => "ForStatement",
            StmtKind::ForIn(_) => "ForInStatement",
            StmtKind::ForOf(_) => "ForOfStatement",
            StmtKind::Return(_) => "ReturnStatement",
            StmtKind::Break(_) => "BreakStatement",
            StmtKind::Continue(_) => "ContinueStatement",
            StmtKind::Try(_) => "TryStatement",
            StmtKind::Throw(_) => "ThrowStatement",
            StmtKind::Expr { .. } => "ExpressionStatement",
            StmtKind::Decl(declaration) => match declaration.as_ref() {
                Declaration::Class(_) => "ClassDeclaration",
                Declaration::Interface(_) => "InterfaceDeclaration",
                Declaration::Effect(_) => "EffectDeclaration",
                Declaration::Enum(_) => "EnumDeclaration",
                Declaration::TypeBlock(_) => "TypeDeclaration",
                Declaration::Function(_) => "FunctionDeclaration",
                Declaration::Namespace(_) => "NamespaceDeclaration",
                Declaration::Annotation(_) => "AnnotationDeclaration",
                Declaration::Macro(_) => "MacroDeclaration",
                Declaration::DeclareGlobal(_) => "DeclareGlobalDeclaration",
            },
        },
    }
}

fn module_item_span(item: &ModuleItem) -> Span {
    match item {
        ModuleItem::Import(declaration) => declaration.span,
        ModuleItem::Export(declaration) => declaration.span,
        ModuleItem::ExportDefault(declaration) => declaration.span,
        ModuleItem::Statement(statement) => statement.span,
    }
}

#[test]
fn statements_preserve_item_order_exact_kinds_spans_and_source_text() {
    for pick in [0usize, 1, 3, 4, 5, 6, 7] {
        let source = format!(
            r#"import {{ Diagnostic, DiagnosticSeverity, Node, useMacroContext }} from "std/ast"
macro select(fn: Node): Node {{
  const context = useMacroContext()
  const file = context.getSourceFile()
  const statements = file.statements
  context.report(Diagnostic.create(`${{statements.length}}`, DiagnosticSeverity.Info, "SF_LENGTH"))
  const selected = statements[{pick}]
  const position = selected.getSourcePosition()
  if (position !== undefined) {{
    context.report(
      Diagnostic.create(
        `${{position.getStart()}}:${{position.getEnd()}}:${{position.getLine()}}:${{position.getColumn()}}`,
        DiagnosticSeverity.Info,
        "SF_SELECT_POS"
      )
    )
  }}
  return selected
}}
@select
function placeholder(): Int {{ return 0 }}
const kept: Int = 1
function helper(): Int {{ return 2 }}
export {{ kept }}
export default kept
helper()
function main(): Int {{ return helper() }}
"#
        );
        let model = SemanticModel::analyze_file("/statements.tsp", &source);
        assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
        let module = model.modules().module(model.modules().entry);
        assert_eq!(module.ast.items.len(), 9);
        let expected_item = &module.ast.items[pick];
        let expected_kind = item_kind(expected_item);
        let expected_span = module_item_span(expected_item);
        let expected_text = model
            .sources()
            .get(module.source_id)
            .slice(expected_span)
            .to_owned();
        let line_col = model
            .sources()
            .get(module.source_id)
            .line_col(expected_span.start);
        let expected_position = format!(
            "{}:{}:{}:{}",
            expected_span.start, expected_span.end, line_col.line, line_col.column
        );

        let expanded = expand_model(&model);
        assert!(
            expanded
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code.as_deref() != Some("E5002")),
            "{:#?}",
            expanded.all_diagnostics()
        );
        let lengths = reported(&expanded, "SF_LENGTH");
        let [length] = lengths.as_slice() else {
            panic!("missing length: {:#?}", expanded.all_diagnostics());
        };
        assert_eq!(length.message, "9");
        let positions = reported(&expanded, "SF_SELECT_POS");
        let [position] = positions.as_slice() else {
            panic!("missing position: {:#?}", expanded.all_diagnostics());
        };
        assert_eq!(position.message, expected_position);

        let final_entry = expanded
            .model
            .modules()
            .module(expanded.model.modules().entry);
        let replaced = &final_entry.ast.items[2];
        assert_eq!(item_kind(replaced), expected_kind);
        let replaced_span = module_item_span(replaced);
        assert_eq!(
            expanded
                .model
                .sources()
                .get(final_entry.source_id)
                .slice(replaced_span),
            expected_text
        );
    }
}

#[test]
fn invalid_arguments_are_typed_errors() {
    let receiver = crate::bridged_node(tsp_macro::macro_ast::AstNodeKind::SourceFile, "", 0, 0);
    for method in ["getSourcePath", "getSourceText"] {
        assert_eq!(
            crate::call_node(&receiver, method, &[tsp_macro::RuntimeValue::Int(1)]),
            Err(AstError::invalid(
                format!("SourceFile.{method}"),
                "expected 0 argument(s), got 1",
            )),
            "{method}"
        );
    }
    assert_eq!(
        receiver
            .ast_handle()
            .unwrap()
            .borrow_mut()
            .set_member("statements", tsp_macro::RuntimeValue::array(Vec::new())),
        Err(AstError::invalid(
            "SourceFile.statements",
            "not a writable property",
        ))
    );
}

#[test]
fn bridged_source_file_operations_are_not_substituted_for_snapshot_state() {
    let bridged = crate::bridged_node(tsp_macro::macro_ast::AstNodeKind::SourceFile, "", 0, 0);
    assert_eq!(
        crate::call_node(&bridged, "getSourcePath", &[]),
        Err(AstError::invalid(
            "SourceFile.getSourcePath",
            "not a source file"
        ))
    );
    let statements = {
        let node = bridged.ast_handle().unwrap();
        let borrowed = node.borrow();
        borrowed.get_member(&bridged, "statements")
    };
    assert_eq!(
        statements,
        Err(AstError::invalid(
            "SourceFile.statements",
            "not a source file"
        ))
    );
}

#[test]
fn legacy_host_without_a_snapshot_traps_deterministically() {
    let model = SemanticModel::analyze_file(
        "/legacy-host.tsp",
        r#"import { useMacroContext } from "std/ast"
macro readSourcePath(): String {
  return useMacroContext().getSourceFile().getSourcePath()
}
"#,
    );
    assert!(model.diagnostics().is_empty(), "{:#?}", model.diagnostics());
    let program = lower_program(&model);
    let mut evaluator = Evaluator::with_capabilities(&program, EvalCapabilities::compile_time());
    evaluator.set_macro_host(Some(MacroHost::new(
        CompilationTarget::host(),
        Span::new(SourceId(0), 0, 0),
    )));
    assert_eq!(
        evaluator.call_function_by_name("macro_readSourcePath", Vec::new()),
        Err(EvalError::Trap(
            AstError::invalid(
                "MacroContext.getSourceFile",
                "source file snapshot is unavailable in this macro host",
            )
            .to_string()
        ))
    );
}
