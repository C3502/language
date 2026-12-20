use tsp::project::{check_modules_with_target, ProjectSource};
use tsp::{
    check_with_target, filter_source_file, parse_syntax, Architecture, CompilationTarget,
    EvaluationPhase, Platform,
};

const BUILTIN_IMPORTS: &str = r#"import { Architecture, Evaluation, Platform } from "std"
import { ArchitectureTarget, EvaluationTarget, PlatformTarget } from "std"
"#;

fn target(platform: Platform, architecture: Architecture) -> CompilationTarget {
    CompilationTarget {
        platform,
        architecture,
        evaluation: EvaluationPhase::Runtime,
    }
}

fn with_builtin_imports(source: &str) -> String {
    if source.contains("annotation Platform") {
        source.to_owned()
    } else {
        format!("{BUILTIN_IMPORTS}{source}")
    }
}

fn diagnostic_codes(source: &str, target: CompilationTarget) -> Vec<String> {
    check_with_target(&with_builtin_imports(source), target)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.code().to_owned())
        .collect()
}

#[test]
fn conditional_imports_only_enter_matching_module_graphs() {
    let sources = [ProjectSource::new(
        "src/main.tsp",
        format!(
            "{BUILTIN_IMPORTS}{}",
            r#"
@Platform(PlatformTarget.Windows)
import { open } from "./missing"
"#
        ),
    )];
    let windows = check_modules_with_target(&sources, target(Platform::Windows, Architecture::X64));
    assert!(windows
        .iter()
        .any(|diagnostic| diagnostic.diagnostic.code.as_deref() == Some("module-not-found")));

    let linux = check_modules_with_target(&sources, target(Platform::Linux, Architecture::X64));
    assert!(linux.is_empty(), "{linux:?}");
}

#[test]
fn inactive_imports_are_still_parsed() {
    let codes = diagnostic_codes(
        r#"
@Platform(PlatformTarget.Windows)
import { open } from
"#,
        target(Platform::Linux, Architecture::X64),
    );
    assert_eq!(codes, ["parse-error"]);
}

#[test]
fn conditional_functions_select_the_matching_body() {
    let source = r#"
@Platform(PlatformTarget.Windows)
function platformName(): Int {
  return "windows"
}

@Platform(PlatformTarget.Linux)
function platformName(): Int {
  return 2
}

platformName()
"#;

    let linux = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert!(linux.is_empty(), "{linux:?}");

    let windows = diagnostic_codes(source, target(Platform::Windows, Architecture::X64));
    assert_eq!(windows, ["return-type-mismatch"]);
}

#[test]
fn inactive_conditional_code_skips_ordinary_annotation_and_name_validation() {
    let annotation_source = r#"
@Platform(PlatformTarget.Windows)
function windowsOnly(): void {
  @Unknown
  class Hidden {}
}
"#;
    let name_source = r#"
@Platform(PlatformTarget.Windows)
function windowsOnly(): void {
  const value: Missing = missing
}
"#;

    for source in [annotation_source, name_source] {
        let linux = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
        assert!(linux.is_empty(), "{linux:?}");
    }

    let windows = diagnostic_codes(
        annotation_source,
        target(Platform::Windows, Architecture::X64),
    );
    assert!(
        windows.iter().any(|code| code == "unknown-annotation"),
        "{windows:?}"
    );
    let windows = diagnostic_codes(name_source, target(Platform::Windows, Architecture::X64));
    assert!(
        windows
            .iter()
            .any(|code| code == "unknown-name" || code == "unknown-type"),
        "{windows:?}"
    );
}

#[test]
fn invalid_conditional_arguments_are_reported_before_selection() {
    let source = r#"
@Platform("windows")
function invalid(): void {}
"#;
    let result = check_with_target(
        &with_builtin_imports(source),
        target(Platform::Linux, Architecture::X64),
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.diagnostic.message.contains("PlatformTarget") }),
        "{:?}",
        result
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
    );
}

