use tsp::project::ProjectSource;
use tsp::{
    check_project_sources, check_project_sources_with_target, Architecture, CheckPhase,
    CompilationTarget, EvaluationPhase, Platform,
};

fn marker(expression: &str, expected: u32) -> String {
    format!(
        r#"
annotation Marker {{
  constructor(public value: {expected}) {{}}
}}

@Marker({expression})
class Subject {{}}
"#
    )
}

fn assert_clean(sources: &[ProjectSource]) {
    let diagnostics = check_project_sources(sources);
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn runtime_project_check_evaluates_the_compile_time_implementation_for_the_target() {
    let library = ProjectSource::new(
        "platform.tsp",
        r#"
import { Architecture, ArchitectureTarget, Evaluation, EvaluationTarget, Platform, PlatformTarget } from "std"

@Evaluation(EvaluationTarget.CompileTime)
@Platform(PlatformTarget.Linux)
@Architecture(ArchitectureTarget.X64)
export function value(): Number { return 37 }

@Evaluation(EvaluationTarget.CompileTime)
@Platform(PlatformTarget.Linux)
export function value(): Number { return 19 }

@Evaluation(EvaluationTarget.CompileTime)
@Platform(PlatformTarget.Windows)
export function value(): Number { return 51 }
"#,
    );

    for (platform, architecture, expected) in [
        (Platform::Linux, Architecture::X64, 37),
        (Platform::Linux, Architecture::ARM64, 19),
        (Platform::Windows, Architecture::X64, 51),
    ] {
        let target = CompilationTarget {
            platform,
            architecture,
            evaluation: EvaluationPhase::Runtime,
        };
        let main = ProjectSource::new(
            "main.tsp",
            format!(
                "import {{ value }} from \"./platform\"\n{}",
                marker("value()", expected)
            ),
        );
        let diagnostics = check_project_sources_with_target(&[library.clone(), main], target);
        assert!(diagnostics.is_empty(), "{target}: {diagnostics:#?}");
    }
}

#[test]
fn standalone_check_selects_a_compile_time_implementation_for_annotations() {
    let source = format!(
        r#"
import {{ Evaluation, EvaluationTarget, Platform, PlatformTarget }} from "std"

@Evaluation(EvaluationTarget.CompileTime)
@Platform(PlatformTarget.Linux)
function value(): Number {{ return 5 }}

@Evaluation(EvaluationTarget.CompileTime)
@Platform(PlatformTarget.Windows)
function value(): Number {{ return 19 }}
{}
"#,
        marker("value()", 19)
    );
    let target = CompilationTarget {
        platform: Platform::Windows,
        architecture: Architecture::X64,
        evaluation: EvaluationPhase::Runtime,
    };
    let diagnostics = tsp::check_with_target(&source, target).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}

#[test]
fn compile_time_function_calls_an_esm_namespace_member() {
    let library = ProjectSource::new(
        "helpers.tsp",
        r#"
import { Evaluation, EvaluationTarget } from "std"

@Evaluation(EvaluationTarget.CompileTime)
export function helper(value: Number): Number { return value + 5 }

let runtimeInitializer = 1 / 0
"#,
    );
    let main = ProjectSource::new(
        "main.tsp",
        format!(
            r#"
import {{ Evaluation, EvaluationTarget }} from "std"
import * as Lib from "./helpers"

@Evaluation(EvaluationTarget.CompileTime)
function value(): Number {{ return Lib.helper(16) }}
{}
"#,
            marker("value()", 21)
        ),
    );
    assert_clean(&[library, main]);
}

#[test]
fn compile_time_function_evaluates_imported_constants_in_their_defining_module() {
    let constants = ProjectSource::new(
        "constants.tsp",
        r#"
const OFFSET: Number = 5
export const BASE: Number = OFFSET + 12
export const STEP: Number = BASE + 4
"#,
    );
    let barrel = ProjectSource::new(
        "barrel.tsp",
        r#"export { BASE as start, STEP as step } from "./constants""#,
    );
    let main = ProjectSource::new(
        "main.tsp",
        format!(
            r#"
import {{ Evaluation, EvaluationTarget }} from "std"
import {{ start as base }} from "./barrel"
import * as Config from "./barrel"

@Evaluation(EvaluationTarget.CompileTime)
function value(): Number {{
  const OFFSET = 100
  return base + Config.step + OFFSET
}}
{}
"#,
            marker("value()", 138)
        ),
    );
    assert_clean(&[constants, barrel, main]);
}

#[test]
fn compile_time_imported_constant_cycles_are_diagnosed() {
    let sources = [
        ProjectSource::new(
            "first.tsp",
            r#"
import * as Second from "./second"
export const FIRST: Number = Second.SECOND
"#,
        ),
        ProjectSource::new(
            "second.tsp",
            r#"
import { FIRST as again } from "./first"
export const SECOND: Number = again
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            format!(
                r#"
import {{ Evaluation, EvaluationTarget }} from "std"
import {{ FIRST }} from "./first"

@Evaluation(EvaluationTarget.CompileTime)
function value(): Number {{ return FIRST }}
{}
"#,
                marker("value()", 0)
            ),
        ),
    ];
    let diagnostics = check_project_sources(&sources);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Validate
                && diagnostic.diagnostic.code.as_deref() == Some("compile-time-evaluation")
                && diagnostic.diagnostic.message.contains("constant cycle")
        }),
        "{diagnostics:#?}"
    );
}
