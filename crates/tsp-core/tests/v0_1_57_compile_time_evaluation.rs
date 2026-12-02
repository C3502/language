use tsp::project::ProjectSource;
use tsp::{
    check_project_sources, Architecture, CheckPhase, CompilationTarget, EvaluationPhase, Platform,
};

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
const IMPL: &str = "import { Evaluation, EvaluationTarget } from \"std\"\n";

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
enum Scale {{ Small = 0, Large }}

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

#[test]
fn short_circuits_compile_time_logical_operators() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function shortCircuit(): Number {{
  if (false && (1 / 0 == 0)) {{ return 1 / 0 }}
  if (!(true || (1 / 0 == 0))) {{ return 1 / 0 }}
  const andValue = false && (1 / 0 == 0)
  const orValue = true || (1 / 0 == 0)
  const nullishValue = 42 ?? (1 / 0 == 0)
  if (andValue != false || orValue != true || nullishValue != 42) {{ return 1 / 0 }}
  return 42
}}
"#
        ),
        r#"
import { shortCircuit } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(shortCircuit())
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn reads_same_module_top_level_constants() {
    let sources = project(
        &format!(
            r#"
{IMPL}
const base = 40
const answerValue = base + 1

{CT}
export function answer(base: Number): Number {{
  if (base != 0) {{ return 1 / 0 }}
  if (answerValue != 41) {{ return 1 / 0 }}
  return answerValue + 1
}}
"#
        ),
        r#"
import { answer } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(answer(0))
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn default_parameters_can_reference_previous_parameters() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function withDefaults(
  first: Number,
  second: Number = first + 1,
  third: Number = second + 1,
): Number {{
  if (first != 40 || second != 41 || third != 42) {{ return 1 / 0 }}
  return third
}}
"#
        ),
        r#"
import { withDefaults } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(withDefaults(40))
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn nested_compile_time_calls_preserve_type_arguments() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function choose<T>(): Number {{
  if (T == "String") {{ return 1 }}
  if (T == "Number") {{ return 2 }}
  return 1 / 0
}}

{CT}
export function outer(): Number {{
  if (choose<Number>() != 2) {{ return 1 / 0 }}
  if (choose<String>() != 1) {{ return 1 / 0 }}
  return 42
}}
"#
        ),
        r#"
import { outer } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(outer())
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn evaluates_same_module_constants_defaults_generics_and_short_circuits() {
    let sources = vec![ProjectSource::new(
        "main.tsp",
        format!(
            r#"
{IMPL}
const base = 40
const answerValue = base + 1

{CT}
export function choose<T>(): Number {{
  if (T == "String") {{ return 1 }}
  if (T == "Number") {{ return 2 }}
  return 1 / 0
}}

{CT}
export function exercise(
  first: Number,
  second: Number = first + 1,
  third: Number = second + 1,
): Number {{
  if (false && (1 / 0 == 0)) {{ return 1 / 0 }}
  if (!(true || (1 / 0 == 0))) {{ return 1 / 0 }}
  const nullishValue = 42 ?? (1 / 0 == 0)
  if (answerValue != 41 || nullishValue != 42 || second != 41 || third != 42) {{
    return 1 / 0
  }}
  if (choose<Number>() != 2) {{ return 1 / 0 }}
  if (choose<String>() != 1) {{ return 1 / 0 }}
  return third
}}

annotation Marker {{
  constructor(public value: Number) {{}}
}}

@Marker(exercise(40))
class Subject {{}}
"#
        ),
    )];
    assert_clean(&sources);
}

#[test]
fn resolves_conversions_through_std_declaration_identity() {
    let source = format!(
        r#"
{IMPL}
import {{ Number as ToNumber, Boolean as ToBoolean }} from "std"
import * as Std from "std"

{CT}
function convert(): Number {{
  const value = ToNumber(String(42))
  if (Std["String"](value) != "42" || !ToBoolean(Std.BigInt("1"))) {{
    return 1 / 0
  }}
  return value
}}

annotation Marker {{
  constructor(public value: 42) {{}}
}}

@Marker(convert())
class Subject {{}}
"#
    );
    assert_clean(&[ProjectSource::new("main.tsp", source)]);
}

