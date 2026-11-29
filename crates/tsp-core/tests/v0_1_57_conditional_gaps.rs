use tsp::{
    check_with_target, filter_source_file, parse_syntax, Architecture, CompilationTarget,
    EvaluationPhase, Platform,
};

const BUILTIN_IMPORTS: &str = r#"import { Architecture, Evaluation, Platform } from "std/ast"
import { ArchitectureTarget, EvaluationTarget, PlatformTarget } from "std"
"#;

fn target(platform: Platform, architecture: Architecture) -> CompilationTarget {
    CompilationTarget {
        platform,
        architecture,
        evaluation: EvaluationPhase::Runtime,
    }
}

fn diagnostic_codes(source: &str, target: CompilationTarget) -> Vec<String> {
    let source = format!("{BUILTIN_IMPORTS}{source}");
    check_with_target(&source, target)
        .diagnostics
        .into_iter()
        .map(|diagnostic| diagnostic.diagnostic.code.clone().unwrap_or_default())
        .collect()
}

#[test]
fn ordinary_duplicate_signatures_are_reported_as_overloads() {
    let declarations = r#"
function value(): Number { return 1 }
function value(): Number { return 2 }
"#;
    for source in [
        declarations.to_owned(),
        format!("if (true) {{ {declarations} }}"),
    ] {
        let result = check_with_target(&source, target(Platform::Linux, Architecture::X64));
        assert!(
            result.diagnostics.iter().any(|diagnostic| diagnostic
                .diagnostic
                .message
                .contains("duplicate function overload `value`")),
            "{:#?}",
            result.diagnostics
        );
        assert!(
            result
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code() != "conditional-implementation-ambiguous"),
            "{:#?}",
            result.diagnostics
        );
    }
}

#[test]
fn two_unconditional_defaults_are_ambiguous() {
    let source = r#"
@Platform(PlatformTarget.Windows)
function value(): Number {
  return 0
}

function value(): Number {
  return 1
}

function value(): Number {
  return 2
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
fn conditional_macros_reject_non_function_non_import_targets() {
    let cases = [
        r#"
@Platform(PlatformTarget.Windows)
class Hidden {}
"#,
        r#"
@Architecture(ArchitectureTarget.X64)
enum Hidden { Value }
"#,
        r#"
@Evaluation(EvaluationTarget.CompileTime)
interface Hidden {}
"#,
        r#"
@Platform(PlatformTarget.Windows)
type Hidden = Number
"#,
    ];

    for case in cases {
        let codes = diagnostic_codes(case, target(Platform::Linux, Architecture::X64));
        assert!(
            codes
                .iter()
                .any(|code| code == "conditional-macro-invalid-target"),
            "{codes:?}\n{case}"
        );
    }
}

#[test]
fn nested_statements_are_filtered_recursively() {
    let source = r#"
namespace Outer {
  @Platform(PlatformTarget.Windows)
  export function hidden(): Number {
    return "windows"
  }

  @Platform(PlatformTarget.Linux)
  export function hidden(): Number {
    return 1
  }
}

if (true) {
  while (true) {
    for (let index = 0; index < 1; index++) {
      @Platform(PlatformTarget.Windows)
      function nested(): Number {
        return "windows"
      }

      @Platform(PlatformTarget.Linux)
      function nested(): Number {
        return 2
      }

      nested()
    }
  }
}

Outer.hidden()
"#;

    let linux = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert!(linux.is_empty(), "{linux:?}");

    let windows = diagnostic_codes(source, target(Platform::Windows, Architecture::X64));
    assert!(
        windows.iter().any(|code| code == "return-type-mismatch"),
        "{windows:?}"
    );
}

#[test]
fn nested_default_pairs_are_reported() {
    let source = r#"
if (true) {
  @Platform(PlatformTarget.Windows)
  function duplicate(): Number {
    return 0
  }

  function duplicate(): Number {
    return 1
  }

  function duplicate(): Number {
    return 2
  }
}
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
fn nested_conditional_macros_are_reported() {
    let source = r#"
while (true) {
  @Platform(PlatformTarget.Windows)
  class Hidden {}
}
"#;
    let codes = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert!(
        codes
            .iter()
            .any(|code| code == "conditional-macro-invalid-target"),
        "{codes:?}"
    );
}

#[test]
fn nested_filtering_preserves_parseable_source() {
    let source = format!(
        "{BUILTIN_IMPORTS}{}",
        r#"
if (true) {
  @Platform(PlatformTarget.Windows)
  function onlyWindows(): Number {
    return "windows"
  }
}
"#
    );
    let parsed = parse_syntax(&source).expect("source should parse");
    let filtered = filter_source_file(&parsed, target(Platform::Linux, Architecture::X64));
    let masked = filtered.masked_source(&source);
    assert_eq!(masked.len(), source.len());
    assert!(!masked.contains("onlyWindows"));
    parse_syntax(&masked).expect("filtered source should parse");
}

#[test]
fn explicitly_listing_every_platform_is_equivalent_to_omitting_the_dimension() {
    let source = r#"
@Architecture(ArchitectureTarget.X64)
function value(): Number { return 1 }

@Platform(PlatformTarget.Windows, PlatformTarget.MacOS, PlatformTarget.Linux,
          PlatformTarget.Android, PlatformTarget.IOS, PlatformTarget.HarmonyOS,
          PlatformTarget.OpenHarmony, PlatformTarget.FreeBSD)
@Architecture(ArchitectureTarget.X64)
function value(): Number { return 2 }
"#;
    assert_eq!(
        diagnostic_codes(source, target(Platform::Linux, Architecture::X64)),
        ["conditional-implementation-ambiguous"]
    );
}

#[test]
fn filters_conditional_functions_in_function_and_method_bodies() {
    let source = r#"
function outer(): Number {
  @Platform(PlatformTarget.Windows)
  function local(): Number { return missing }

  @Platform(PlatformTarget.Linux)
  function local(): Number { return 1 }

  return local()
}

class Subject {
  method(): Number {
    @Platform(PlatformTarget.Windows)
    function local(): Number { return missing }

    @Platform(PlatformTarget.Linux)
    function local(): Number { return 2 }

    return local()
  }
}
"#;
    let codes = diagnostic_codes(source, target(Platform::Linux, Architecture::X64));
    assert!(codes.is_empty(), "{codes:?}");
}

#[test]
fn compile_time_selection_keeps_unrestricted_imports_and_excludes_runtime_defaults() {
    let source = format!(
        "{BUILTIN_IMPORTS}{}",
        r#"
function value(): Number { return missing }

@Evaluation(EvaluationTarget.CompileTime)
function value(): Number { return 1 }

function runtimeOnly(): Number { return missing }

value()
"#
    );
    let result = check_with_target(
        &source,
        CompilationTarget {
            evaluation: EvaluationPhase::CompileTime,
            ..target(Platform::Linux, Architecture::X64)
        },
    );
    assert!(result.diagnostics.is_empty(), "{:#?}", result.diagnostics);
}
