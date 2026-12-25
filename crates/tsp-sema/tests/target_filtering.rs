//! Integration tests for conditional compilation (`@Platform`,
//! `@Architecture`, `@Evaluation`).

use tsp_diagnostics::render_all;
use tsp_sema::{
    check_file_with_target, ArchitectureTarget, CompilationTarget, EvaluationPhase, PlatformTarget,
    TypeCheckOutput,
};
use tsp_syntax::ast::{Declaration, ModuleItem, StmtKind};

fn target(
    platform: PlatformTarget,
    architecture: ArchitectureTarget,
    evaluation: EvaluationPhase,
) -> CompilationTarget {
    CompilationTarget {
        platform,
        architecture,
        evaluation,
    }
}

fn check_at(source: &str, target: CompilationTarget) -> TypeCheckOutput {
    check_file_with_target("/entry.tsp", source, target)
}

fn render(output: &TypeCheckOutput) -> String {
    render_all(&output.all_diagnostics(), &output.analysis.sources)
}

fn assert_clean(output: &TypeCheckOutput) {
    assert!(
        !output.has_errors(),
        "expected a clean check, got:\n{}",
        render(output)
    );
}

fn function_names(output: &TypeCheckOutput) -> Vec<String> {
    let module = output
        .analysis
        .modules
        .module(output.analysis.modules.entry);
    module
        .ast
        .items
        .iter()
        .filter_map(|item| {
            let ModuleItem::Statement(statement) = item else {
                return None;
            };
            let StmtKind::Decl(declaration) = &statement.kind else {
                return None;
            };
            let Declaration::Function(function) = declaration.as_ref() else {
                return None;
            };
            function.name.as_ref().map(|name| name.name.clone())
        })
        .collect()
}

const HEADER: &str = "import { Platform, PlatformTarget, Architecture, ArchitectureTarget, Evaluation, EvaluationTarget } from \"std\"\n";

#[test]
fn selects_platform_specific_implementation() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.MacOS)
function platform(): String {{ return \"macos\" }}

@Platform(PlatformTarget.Linux)
function platform(): String {{ return \"linux\" }}
"
    );
    let macos = check_at(
        &source,
        target(
            PlatformTarget::MacOS,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&macos);
    assert_eq!(function_names(&macos), vec!["platform"]);
    let linux = check_at(
        &source,
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&linux);
    assert_eq!(function_names(&linux), vec!["platform"]);
}

#[test]
fn same_dimension_arguments_and_repeated_annotations_union() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.MacOS, PlatformTarget.Linux)
function multi(): Int {{ return 1 }}

@Platform(PlatformTarget.Windows)
@Platform(PlatformTarget.Android)
function repeated(): Int {{ return 2 }}
"
    );
    let linux = check_at(
        &source,
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&linux);
    assert_eq!(function_names(&linux), vec!["multi"]);

    let android = check_at(
        &source,
        target(
            PlatformTarget::Android,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&android);
    assert_eq!(function_names(&android), vec!["repeated"]);

    let freebsd = check_at(
        &source,
        target(
            PlatformTarget::FreeBSD,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&freebsd);
    assert!(function_names(&freebsd).is_empty());
}

#[test]
fn dimensions_intersect_and_unwritten_dimension_matches_everything() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.Linux)
@Architecture(ArchitectureTarget.ARM64)
function on_linux(): Int {{ return 1 }}

@Platform(PlatformTarget.Linux)
function on_linux(): Int {{ return 2 }}
"
    );
    let linux_arm = check_at(
        &source,
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::ARM64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&linux_arm);
    assert_eq!(function_names(&linux_arm), vec!["on_linux"]);

    let linux_x64 = check_at(
        &source,
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&linux_x64);
    assert_eq!(function_names(&linux_x64), vec!["on_linux"]);
}

#[test]
fn evaluation_defaults_to_runtime_and_compile_time_is_filtered_out() {
    let source = format!(
        "{HEADER}
@Evaluation(EvaluationTarget.CompileTime)
function compile_only(): Int {{ return 1 }}

function runtime_default(): Int {{ return 2 }}
"
    );
    let runtime = check_at(
        &source,
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&runtime);
    assert_eq!(function_names(&runtime), vec!["runtime_default"]);

    let compile_time = check_at(
        &source,
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::X64,
            EvaluationPhase::CompileTime,
        ),
    );
    assert_clean(&compile_time);
    assert_eq!(function_names(&compile_time), vec!["compile_only"]);
}

