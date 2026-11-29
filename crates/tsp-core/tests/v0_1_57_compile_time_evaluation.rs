use tsp::project::ProjectSource;
use tsp::{check_project_sources, CheckPhase};

fn diagnostics(sources: &[ProjectSource]) -> Vec<(String, String)> {
    check_project_sources(sources)
        .into_iter()
        .map(|diagnostic| {
            (
                diagnostic
                    .diagnostic
                    .code
                    .unwrap_or_else(|| diagnostic.phase.label().to_owned()),
                diagnostic.diagnostic.message,
            )
        })
        .collect()
}

fn assert_clean(sources: &[ProjectSource]) {
    let found = diagnostics(sources);
    assert!(found.is_empty(), "expected no diagnostics: {found:#?}");
}

fn assert_diagnostic(sources: &[ProjectSource], code: &str, message: &str) {
    let found = diagnostics(sources);
    assert!(
        found.iter().any(|(found_code, found_message)| {
            found_code == code && found_message.contains(message)
        }),
        "expected [{code}] {message:?}: {found:#?}"
    );
}

fn project(lib: &str, main: &str) -> Vec<ProjectSource> {
    vec![
        ProjectSource::new("lib.tsp", lib),
        ProjectSource::new("main.tsp", main),
    ]
}

const CT: &str = "@Evaluation(EvaluationTarget.CompileTime)";
const IMPL: &str =
    "import { Evaluation } from \"std/ast\"\nimport { EvaluationTarget } from \"std\"\n";

#[test]
fn executes_named_imported_compile_time_function_without_module_toplevel() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function twice(value: Number): Number {{
  return value * 2
}}

let sideEffect = 1 / 0
"#
        ),
        r#"
import { twice } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(twice(21))
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn executes_aliased_imported_compile_time_function() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function value(): Number {{ return 7 }}
"#
        ),
        r#"
import { value as aliasedValue } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(aliasedValue())
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn executes_namespace_imported_compile_time_function() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function value(): Number {{ return 11 }}

let sideEffect = 1 / 0
"#
        ),
        r#"
import * as Lib from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(Lib.value())
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn recognizes_std_macro_by_semantic_identity_not_spelling() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function value(): Number {{ return 7 }}
"#
        ),
        r#"
import { value } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(value())
class Subject {}
"#,
    );
    assert_clean(&sources);

    let sources = project(
        r#"
annotation Evaluation {
  constructor(public value: Number) {}
}

@Evaluation(0)
export function value(): Number { return 7 }
"#,
        r#"
import { value } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(value())
class Subject {}
"#,
    );
    assert_diagnostic(
        &sources,
        "annotation-parameter-type",
        "ordinary function calls",
    );
}

#[test]
fn executes_local_control_flow_loops_and_recursion() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function fibonacci(value: Number): Number {{
  if (value <= 1) {{ return value }}
  let previous = 0
  let current = 1
  for (let index = 1; index < value; index = index + 1) {{
    const next = previous + current
    previous = current
    current = next
  }}
  return current
}}

{CT}
export function recursive(value: Number): Number {{
  if (value == 0) {{ return 0 }}
  return 1 + recursive(value - 1)
}}
"#
        ),
        r#"
import { fibonacci, recursive } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(fibonacci(10))
class Loop {}

@Marker(recursive(5))
class Recursion {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn executes_recursive_array_and_enum_match_patterns() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function select(values: Array<Array<Number>>): Number {{
  let result = match (values) {{
    [[first, ...rest], [second]] if (first == 1) => 13,
    [[1, 2], [3, 4]] => 24,
    _ => 0,
  }}
  return result
}}
"#
        ),
        r#"
import { select } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(select([[1, 2, 9], [3]]))
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn executes_match_block_yield_in_compile_time_functions() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function classify(value: Number): Number {{
  return match (value) {{
    _ => {{
      yield value + 1
    }}
  }}
}}
"#
        ),
        r#"
import { classify } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(classify(2))
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn delivers_nested_match_yield_to_the_nearest_match() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function nested(value: Number): Number {{
  const selected = match (value) {{
    _ => {{
      const inner = match (value + 1) {{
        _ => {{
          yield 40
        }}
      }}
      yield inner + 1
    }}
  }}
  if (selected != 41) {{
    return 1 / 0
  }}
  return selected
}}
"#
        ),
        r#"
import { nested } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(nested(1))
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn propagates_match_yield_through_loops_and_conditionals() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function looped(): Number {{
  const selected = match (0) {{
    _ => {{
      for (let index = 0; index < 2; index = index + 1) {{
        if (index == 1) {{
          yield 41
        }}
      }}
      yield 0
    }}
  }}
  if (selected != 41) {{
    return 1 / 0
  }}
  return selected
}}
"#
        ),
        r#"
import { looped } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(looped())
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn keeps_runtime_match_yield_rules_unchanged() {
    let sources = project(
        "export const lib = 1",
        r#"
export function select(value: Number): Number {
  return match (value) {
    _ => {
      yield 1
    }
  }
}
"#,
    );
    assert_clean(&sources);

    let sources = project(
        "export const lib = 1",
        r#"
export function invalidYield(): Number {
  yield 1
  return 1
}
"#,
    );
    let found = diagnostics(&sources);
    assert!(
        found.iter().any(|(_, message)| {
            message.contains("`yield` is only allowed in a generator function or match branch")
        }),
        "{found:#?}"
    );

    let sources = project(
        "export const lib = 1",
        r#"
export function invalidDelegate(): Number {
  return match (1) {
    _ => {
      yield* [1]
    }
  }
}
"#,
    );
    let found = diagnostics(&sources);
    assert!(
        found
            .iter()
            .any(|(_, message)| message.contains("`yield*` is not allowed in a match branch")),
        "{found:#?}"
    );
}