#[test]
fn unconditional_function_is_the_fallback() {
    let source = r#"
@Platform(PlatformTarget.Windows)
function value(): Int {
  return "windows"
}

function value(): Int {
  return 3
}

value()
"#;

    let windows = diagnostic_codes(source, target(Platform::Windows, Architecture::X64));
    assert_eq!(windows, ["return-type-mismatch"]);

    let linux = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert!(linux.is_empty(), "{linux:?}");
}

#[test]
fn strict_containment_selects_the_most_specific_implementation() {
    let source = r#"
@Platform(PlatformTarget.Windows)
function native(): Int {
  return 1
}

@Platform(PlatformTarget.Windows)
@Architecture(ArchitectureTarget.X64)
function native(): Int {
  return "x64"
}

native()
"#;

    let x64 = diagnostic_codes(source, target(Platform::Windows, Architecture::X64));
    assert_eq!(x64, ["return-type-mismatch"]);

    let arm64 = diagnostic_codes(source, target(Platform::Windows, Architecture::ARM64));
    assert!(arm64.is_empty(), "{arm64:?}");
}

#[test]
fn equivalent_or_incomparable_matches_report_ambiguity() {
    let equivalent = r#"
@Platform(PlatformTarget.Windows)
@Architecture(ArchitectureTarget.X64)
function value(): Int {
  return 1
}

@Architecture(ArchitectureTarget.X64)
@Platform(PlatformTarget.Windows)
function value(): Int {
  return 2
}

value()
"#;
    let codes = diagnostic_codes(equivalent, target(Platform::Windows, Architecture::X64));
    assert!(
        codes
            .iter()
            .any(|code| code == "conditional-implementation-ambiguous"),
        "{codes:?}"
    );

    let incomparable = r#"
@Platform(PlatformTarget.Windows)
function value(): Int {
  return 1
}

@Architecture(ArchitectureTarget.X64)
function value(): Int {
  return 2
}

value()
"#;
    let codes = diagnostic_codes(incomparable, target(Platform::Windows, Architecture::X64));
    assert!(
        codes
            .iter()
            .any(|code| code == "conditional-implementation-ambiguous"),
        "{codes:?}"
    );
}

#[test]
fn conditional_groups_allow_at_most_one_default_implementation() {
    let source = r#"
@Platform(PlatformTarget.Windows)
function value(): Int {
  return 1
}

function value(): Int {
  return 2
}

function value(): Int {
  return 3
}

value()
"#;
    let codes = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert!(
        codes
            .iter()
            .any(|code| code == "conditional-implementation-ambiguous"),
        "{codes:?}"
    );
}

#[test]
fn conditional_groups_reject_inconsistent_return_types() {
    let source = r#"
@Platform(PlatformTarget.Windows)
function value(): Int {
  return 1
}

@Platform(PlatformTarget.Windows)
function value(): String {
  return "windows"
}
"#;
    let codes = diagnostic_codes(source, target(Platform::Windows, Architecture::X64));
    assert_eq!(codes, ["conditional-implementation-signature-mismatch"]);
}

#[test]
fn conditional_groups_alpha_normalize_generic_names() {
    let source = r#"
@Platform(PlatformTarget.Windows)
function value<T extends Int>(input: T): T {
  return input
}

@Platform(PlatformTarget.Windows)
function value<U extends Int>(item: U): U {
  return item
}
"#;
    let codes = diagnostic_codes(source, target(Platform::Windows, Architecture::X64));
    assert_eq!(codes, ["conditional-implementation-ambiguous"]);
}

#[test]
fn conditional_groups_reject_inconsistent_generic_constraints() {
    let source = r#"
@Platform(PlatformTarget.Windows)
function value<T extends Int>(input: T): T {
  return input
}

@Platform(PlatformTarget.Windows)
function value<T extends String>(input: T): T {
  return input
}
"#;
    let codes = diagnostic_codes(source, target(Platform::Windows, Architecture::X64));
    assert_eq!(codes, ["conditional-implementation-signature-mismatch"]);
}