#[test]
fn unselected_import_does_not_enter_module_graph() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.Windows)
import {{ openFile }} from \"./native/windows\"

export function main(): Int {{ return 0 }}
"
    );
    let linux = check_at(
        &source,
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&linux);
    assert!(
        linux
            .analysis
            .modules
            .iter()
            .all(|module| !module.path.contains("windows")),
        "conditional import should not enter the module graph"
    );
}

#[test]
fn import_alias_is_recognized() {
    let source = "import { Platform as P, PlatformTarget as PT } from \"std\"

@P(PT.MacOS)
function selected(): Int { return 1 }
";
    let macos = check_at(
        source,
        target(
            PlatformTarget::MacOS,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&macos);
    assert_eq!(function_names(&macos), vec!["selected"]);
    let linux = check_at(
        source,
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&linux);
    assert!(function_names(&linux).is_empty());
}

#[test]
fn unconditional_default_fallback_is_selected_when_no_specific_matches() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.MacOS)
function platform(): String {{ return \"macos\" }}

function platform(): String {{ return \"default\" }}
"
    );
    let macos = check_at(
        &source,
        target(
            PlatformTarget::MacOS,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&macos);
    assert_eq!(function_names(&macos), vec!["platform"]);

    let linux = check_at(
        &source,
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&linux);
    assert_eq!(function_names(&linux), vec!["platform"]);
}

#[test]
fn incomparable_matching_implementations_report_ambiguity() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.MacOS)
function conflict(): Int {{ return 1 }}

@Architecture(ArchitectureTarget.ARM64)
function conflict(): Int {{ return 2 }}
"
    );
    let ambiguous = check_at(
        &source,
        target(
            PlatformTarget::MacOS,
            ArchitectureTarget::ARM64,
            EvaluationPhase::Runtime,
        ),
    );
    assert!(ambiguous.has_errors());
    assert!(
        ambiguous
            .all_diagnostics()
            .iter()
            .any(|diagnostic| diagnostic.code == Some("E1001")
                && diagnostic
                    .message
                    .contains("ambiguous conditional implementation")),
        "expected E1001 ambiguity diagnostic, got:\n{}",
        render(&ambiguous)
    );

    let non_conflicting = check_at(
        &source,
        target(
            PlatformTarget::MacOS,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&non_conflicting);
    assert_eq!(function_names(&non_conflicting), vec!["conflict"]);
}

#[test]
fn most_specific_implementation_wins() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.Linux)
function pick(): Int {{ return 1 }}

@Platform(PlatformTarget.Linux)
@Architecture(ArchitectureTarget.ARM64)
function pick(): Int {{ return 2 }}

function pick(): Int {{ return 3 }}
"
    );
    let linux_arm = check_at(
        &source,
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::ARM64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&linux_arm);
    assert_eq!(function_names(&linux_arm), vec!["pick"]);
    let module = linux_arm
        .analysis
        .modules
        .module(linux_arm.analysis.modules.entry);
    let declaration_count = module
        .ast
        .items
        .iter()
        .filter(|item| matches!(item, ModuleItem::Statement(_)))
        .count();
    assert_eq!(declaration_count, 1);
}

#[test]
fn conditions_prune_statements_and_class_members() {
    let source = format!(
        "{HEADER}
class Config {{
  @Platform(PlatformTarget.Linux)
  value(): Int {{ return 1 }}

  @Platform(PlatformTarget.Windows)
  value(): Int {{ return 2 }}

  @Platform(PlatformTarget.Windows)
  winOnly(): Int {{ return 3 }}
}}
"
    );
    let linux = check_at(
        source.as_str(),
        target(
            PlatformTarget::Linux,
            ArchitectureTarget::X64,
            EvaluationPhase::Runtime,
        ),
    );
    assert_clean(&linux);
    let module = linux.analysis.modules.module(linux.analysis.modules.entry);
    let mut method_names = Vec::new();
    for item in &module.ast.items {
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        let StmtKind::Decl(declaration) = &statement.kind else {
            continue;
        };
        let Declaration::Class(class) = declaration.as_ref() else {
            continue;
        };
        for member in &class.members {
            if let tsp_syntax::ast::ClassMember::Method { name, .. } = member {
                method_names.push(name.name.clone());
            }
        }
    }
    assert_eq!(method_names, vec!["value"]);
}
