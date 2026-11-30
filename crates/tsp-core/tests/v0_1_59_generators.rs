use tsp::project::ProjectSource;
use tsp::{check, check_project_sources, CheckPhase};

fn check_ok(source: &str) {
    let diagnostics = check(source).diagnostics;
    assert!(diagnostics.is_empty(), "{source}\n{diagnostics:?}");
}

fn assert_resolve_error(source: &str, code: &str, highlighted_source: &str) {
    let diagnostics = check(source).diagnostics;
    let [diagnostic] = diagnostics.as_slice() else {
        panic!("expected one diagnostic for {source}\ngot {diagnostics:?}");
    };
    assert_eq!(diagnostic.phase, CheckPhase::Resolve, "{diagnostic:?}");
    assert_eq!(diagnostic.code(), code, "{diagnostic:?}");
    let span = diagnostic.diagnostic.span;
    assert_eq!(&source[span.start..span.end], highlighted_source);
}

#[test]
fn delegates_to_arrays_iterables_and_iterators() {
    check_ok(
        r#"
import type { Generator, Iterable, Iterator } from "std/collections"

function* values(sequence: Iterable<Number>, cursor: Iterator<Number, String>): Generator<Number> {
  yield* [1, 2]
  yield* sequence
  yield* cursor
}
"#,
    );
}

#[test]
fn checks_delegation_in_generator_expressions() {
    check_ok(
        r#"
import type { Generator } from "std/collections"

const values = function* (): Generator<Number> { yield* [1, 2] }
"#,
    );
    assert_resolve_error(
        "const values = function* () { yield* 1 }",
        "yield-delegate-not-iterable",
        "1",
    );
}

#[test]
fn rejects_non_iterable_delegates_with_or_without_a_return_annotation() {
    for return_annotation in ["", ": Generator<Number>"] {
        let source = format!(
            r#"
import type {{ Generator }} from "std/collections"

function* values(){return_annotation} {{ yield* 1 }}
"#,
        );
        assert_resolve_error(&source, "yield-delegate-not-iterable", "1");
    }
}

#[test]
fn checks_the_delegated_element_type_against_the_generator_annotation() {
    assert_resolve_error(
        r#"
import type { Generator, Iterator } from "std/collections"

function* values(cursor: Iterator<String, Number>): Generator<Number> {
  yield* cursor
}
"#,
        "yield-type-mismatch",
        "cursor",
    );
}

#[test]
fn infers_the_delegated_element_in_the_scope_of_the_yield() {
    let source = r#"
import type { Generator } from "std/collections"

function* values() {
  if (true) {
    const numbers = [1, 2]
    yield* numbers
  }
  yield 3
}
"#;
    check_ok(&format!(
        "{source}\nconst result: Generator<Number> = values()"
    ));
    assert_resolve_error(
        &format!("{source}\nconst result: Generator<String> = values()"),
        "initializer-type-mismatch",
        "values()",
    );
}

#[test]
fn match_yield_targets_the_nearest_match_and_respects_function_boundaries() {
    check_ok(
        r#"
import type { Generator } from "std/collections"

function* values(flag: Boolean): Generator<Number> {
  yield match (flag) {
    true => {
      const label: String = match (flag) {
        _ => { yield "one" },
      }
      function* inner(): Generator<String> { yield "text" }
      yield label.length
    },
    false => 0,
  }
}
"#,
    );
    assert_resolve_error(
        r#"
import type { Generator } from "std/collections"

function* values(flag: Boolean): Generator<Number> {
  yield match (flag) {
    _ => {
      function* inner(): Generator<String> { yield 1 }
      yield 0
    },
  }
}
"#,
        "yield-type-mismatch",
        "1",
    );
}

#[test]
fn checks_the_whole_match_result_at_the_generator_yield() {
    assert_resolve_error(
        r#"
import type { Generator } from "std/collections"

function* values(flag: Boolean): Generator<Number> {
  yield match (flag) { _ => { yield "one" } }
}
"#,
        "yield-type-mismatch",
        r#"match (flag) { _ => { yield "one" } }"#,
    );
}

#[test]
fn checks_direct_match_yield_as_the_arms_result() {
    assert_resolve_error(
        r#"
import type { Generator } from "std/collections"

function* values(flag: Boolean): Generator<Number> {
  yield match (flag) { _ => yield "one" }
}
"#,
        "yield-type-mismatch",
        r#"match (flag) { _ => yield "one" }"#,
    );
}

