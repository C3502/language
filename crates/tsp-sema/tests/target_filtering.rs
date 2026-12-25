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
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E1001")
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

fn filter_only(
    source: &str,
    target: CompilationTarget,
) -> (tsp_syntax::ast::SourceFile, tsp_diagnostics::DiagnosticBag) {
    let parsed = tsp_syntax::parse(tsp_diagnostics::SourceId(0), source);
    assert!(
        !parsed.diagnostics.has_errors(),
        "unexpected parse diagnostics: {:?}",
        parsed.diagnostics
    );
    let (filtered, diagnostics, _inactive) = filter_source_file_with_inactive(&parsed.file, target);
    (filtered, diagnostics)
}

fn filtered_function_names(filtered: &tsp_syntax::ast::SourceFile) -> Vec<String> {
    filtered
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

fn runtime_target(platform: PlatformTarget) -> CompilationTarget {
    target(platform, ArchitectureTarget::X64, EvaluationPhase::Runtime)
}

#[test]
fn distinct_signatures_with_same_name_and_arity_do_not_compete() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.Linux)
function overloaded(value: Int): Int {{ return value }}

@Platform(PlatformTarget.Linux)
function overloaded(value: String): String {{ return value }}

@Platform(PlatformTarget.Linux)
function return_differs(value: Int): Int {{ return value }}

@Platform(PlatformTarget.Linux)
function return_differs(value: Int): String {{ return \"s\" }}

@Platform(PlatformTarget.Linux)
function async_differs(): Int {{ return 1 }}

@Platform(PlatformTarget.Linux)
async function async_differs(): Int {{ return 1 }}

@Platform(PlatformTarget.Linux)
function generic<T extends Int>(): Int {{ return 1 }}

@Platform(PlatformTarget.Linux)
function generic<T extends String>(): Int {{ return 1 }}

class Holder {{
  @Platform(PlatformTarget.Linux)
  public visibility(): Int {{ return 1 }}

  @Platform(PlatformTarget.Linux)
  private visibility(): Int {{ return 2 }}
}}

interface Contract {{
  @Platform(PlatformTarget.Linux)
  pick(value: Int): Int;

  @Platform(PlatformTarget.Linux)
  pick(value: String): String;
}}
"
    );
    let (filtered, diagnostics) = filter_only(&source, runtime_target(PlatformTarget::Linux));
    assert!(
        diagnostics.is_empty(),
        "distinct signatures must not be reported as ambiguous: {:?}",
        diagnostics.iter().collect::<Vec<_>>()
    );
    let mut names = filtered_function_names(&filtered);
    names.sort();
    assert_eq!(
        names,
        vec![
            "async_differs",
            "async_differs",
            "generic",
            "generic",
            "overloaded",
            "overloaded",
            "return_differs",
            "return_differs",
        ]
    );

    let mut class_methods = Vec::new();
    let mut interface_methods = Vec::new();
    for item in &filtered.items {
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        let StmtKind::Decl(declaration) = &statement.kind else {
            continue;
        };
        match declaration.as_ref() {
            Declaration::Class(class) => {
                for member in &class.members {
                    if let tsp_syntax::ast::ClassMember::Method { name, .. } = member {
                        class_methods.push(name.name.clone());
                    }
                }
            }
            Declaration::Interface(interface) => {
                for member in &interface.members {
                    if let tsp_syntax::ast::InterfaceMember::Method { name, .. } = member {
                        interface_methods.push(name.name.clone());
                    }
                }
            }
            _ => {}
        }
    }
    assert_eq!(class_methods.len(), 2, "both class overloads must survive");
    assert_eq!(
        interface_methods.len(),
        2,
        "both interface overloads must survive"
    );
}

#[test]
fn identical_signatures_with_equal_conditions_still_conflict() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.Linux)
function same(value: Int): Int {{ return value }}

@Platform(PlatformTarget.Linux)
function same(value: Int): Int {{ return value }}
"
    );
    let (filtered, diagnostics) = filter_only(&source, runtime_target(PlatformTarget::Linux));
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E1001")
                && diagnostic
                    .message
                    .contains("ambiguous conditional implementation")),
        "expected E1001 for identical signatures, got {:?}",
        diagnostics.iter().collect::<Vec<_>>()
    );
    assert!(filtered_function_names(&filtered).is_empty());
}

