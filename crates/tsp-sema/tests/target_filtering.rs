//! Integration tests for conditional compilation (`@Platform`,
//! `@Architecture`, `@Evaluation`).

use tsp_diagnostics::render_all;
use tsp_sema::{
    check_file_with_target, filter_source_file_with_inactive, ArchitectureTarget,
    CompilationTarget, EvaluationPhase, PlatformTarget, TypeCheckOutput,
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

#[test]
fn inactive_regions_cover_annotations_and_pair_with_representative_targets() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.Linux)
function linuxFn(): String {{ return \"linux\" }}

@Architecture(ArchitectureTarget.ARM64)
function armFn(): String {{ return \"arm\" }}

@Evaluation(EvaluationTarget.CompileTime)
function compileOnly(): String {{ return \"compile\" }}

@Platform(PlatformTarget.MacOS)
function linuxFn(): String {{ return \"macos\" }}
"
    );
    let host = target(
        PlatformTarget::MacOS,
        ArchitectureTarget::X64,
        EvaluationPhase::Runtime,
    );
    let parsed = tsp_syntax::parse(tsp_diagnostics::SourceId(0), &source);
    assert!(
        !parsed.diagnostics.has_errors(),
        "unexpected parse diagnostics: {:?}",
        parsed.diagnostics
    );
    let (_filtered, diagnostics, regions) = filter_source_file_with_inactive(&parsed.file, host);
    assert!(
        diagnostics.is_empty(),
        "unexpected conditional diagnostics: {:?}",
        diagnostics.iter().collect::<Vec<_>>()
    );

    let covered: Vec<&str> = regions
        .iter()
        .map(|region| &source[region.span.start as usize..region.span.end as usize])
        .collect();
    assert_eq!(covered.len(), 3, "unexpected inactive regions: {covered:?}");
    assert!(
        covered[0].starts_with("@Platform(PlatformTarget.Linux)") && covered[0].ends_with('}'),
        "platform region must cover annotation and body: {:?}",
        covered[0]
    );
    assert!(
        covered[1].starts_with("@Architecture(ArchitectureTarget.ARM64)")
            && covered[1].ends_with('}'),
        "architecture region must cover annotation and body: {:?}",
        covered[1]
    );
    assert!(
        covered[2].starts_with("@Evaluation(EvaluationTarget.CompileTime)")
            && covered[2].ends_with('}'),
        "evaluation region must cover annotation and body: {:?}",
        covered[2]
    );

    let linux = regions[0]
        .active_target
        .expect("satisfiable platform condition");
    assert_eq!(linux.platform, PlatformTarget::Linux);
    assert_eq!(linux.architecture, host.architecture);
    assert_eq!(linux.evaluation, host.evaluation);

    let arm = regions[1]
        .active_target
        .expect("satisfiable architecture condition");
    assert_eq!(arm.platform, host.platform);
    assert_eq!(arm.architecture, ArchitectureTarget::ARM64);
    assert_eq!(arm.evaluation, host.evaluation);

    let compile_time = regions[2]
        .active_target
        .expect("satisfiable evaluation condition");
    assert_eq!(compile_time.platform, host.platform);
    assert_eq!(compile_time.architecture, host.architecture);
    assert_eq!(compile_time.evaluation, EvaluationPhase::CompileTime);
}

#[test]
fn shadowed_implementations_record_a_target_where_they_are_active() {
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
    let host = target(
        PlatformTarget::Linux,
        ArchitectureTarget::X64,
        EvaluationPhase::Runtime,
    );
    let parsed = tsp_syntax::parse(tsp_diagnostics::SourceId(0), &source);
    let (_filtered, diagnostics, regions) = filter_source_file_with_inactive(&parsed.file, host);
    assert!(
        diagnostics.is_empty(),
        "unexpected conditional diagnostics: {:?}",
        diagnostics.iter().collect::<Vec<_>>()
    );

    // The ARM64-specific overload is inactive on X64 and can be sampled as
    // ARM64 Linux; the unannotated fallback is shadowed by the Linux overload
    // and is active on a non-Linux platform.
    assert_eq!(regions.len(), 2, "unexpected inactive regions: {regions:?}");
    let arm64 = regions[0]
        .active_target
        .expect("ARM64 overload is satisfiable");
    assert_eq!(arm64.platform, PlatformTarget::Linux);
    assert_eq!(arm64.architecture, ArchitectureTarget::ARM64);
    let fallback = regions[1]
        .active_target
        .expect("fallback overload is active on another platform");
    assert_ne!(fallback.platform, PlatformTarget::Linux);
}