#[test]
fn infers_the_yielded_match_result_once() {
    let source = r#"
import type { Generator } from "std/collections"

function* values(flag: Boolean) {
  yield match (flag) {
    true => 1,
    false => 2,
  }
}
"#;
    check_ok(&format!(
        "{source}\nconst result: Generator<Number> = values(true)"
    ));
    assert_resolve_error(
        &format!("{source}\nconst result: Generator<String> = values(true)"),
        "initializer-type-mismatch",
        "values(true)",
    );
}

#[test]
fn promised_iterator_steps_require_an_async_generator() {
    let imports = r#"
import type { Promise } from "std/async"
import type { Generator, Iterator, IteratorResult } from "std/collections"

type Step = Promise<IteratorResult<Number>>
"#;
    check_ok(&format!(
        r#"{imports}
async function* values(cursor: Iterator<Number, void, Step>): Generator<Number, void, Step> {{
  yield* cursor
  yield* [1, 2]
}}
"#,
    ));
    assert_resolve_error(
        &format!(
            r#"{imports}
function* values(cursor: Iterator<Number, void, Step>): Generator<Number> {{
  yield* cursor
}}
"#,
        ),
        "yield-delegate-async",
        "cursor",
    );
}

#[test]
fn delegates_through_a_constrained_generic_parameter() {
    check_ok(
        r#"
import type { Generator, Iterable, Iterator } from "std/collections"

function* values<T extends Iterable<Number>>(source: T): Generator<Number> {
  yield* source
}

function* cursors<T extends Iterator<Number>>(source: T): Generator<Number> {
  yield* source
}
"#,
    );
    assert_resolve_error(
        r#"
import type { Generator } from "std/collections"

function* values<T extends Number>(source: T): Generator<Number> {
  yield* source
}
"#,
        "yield-delegate-not-iterable",
        "source",
    );
}

#[test]
fn empty_delegates_contribute_no_yielded_element() {
    let source = r#"
import type { Generator } from "std/collections"

function* values(): Generator<Number> {
  yield* []
  yield 1
}

function* inferred() {
  yield* []
  yield 1
}
"#;
    check_ok(&format!(
        "{source}\nconst result: Generator<Number> = inferred()"
    ));
}

#[test]
fn checks_explicit_generator_completion_values_and_paths() {
    let imports = r#"import type { Generator as Sequence } from "std/collections""#;
    check_ok(&format!(
        r#"{imports}
type Result = Sequence<Number, String>

function* values(flag: Boolean): Result {{
  yield 1
  if (flag) {{
    return "first"
  }}
  return "second"
}}

function* noValue(): Sequence<Number> {{
  yield 1
  return
}}
"#,
    ));
    assert_resolve_error(
        &format!(
            r#"{imports}
const values = function* (): Sequence<Number, String> {{ yield 1; return 2 }}"#
        ),
        "return-type-mismatch",
        "2",
    );
    assert_resolve_error(
        &format!("{imports}\nfunction* values(): Sequence<Number, String> {{ return }}"),
        "missing-return-value",
        "return",
    );
    let missing_return =
        r#"function* values(flag: Boolean): Sequence<Number, String> { if (flag) return "done" }"#;
    assert_resolve_error(
        &format!("{imports}\n{missing_return}"),
        "missing-return",
        missing_return,
    );
}

#[test]
fn infers_completion_from_returns_in_their_own_scopes() {
    let source = r#"
import type { Generator, IteratorResult } from "std/collections"

function* values(flag: Boolean) {
  yield 1
  if (flag) {
    const label = "first"
    return label
  }
  return "second"
}

const expression = function* () { yield 1; return "done" }
"#;
    check_ok(&format!(
        "{source}\nconst named: Generator<Number, String> = values(true)
const anonymous: Generator<Number, String> = expression()",
    ));
    assert_resolve_error(
        &format!("{source}\nconst incorrect: Generator<Number, Number> = expression()"),
        "initializer-type-mismatch",
        "expression()",
    );
    assert_resolve_error(
        &format!("{source}\nconst incorrect: IteratorResult<Number, Number> = values(true).next()"),
        "initializer-type-mismatch",
        "values(true).next()",
    );
}

#[test]
fn infers_completion_only_when_all_return_paths_share_a_type() {
    for body in [
        r#"yield 1; if (flag) return "done""#,
        r#"if (flag) return "done"; return"#,
        r#"if (flag) return "done"; return 1"#,
    ] {
        let generator = format!("function* values(flag: Boolean) {{ {body} }}");
        assert_resolve_error(&generator, "return-type-inference", &generator);
    }
}