#[test]
fn evaluates_conversion_arguments_in_caller_and_defaults_in_definition() {
    let sources = project(
        &format!(
            r#"
{IMPL}
import {{ Number as Convert, Boolean as ToBoolean }} from "std"

{CT}
export function add(value: Number, offset: Number = Convert("2")): Number {{
  if (ToBoolean(value)) {{ return value + offset }}
  return 1 / 0
}}
"#
        ),
        &format!(
            r#"
{IMPL}
import {{ String as Convert }} from "std"
import {{ add }} from "./lib"

{CT}
function invoke(ToBoolean: Number): Number {{
  return add(Convert(40) == "40" ? 40 : ToBoolean)
}}

annotation Marker {{
  constructor(public value: 42) {{}}
}}

@Marker(add(Convert(40) == "40" ? 40 : 0))
class Direct {{}}

@Marker(invoke(0))
class Nested {{}}
"#
        ),
    );
    assert_clean(&sources);
}

#[test]
fn calls_a_lexically_bound_compile_time_function_named_number() {
    let source = format!(
        r#"
{IMPL}
{CT}
function Number(value: String): Number {{
  return value == "answer" ? 42 : 0
}}

{CT}
function evaluate(): Number {{
  return Number("answer")
}}

annotation Marker {{
  constructor(public value: 42) {{}}
}}

@Marker(evaluate())
class Subject {{}}
"#
    );
    assert_clean(&[ProjectSource::new("main.tsp", source)]);
}

#[test]
fn rejects_runtime_bindings_that_shadow_compile_time_conversions() {
    for (declaration, body, message) in [
        (
            "function Number(value: String): Number { return 0 }",
            r#"return Number("42")"#,
            "cannot resolve compile-time function",
        ),
        (
            "",
            r#"return Number("42")
  const Number = (value: String) => 0"#,
            "not a compile-time function",
        ),
        (
            r#"import * as Std from "std""#,
            r#"const Std = 0
  return Std.Number("42")"#,
            "must target a named compile-time function or conversion",
        ),
    ] {
        let source = format!(
            r#"
{IMPL}
{declaration}

{CT}
function evaluate(): Number {{
  {body}
}}

annotation Marker {{
  constructor(public value: 42) {{}}
}}

@Marker(evaluate())
class Subject {{}}
"#
        );
        assert_diagnostic(
            &[ProjectSource::new("main.tsp", source)],
            "compile-time-evaluation",
            message,
        );
    }

    let sources = project(
        "export function value(input: String): Number { return 0 }",
        &format!(
            r#"
{IMPL}
import {{ value as Number }} from "./lib"

{CT}
function evaluate() {{
  return Number("42")
}}

annotation Marker {{
  constructor(public value: 42) {{}}
}}

@Marker(evaluate())
class Subject {{}}
"#
        ),
    );
    assert_diagnostic(
        &sources,
        "compile-time-evaluation",
        "not marked @Evaluation(CompileTime)",
    );
}

#[test]
fn rejects_shadowed_conversion_in_an_annotation_call_argument() {
    let source = format!(
        r#"
{IMPL}
import {{ Number as ToNumber }} from "std"

{CT}
function identity(value: Number): Number {{ return value }}

annotation Marker {{
  constructor(public value: 42) {{}}
}}

function scope(): void {{
  const ToNumber = (text: String) => 0
  @Marker(identity(ToNumber("42")))
  class Subject {{}}
}}
"#
    );
    assert_diagnostic(
        &[ProjectSource::new("main.tsp", source)],
        "compile-time-evaluation",
        "not a compile-time function",
    );
}