#[test]
fn calls_without_a_matching_implementation_report_a_specific_error() {
    let source = r#"
@Platform(PlatformTarget.Windows)
function onlyWindows(): Int {
  return 1
}

onlyWindows()
"#;
    let codes = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert_eq!(codes, ["conditional-implementation-unavailable"]);
}

#[test]
fn namespace_functions_use_the_same_selection_rules() {
    let selected = r#"
namespace Native {
  @Platform(PlatformTarget.Windows)
  export function openFile(): Int {
    return "windows"
  }

  @Platform(PlatformTarget.Linux)
  export function openFile(): Int {
    return 1
  }
}

Native.openFile()
"#;
    let linux = diagnostic_codes(selected, target(Platform::Linux, Architecture::X64));
    assert!(linux.is_empty(), "{linux:?}");

    let unavailable = r#"
namespace Native {
  @Platform(PlatformTarget.Windows)
  export function openFile(): void {}
}

Native.openFile()
"#;
    let codes = diagnostic_codes(unavailable, target(Platform::Linux, Architecture::X64));
    assert_eq!(codes, ["conditional-implementation-unavailable"]);
}

#[test]
fn unspecified_evaluation_is_runtime_only() {
    let source = r#"
@Evaluation(EvaluationTarget.CompileTime)
function compileOnly(): Int {
  return 1
}

compileOnly()
"#;
    let codes = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert_eq!(codes, ["conditional-implementation-unavailable"]);
}

#[test]
fn local_annotations_shadow_conditional_builtin_names() {
    let source = r#"
annotation Platform {
  constructor() {}
}

@Platform
function customAnnotated(): Int {
  return 1
}

customAnnotated()
"#;
    let codes = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn filtered_source_masks_inactive_code_without_moving_spans() {
    let source = with_builtin_imports(
        r#"@Platform(PlatformTarget.Windows)
function native(): Int {
  const windowsOnly = 1
  return windowsOnly
}

@Platform(PlatformTarget.Linux)
function native(): Int {
  const linuxOnly = 2
  return linuxOnly
}

native()
"#,
    );
    let source_file = parse_syntax(&source).expect("parse source");
    let filtered = filter_source_file(&source_file, target(Platform::Linux, Architecture::X64));
    let masked = filtered.masked_source(&source);

    assert_eq!(masked.len(), source.len());
    assert_eq!(masked.lines().count(), source.lines().count());
    assert!(!masked.contains("windowsOnly"));
    assert!(!masked.contains("PlatformTarget.Windows"));
    assert!(masked.contains("linuxOnly"));
    assert!(masked.contains("PlatformTarget.Linux"));
}

#[test]
fn unmatched_conditional_implementations_do_not_create_ambiguity() {
    let source = r#"
@Platform(PlatformTarget.Windows)
@Architecture(ArchitectureTarget.ARM64)
function native(): Int {
  return "arm64"
}

@Platform(PlatformTarget.Windows)
function native(): Int {
  return 1
}

native()
"#;

    let x64 = diagnostic_codes(source, target(Platform::Windows, Architecture::X64));
    assert!(x64.is_empty(), "{x64:?}");

    let arm64 = diagnostic_codes(source, target(Platform::Windows, Architecture::ARM64));
    assert_eq!(arm64, ["return-type-mismatch"]);
}

#[test]
fn compile_time_keeps_runtime_declarations_but_rejects_calls() {
    let source = with_builtin_imports(
        r#"
function runtimeOnly(): Int {
  return missing
}
"#,
    );
    let parsed = parse_syntax(&source).expect("parse source");
    let filtered = filter_source_file(
        &parsed,
        CompilationTarget {
            evaluation: EvaluationPhase::CompileTime,
            ..target(Platform::Linux, Architecture::X64)
        },
    );
    let declarations = filtered
        .source_file
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            tsp::ast::StatementKind::Interface(interface) => Some(interface),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        declarations.len(),
        1,
        "runtime declaration must remain visible"
    );
    assert_eq!(declarations[0].name.name, "runtimeOnly");
    let masked = filtered.masked_source(&source);
    assert!(!masked.contains("missing"));
    assert!(masked.contains("runtimeOnly"));

    let called = with_builtin_imports(
        r#"
function runtimeOnly(): Int {
  return 1
}

runtimeOnly()
"#,
    );
    let result = check_with_target(
        &called,
        CompilationTarget {
            evaluation: EvaluationPhase::CompileTime,
            ..target(Platform::Linux, Architecture::X64)
        },
    );
    assert!(
        result
            .diagnostics
            .iter()
            .any(|diagnostic| { diagnostic.code() == "conditional-implementation-unavailable" }),
        "{:?}",
        result
            .diagnostics
            .iter()
            .map(|diagnostic| diagnostic.diagnostic.to_string())
            .collect::<Vec<_>>()
    );
}