#[test]
fn invalid_or_empty_conditional_arguments_are_diagnosed() {
    let source = format!(
        "{HEADER}
@Platform(\"bogus\")
function bogus_string(): Int {{ return 1 }}

@Platform()
function missing_argument(): Int {{ return 2 }}

@Platform
function bare_annotation(): Int {{ return 3 }}

@Architecture(7)
function non_target_argument(): Int {{ return 4 }}

@Evaluation(unknownEvaluation)
function unknown_identifier(): Int {{ return 5 }}
"
    );
    let (filtered, diagnostics) = filter_only(&source, runtime_target(PlatformTarget::Linux));
    let codes: Vec<Option<&str>> = diagnostics.iter().map(|d| d.code.as_deref()).collect();
    assert_eq!(codes, vec![Some("E1002"); 5]);
    let messages: Vec<&str> = diagnostics.iter().map(|d| d.message.as_str()).collect();
    assert!(messages[0].contains("unrecognized argument to `@Platform`"));
    assert!(messages[1].contains("requires at least one argument"));
    assert!(messages[2].contains("requires at least one argument"));
    assert!(messages[3].contains("unrecognized argument to `@Architecture`"));
    assert!(messages[4].contains("unrecognized argument to `@Evaluation`"));
    // Invalid arguments never constrain the condition, so the declarations are
    // not silently pruned.
    assert_eq!(filtered_function_names(&filtered).len(), 5);
}

#[test]
fn invalid_argument_beside_valid_argument_keeps_the_valid_mask() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.Linux, \"bogus\")
function mixed(): Int {{ return 1 }}
"
    );
    let (filtered, diagnostics) = filter_only(&source, runtime_target(PlatformTarget::Linux));
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(
        diagnostics.iter().next().map(|d| d.code.as_deref()),
        Some(Some("E1002"))
    );
    assert_eq!(filtered_function_names(&filtered), vec!["mixed"]);

    let (filtered, diagnostics) = filter_only(&source, runtime_target(PlatformTarget::Windows));
    assert_eq!(diagnostics.len(), 1);
    assert!(filtered_function_names(&filtered).is_empty());
}

#[test]
fn local_declarations_shadow_builtin_conditional_names() {
    // A local `enum PlatformTarget` must not be mistaken for the built-in enum.
    let source = "import { Platform, PlatformTarget } from \"std\"

enum PlatformTarget { MacOS }

@Platform(PlatformTarget.MacOS)
function local_enum(): Int { return 1 }
";
    let (filtered, diagnostics) = filter_only(source, runtime_target(PlatformTarget::Linux));
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E1002")
                && diagnostic
                    .message
                    .contains("unrecognized argument to `@Platform`")),
        "shadowed PlatformTarget must not be recognized: {:?}",
        diagnostics.iter().collect::<Vec<_>>()
    );
    // Because the bogus annotation is not applied, the function stays active.
    assert_eq!(filtered_function_names(&filtered), vec!["local_enum"]);

    // A local `function Platform` must not be mistaken for the built-in macro.
    let source = "import { Platform as P, PlatformTarget } from \"std\"

function P(value: Int): Int { return value }

@P(PlatformTarget.MacOS)
function local_macro(): Int { return 1 }
";
    let (filtered, diagnostics) = filter_only(source, runtime_target(PlatformTarget::Linux));
    assert!(
        diagnostics.is_empty(),
        "a shadowed macro alias is ignored, not treated as builtin: {:?}",
        diagnostics.iter().collect::<Vec<_>>()
    );
    assert_eq!(filtered_function_names(&filtered), vec!["P", "local_macro"]);

    // A user module import with the canonical enum name also shadows it.
    let source = "import { Platform } from \"std\"
import { PlatformTarget } from \"./fake\"

@Platform(PlatformTarget.MacOS)
function foreign_enum(): Int { return 1 }
";
    let (filtered, diagnostics) = filter_only(source, runtime_target(PlatformTarget::Linux));
    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.code.as_deref() == Some("E1002")),
        "foreign PlatformTarget import must shadow the builtin: {:?}",
        diagnostics.iter().collect::<Vec<_>>()
    );
    assert_eq!(filtered_function_names(&filtered), vec!["foreign_enum"]);
}