#[test]
fn bare_yield_produces_undefined() {
    let source = r#"
import type { Generator } from "std/collections"

function* inferred() { yield; yield undefined }
function* annotated(): Generator<void> { yield }
"#;
    check_ok(&format!(
        "{source}\nconst result: Generator<undefined> = inferred()"
    ));
    assert_resolve_error(
        &format!("{source}\nfunction* invalid(): Generator<Number> {{ yield }}"),
        "yield-type-mismatch",
        "yield",
    );
    let generator = "function* mixed() { yield; yield 1 }";
    assert_resolve_error(generator, "return-type-inference", generator);
}

#[test]
fn async_generator_calls_return_a_generator_with_promised_steps() {
    let source = r#"
import type { Generator, IteratorResult } from "std/collections"
import { Promise } from "std/async"

type Step = Promise<IteratorResult<Number, String>>

async function* inferred(flag: Boolean) {
  yield 1
  if (flag) return Promise.resolve("first")
  return "done"
}
const annotated = async function* (): Generator<Number, String, Step> {
  yield 1
  return await "done"
}
"#;
    check_ok(&format!(
        "{source}\nconst generated: Generator<Number, String, Step> = inferred(true)
const step: Step = annotated().next()
const direct: IteratorResult<Number, String> = await inferred(false).iterator().next()
for await (const element of inferred(true)) {{ const value: Number = element }}",
    ));
    assert_resolve_error(
        &format!("{source}\nconst step: IteratorResult<Number, String> = inferred(true).next()"),
        "initializer-type-mismatch",
        "inferred(true).next()",
    );
    assert_resolve_error(
        &format!("{source}\nfor (const element of inferred(true)) {{}}"),
        "for-of-not-iterable",
        "inferred(true)",
    );
}

#[test]
fn requires_each_generator_annotation_to_use_its_fixed_output_mode() {
    let imports = r#"
import type { Generator, IteratorResult } from "std/collections"
import type { Awaitable, Promise } from "std/async"
"#;
    for (modifier, annotation) in [
        ("async ", "Generator<Number>"),
        (
            "",
            "Generator<Number, void, Promise<IteratorResult<Number>>>",
        ),
        (
            "async ",
            "Generator<Number, void, Awaitable<IteratorResult<Number>>>",
        ),
    ] {
        assert_resolve_error(
            &format!(
                "{imports}\ntype Sequence = {annotation}
{modifier}function* values(): Sequence {{ yield 1 }}",
            ),
            "generator-output-mode",
            "Sequence",
        );
    }
    check_ok(&format!(
        "{imports}
function* values(): Generator<Number, void, IteratorResult<Number>> {{ yield 1 }}
const step: IteratorResult<Number> = values().next()",
    ));
    assert_resolve_error(
        &format!(
            "{imports}\ntype Sequence = Generator<Number, void, IteratorResult<String>>
function* values(): Sequence {{ yield 1 }}",
        ),
        "generator-output-type",
        "Sequence",
    );
}

#[test]
fn generator_methods_share_completion_checks_and_inference() {
    let source = r#"
import type { Generator, IteratorResult } from "std/collections"

declare function stop(): never

class Source {
  *sync(): Generator<Number, String> {
    yield 1
    stop()
  }

  async *stream() {
    yield 1
    return "done"
  }
}
"#;
    check_ok(&format!(
        "{source}\nconst item: IteratorResult<Number, String> = await Source().stream().next()",
    ));
    assert_resolve_error(
        &format!("{source}\nconst item: IteratorResult<Number, Number> = Source().sync().next()"),
        "initializer-type-mismatch",
        "Source().sync().next()",
    );
}

#[test]
fn generator_declaration_files_have_no_completion_body_to_check() {
    let sources = [
        ProjectSource::new(
            "generators.d.tsp",
            r#"
import type { Generator, IteratorResult } from "std/collections"
import type { Promise } from "std/async"

export function* syncValues(): Generator<Number, String>
export async function* asyncValues(): Generator<Number, String, Promise<IteratorResult<Number, String>>>
"#,
        ),
        ProjectSource::new(
            "main.tsp",
            r#"
import { syncValues, asyncValues } from "./generators"
import type { IteratorResult } from "std/collections"

const syncStep: IteratorResult<Number, String> = syncValues().next()
const asyncStep: IteratorResult<Number, String> = await asyncValues().next()
"#,
        ),
    ];
    let diagnostics = check_project_sources(&sources);
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