#[test]
fn hidden_conditional_code_inside_nested_blocks_skips_macros() {
    let source = r#"
import type { ImportDeclaration } from "std/ast"

macro WrongTarget(target: ImportDeclaration): ImportDeclaration {
  return target
}

function active(): void {
  @Platform(PlatformTarget.Windows)
  function hidden(): void {
    if (true) {
      @WrongTarget
      class Hidden {}
    }
  }
}
"#;

    let linux = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert!(linux.is_empty(), "{linux:?}");

    let windows = diagnostic_codes(source, target(Platform::Windows, Architecture::X64));
    assert!(
        windows.iter().any(|code| code == "macro-target-mismatch"),
        "{windows:?}"
    );
}

#[test]
fn hidden_conditional_code_inside_arrow_and_match_bodies_skips_name_resolution() {
    let source = r#"
@Platform(PlatformTarget.Windows)
function hidden(): Int {
  const callback = () => {
    const value: MissingType = missingValue
  }

  return match (1) {
    1 => {
      class MatchHidden {}
      missingValue
    }
    _ => 2
  }
}
"#;

    let linux = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert!(linux.is_empty(), "{linux:?}");

    let windows = diagnostic_codes(source, target(Platform::Windows, Architecture::X64));
    assert!(
        windows.iter().any(|code| code == "unknown-type"),
        "{windows:?}"
    );
    assert!(
        windows
            .iter()
            .filter(|code| *code == "semantic-error")
            .count()
            >= 2,
        "{windows:?}"
    );
}

#[test]
fn macro_context_returns_numeric_target_enum_members() {
    use std::fs;

    use tsp::ast::StatementKind;
    use tsp::expand_project_with_target;

    let root = std::env::temp_dir().join(format!(
        "tsp-conditional-target-macro-{}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("create temporary project");
    let source = r#"
import type { ClassDeclaration } from "std/ast"
import { useMacroContext } from "std/ast"
import { ArchitectureTarget, PlatformTarget } from "std"

macro Pick(target: ClassDeclaration): ClassDeclaration {
  const context = useMacroContext()
  if (context.getPlatformTarget() === PlatformTarget.MacOS &&
      context.getArchitectureTarget() === ArchitectureTarget.ARM64) {
    return quote { class MacArm {} }
  }
  return quote { class Other {} }
}

@Pick
class Original {}
"#;
    fs::write(root.join("main.tsp"), source).expect("write temporary project");

    let expanded = expand_project_with_target(
        &root,
        "main.tsp",
        CompilationTarget {
            platform: Platform::MacOS,
            architecture: Architecture::ARM64,
            evaluation: EvaluationPhase::Runtime,
        },
    )
    .expect("expand macro with explicit target");
    let names = expanded
        .statements
        .iter()
        .filter_map(|statement| match &statement.kind {
            StatementKind::Class(class) => Some(class.name.name.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert!(names.contains(&"MacArm"), "{names:?}");
    let _ = fs::remove_dir_all(root);
}