#[test]
fn rejects_recursive_default_parameter_evaluation_without_overflow() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function recurse(value: Number = recurse()): Number {{
  return value
}}
"#
        ),
        r#"
import { recurse } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(recurse())
class Subject {}
"#,
    );
    assert_diagnostic(
        &sources,
        "compile-time-evaluation",
        "recursive dependency cycle",
    );
}

#[test]
fn short_circuits_compile_time_logical_assignments() {
    let sources = project(
        &format!(
            r#"
{IMPL}
{CT}
export function logicalAssignments(): Number {{
  let andValue: Boolean = false
  let orValue: Boolean = true
  let nullishValue: Number = 42
  andValue &&= (1 / 0 == 0)
  orValue ||= (1 / 0 == 0)
  nullishValue ??= (1 / 0 == 0)
  if (andValue != false || orValue != true || nullishValue != 42) {{
    return 1 / 0
  }}
  return nullishValue
}}
"#
        ),
        r#"
import { logicalAssignments } from "./lib"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(logicalAssignments())
class Subject {}
"#,
    );
    assert_clean(&sources);
}

#[test]
fn follows_compile_time_function_reexports_for_direct_and_namespace_calls() {
    let sources = vec![
        ProjectSource::new(
            "impl.tsp",
            format!(
                r#"
{IMPL}
{CT}
export function value(): Number {{ return 42 }}
"#
            ),
        ),
        ProjectSource::new(
            "bridge.tsp",
            r#"
export { value, value as renamed } from "./impl"
"#,
        ),
        ProjectSource::new(
            "local-bridge.tsp",
            r#"
import { value } from "./impl"
export { value }
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { value, renamed } from "./bridge"
import { value as localValue } from "./local-bridge"
import * as Lib from "./bridge"

annotation Marker {
  constructor(public value: Number) {}
}

@Marker(value())
class Direct {}

@Marker(renamed())
class Aliased {}

@Marker(Lib.value())
class Namespaced {}

@Marker(Lib.renamed())
class NamespacedAlias {}

@Marker(localValue())
class LocalBridge {}
"#,
        ),
    ];

    for evaluation in [EvaluationPhase::Runtime, EvaluationPhase::CompileTime] {
        let diagnostics = tsp::check_project_sources_with_target(
            &sources,
            CompilationTarget {
                platform: Platform::Linux,
                architecture: Architecture::X64,
                evaluation,
            },
        );
        assert!(
            diagnostics.is_empty(),
            "expected compile-time re-export calls to link for {evaluation}, got {diagnostics:#?}"
        );
    }
}

#[test]
fn explicit_undefined_evaluates_the_helper_default_in_parameter_order() {
    let source = format!(
        r#"
{IMPL}
{CT}
function pick(x: Number, y: Number = x + 1): Number {{ return y }}
annotation Result {{ constructor(a: 4, b: 4, c: 0) {{}} }}
@Result(pick(3), pick(3, undefined), pick(3, 0)) class C {{}}
"#
    );
    assert_clean(&[ProjectSource::new("main.tsp", source)]);
}

#[test]
fn annotation_defaults_call_helpers_in_the_annotation_definition_module() {
    let lib = format!(
        r#"
{IMPL}
const seed = 2
@Evaluation(EvaluationTarget.CompileTime, EvaluationTarget.Runtime)
function next(): Number {{ return seed + 1 }}
export annotation A {{ constructor(n: 3 = next()) {{}} }}
@A class Local {{}}
"#
    );
    assert_clean(&[
        ProjectSource::new("lib.tsp", lib),
        ProjectSource::new("bridge.tsp", r#"export { A as Marker } from "./lib""#),
        ProjectSource::new(
            "main.tsp",
            r#"
import { Marker } from "./bridge"
function next(): String { return "runtime" }
@Marker class First {}
@Marker(undefined) class Second {}
"#,
        ),
    ]);
}