#[test]
fn rejects_invalid_compile_time_match_yield() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function invalidYield(): Number {{
  yield 1
  return 1
}}
"#
        ),
        r#"
import { invalidYield } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(invalidYield())
class Subject {}
"#,
    );
    assert_diagnostic(
        &sources,
        "compile-time-evaluation",
        "compile-time yield must belong to a match branch",
    );

    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function invalidDelegate(): Number {{
  return match (1) {{
    _ => {{
      yield* [1]
    }}
  }}
}}
"#
        ),
        r#"
import { invalidDelegate } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(invalidDelegate())
class Subject {}
"#,
    );
    assert_diagnostic(
        &sources,
        "compile-time-evaluation",
        "compile-time match cannot delegate yield",
    );
}

#[test]
fn executes_other_compile_time_functions_and_constant_enums() {
    let sources = project(
        &format!(
            r#"
{IMPL}
enum Scale {{ Small, Large }}

{CT}
export function inner(value: Number): Number {{ return value + 1 }}

{CT}
export function outer(value: Number): Number {{
  const offset = Scale.Large
  return inner(value) + offset
}}
"#
        ),
        r#"
import { outer } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(outer(10))
class Subject {}
"#,
    );
    assert_diagnostic(&sources, "compile-time-evaluation", "constant enum");
}

#[test]
fn rejects_unmarked_imported_runtime_functions() {
    let sources = project(
        "export function runtime(): Number { return 1 }",
        r#"
import { runtime } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(runtime())
class Subject {}
"#,
    );
    assert_diagnostic(
        &sources,
        "annotation-parameter-type",
        "ordinary function calls",
    );
}

#[test]
fn rejects_cross_module_compile_time_dependency_cycles() {
    let sources = vec![
        ProjectSource::new(
            "a.tsp",
            format!(
                r#"
{IMPL}
import {{ b }} from "./b"
{CT}
export function a(): Number {{ return b() }}
"#
            ),
        ),
        ProjectSource::new(
            "b.tsp",
            format!(
                r#"
{IMPL}
import {{ a }} from "./a"
{CT}
export function b(): Number {{ return a() }}
"#
            ),
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { a } from "./a"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(a())
class Subject {}
"#,
        ),
    ];
    assert_diagnostic(
        &sources,
        "compile-time-evaluation",
        "recursive dependency cycle",
    );
}

#[test]
fn reports_instruction_and_result_size_budgets() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function endless(): Number {{
  let value = 0
  while (true) {{ value = value + 1 }}
  return value
}}

{CT}
export function oversized(): Array<Number> {{
  let values = [0]
  let index = 0
  while (index < 200) {{
    values = [...values, index]
    index = index + 1
  }}
  return values
}}
"#
        ),
        r#"
import { endless, oversized } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(endless())
class Loop {}

@Marker(oversized())
class Large {}
"#,
    );
    let found = diagnostics(&sources);
    assert!(
        found
            .iter()
            .any(|(_, message)| message.contains("instruction budget")),
        "{found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|(_, message)| message.contains("memory budget")),
        "{found:#?}"
    );
}

#[test]
fn rejects_side_effects_and_forbidden_expressions() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export async function asynchronous(): Number {{ return 1 }}

{CT}
export function allocates(): Number {{
  const value = new Object()
  return 1
}}
"#
        ),
        r#"
import { asynchronous, allocates } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(asynchronous())
class Async {}

@Marker(allocates())
class Allocation {}
"#,
    );
    let found = diagnostics(&sources);
    assert!(
        found.iter().any(|(_, message)| message.contains("async")),
        "{found:#?}"
    );
    assert!(
        found
            .iter()
            .any(|(_, message)| message.contains("cannot use this expression")),
        "{found:#?}"
    );
}

#[test]
fn compile_time_diagnostics_use_stable_code_and_validate_phase() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function missing(): Number {{ return unknownValue }}
"#
        ),
        r#"
import { missing } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(missing())
class Subject {}
"#,
    );
    let found = tsp::check_project_sources(&sources);
    assert!(
        found.iter().any(|diagnostic| {
            diagnostic.phase == CheckPhase::Validate
                && diagnostic.diagnostic.code.as_deref() == Some("compile-time-evaluation")
                && diagnostic
                    .diagnostic
                    .message
                    .contains("unknown compile-time binding")
        }),
        "{found:#?}"
    );
}

#[test]
fn compile_time_traps_report_the_compile_time_evaluation_code() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function divide_by_zero(): Number {{ return 1 / 0 }}

{CT}
export function array_out_of_bounds(): Number {{
  const values = [1]
  return values[3]
}}

{CT}
export function string_out_of_bounds(): Number {{
  const value = "a"
  return Number(value[3])
}}
"#
        ),
        r#"
import { array_out_of_bounds, divide_by_zero, string_out_of_bounds } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(divide_by_zero())
class Divide {}

@Marker(array_out_of_bounds())
class ArrayAccess {}

@Marker(string_out_of_bounds())
class StringAccess {}
"#,
    );
    let found = diagnostics(&sources);
    assert_eq!(found.len(), 3, "unexpected diagnostics: {found:#?}");
    assert!(
        found
            .iter()
            .all(|(code, _)| code == "compile-time-evaluation"),
        "unexpected diagnostics: {found:#?}"
    );
}