#[test]
fn ambiguous_groups_are_reported_in_deterministic_order() {
    let source = format!(
        "{HEADER}
@Platform(PlatformTarget.MacOS)
function zeta(): Int {{ return 1 }}

@Architecture(ArchitectureTarget.ARM64)
function zeta(): Int {{ return 2 }}

@Platform(PlatformTarget.MacOS)
function alpha(): Int {{ return 1 }}

@Architecture(ArchitectureTarget.ARM64)
function alpha(): Int {{ return 2 }}
"
    );
    let arm64 = target(
        PlatformTarget::MacOS,
        ArchitectureTarget::ARM64,
        EvaluationPhase::Runtime,
    );
    for _ in 0..4 {
        let (filtered, diagnostics) = filter_only(&source, arm64);
        let ambiguous: Vec<&str> = diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.code.as_deref() == Some("E1001"))
            .map(|diagnostic| diagnostic.message.as_str())
            .collect();
        assert_eq!(ambiguous.len(), 2, "expected two ambiguous groups");
        assert!(
            ambiguous[0].contains("`alpha`"),
            "first diagnostic should be alpha: {ambiguous:?}"
        );
        assert!(
            ambiguous[1].contains("`zeta`"),
            "second diagnostic should be zeta: {ambiguous:?}"
        );
        assert!(filtered_function_names(&filtered).is_empty());
    }
}

#[test]
fn unannotated_declarations_default_to_runtime_only() {
    let source = format!(
        "{HEADER}
class RuntimeClass {{
  method(): Int {{ return 1 }}
  field: Int = 1
}}

interface RuntimeInterface {{
  method(): Int;
  field: Int;
}}

enum RuntimeEnum {{ A }}

type RuntimeAlias = Int

@Evaluation(EvaluationTarget.CompileTime)
function compile_only(): Int {{ return 1 }}

function runtime_default(): Int {{ return 2 }}
"
    );
    let runtime = filter_only(&source, runtime_target(PlatformTarget::Linux));
    assert!(
        runtime.1.is_empty(),
        "unexpected diagnostics at runtime: {:?}",
        runtime.1.iter().collect::<Vec<_>>()
    );
    assert_eq!(filtered_function_names(&runtime.0), vec!["runtime_default"]);
    let runtime_statements = runtime
        .0
        .items
        .iter()
        .filter(|item| matches!(item, ModuleItem::Statement(_)))
        .count();
    assert_eq!(
        runtime_statements, 5,
        "class, interface, enum, type alias, and runtime function survive at runtime"
    );

    let compile_time = target(
        PlatformTarget::Linux,
        ArchitectureTarget::X64,
        EvaluationPhase::CompileTime,
    );
    let (filtered, diagnostics) = filter_only(&source, compile_time);
    assert!(
        diagnostics.is_empty(),
        "unexpected diagnostics at compile time: {:?}",
        diagnostics.iter().collect::<Vec<_>>()
    );
    // Only the explicitly compile-time function (and structural imports)
    // remain; unannotated declarations are runtime-only.
    assert_eq!(filtered_function_names(&filtered), vec!["compile_only"]);
    let declaration_names: Vec<&str> = filtered
        .items
        .iter()
        .filter_map(|item| match item {
            ModuleItem::Statement(statement) => Some(statement),
            _ => None,
        })
        .map(|statement| match &statement.kind {
            StmtKind::Decl(declaration) => match declaration.as_ref() {
                Declaration::Class(_) => "class",
                Declaration::Interface(_) => "interface",
                Declaration::Enum(_) => "enum",
                Declaration::TypeBlock(_) => "type-block",
                Declaration::Function(function) => {
                    if function.annotations.iter().any(|annotation| {
                        annotation
                            .name
                            .parts
                            .last()
                            .is_some_and(|part| part.name == "Evaluation")
                    }) {
                        "compile-function"
                    } else {
                        "function"
                    }
                }
                _ => "other",
            },
            StmtKind::TypeAlias(_) => "type-alias",
            _ => "statement",
        })
        .collect();
    assert_eq!(declaration_names, vec!["compile-function"]);
}
