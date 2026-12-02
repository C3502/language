use tsp::{check, CheckPhase};

fn assert_codes(source: &str, expected: &[&str]) {
    let result = check(source);
    let codes = result
        .diagnostics
        .iter()
        .map(|d| (d.phase, d.code()))
        .collect::<Vec<_>>();
    let expected = expected
        .iter()
        .map(|code| (CheckPhase::Resolve, *code))
        .collect::<Vec<_>>();
    assert_eq!(codes, expected, "{source}\n{:#?}", result.diagnostics);
    for d in &result.diagnostics {
        if d.code() == "initializer-type-mismatch" {
            let prefix = &source[..d.diagnostic.span.start];
            assert!(
                prefix.lines().last().unwrap().contains("const wrong"),
                "{source}\n{d:?}"
            );
        }
    }
}

#[test]
fn dead_returns_do_not_influence_the_inferred_type() {
    assert_codes(
        r#"
function value() {
  if (false) { return "dead" }
  return 1
  return
}
const tail = () => { return 1; "dead" }
const a: Number = value()
const b: Number = tail()
const wrong: String = value()
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn finally_replaces_only_exits_that_reach_it() {
    assert_codes(
        r#"
function replaced() { try { return "old" } finally { return 1 } }
function unreachableCleanup() { try { while (true) {} } finally { return "dead" } }
function partial(flag: Boolean) {
  try { return "kept" } finally { if (flag) { return 1 } }
}
const a: Number = replaced()
const b: never = unreachableCleanup()
const wrong: String = replaced()
"#,
        &["return-type-inference", "initializer-type-mismatch"],
    );
}

#[test]
fn nested_match_returns_exit_the_function_even_in_an_initializer_or_argument() {
    assert_codes(
        r#"
function echo(n: Number): Number { return n }
function all(flag: Boolean): Number {
  const ignored = echo(match (flag) { true => { return 1 }, false => { return 2 } })
}
function mixed(flag: Boolean) {
  const x = echo(match (flag) { true => { return "early" }, false => 0 })
  return x
}
const wrong: String = all(true)
"#,
        &["return-type-inference", "initializer-type-mismatch"],
    );
}

#[test]
fn match_yields_stay_local_and_return_operands_are_evaluated_first() {
    assert_codes(
        r#"
function nested(flag: Boolean) {
  return match (flag) {
    true => { yield 1; return "dead" },
    false => { return 2 },
  }
}
const expression = (flag: Boolean) => match (flag) { true => { return "early" }, false => 1 }
const block = (flag: Boolean) => { match (flag) { true => { return "early" }, false => 1 } }
const n: Number = nested(true)
"#,
        &["return-type-inference"; 2],
    );
}

#[test]
fn loop_jumps_route_returns_through_finally_and_the_loop_update() {
    assert_codes(
        r#"
function value() {
  while (false) { return "dead" }
  do {
    try { return "overridden" } finally { break }
  } while (true)
  for (;; match (true) { _ => { return 1 } }) {
    continue
    return "dead"
  }
}
const n: Number = value()
const wrong: String = value()
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn async_completion_uses_reachable_success_values_and_returned_promises() {
    assert_codes(
        r#"
import { Promise } from "std/async"
import { Error } from "std"
declare function discarded(): Promise<String, Error>
async function fetch(flag: Boolean) {
  if (false) { return discarded() }
  try { return "overridden" } finally {
    const x = match (flag) { true => { return 1 }, false => 2 }
    return x
  }
}
const ok: Promise<Number, never> = fetch(true)
const wrong: Promise<String, never> = fetch(true)
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn an_inner_match_can_leave_an_outer_arm_without_yielding_to_it() {
    assert_codes(
        r#"
function outer(flag: Boolean) {
  return match (flag) {
    true => { const x = match (flag) { _ => { return 1 } }; },
    false => { try { yield "overridden" } finally { return 2 } },
  }
}
function conditional(flag: Boolean): Number {
  return match (flag) { _ => { if (flag) { return 1 } 2; } }
}
const n: Number = outer(true)
const wrong: String = outer(true)
"#,
        &["match-missing-value", "initializer-type-mismatch"],
    );
}

#[test]
fn neither_short_circuit_nor_closure_creation_exits_the_enclosing_function() {
    assert_codes(
        r#"
function choose(flag: Boolean) {
  const a = false && match (flag) { true => { return "dead" }, false => true }
  const inner = () => { return "inner" }
  const b = flag && match (flag) { true => { return 1 }, false => true }
  return 2
}
const n: Number = choose(true)
const wrong: String = choose(true)
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn a_never_operand_stops_its_containing_expression_and_following_statements() {
    assert_codes(
        r#"
declare function stop(): never
function sink(x: Number): void {}
function diverges(): Number { const x = stop() }
function mixed(flag: Boolean) {
  if (flag) { sink(stop()); return "dead" }
  return 1
}
const n: Number = mixed(false)
const wrong: String = mixed(true)
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn class_definition_evaluates_static_initializers_and_computed_names() {
    assert_codes(
        r#"
declare function stop(): never
function field(): Number { class C { static value: Number = stop() } }
function block(): Number { const c = class { static { stop() } } }
function key(): Number { class C { [stop()](): void {} } }
function instance(): Number { class C { value: Number = stop() } }
function method(): Number { const c = class { static later(): never { return stop() } } }
"#,
        &["missing-return", "missing-return"],
    );
}

#[test]
fn literal_iteration_checks_only_reachable_loop_paths() {
    assert_codes(
        r#"
function first(): Number { for (const value of [1]) { return value } }
function spread(): Number { for (const value of [...[1]]) { return value } }
function key(): String { for (const name in [1]) { return name } }
function empty(): Number { for (const value of []) { return 1 } }
function maybe(values: Number[]): Number { for (const value of [...values]) { return value } }
function breaks(): Number { for (const value of [1]) { break } }
function unreachable() { for (const value of []) { return "dead" } return 1 }
const correct: Number = unreachable()
"#,
        &["missing-return", "missing-return", "missing-return"],
    );
}

#[test]
fn rejection_can_enter_finally_from_an_otherwise_infinite_loop() {
    assert_codes(
        r#"
import { Promise } from "std/async"
import { Error } from "std"
declare function fallible(): Promise<Number, Error>
declare function infallible(): Promise<Number, never>
async function recovered() { try { while (true) { await fallible() } } finally { return 1 } }
async function repeats() { try { while (true) { await infallible() } } finally { return "dead" } }
const ok: Promise<Number, never> = recovered()
const loops: Promise<never, never> = repeats()
const wrong: Promise<String, never> = recovered()
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn async_returns_merge_the_resolved_values_of_surviving_promises() {
    assert_codes(
        r#"
import { Promise } from "std/async"
import { Error } from "std"
declare function request(): Promise<Number, Error>
async function choose(flag: Boolean) {
  if (flag) { return request() }
  return 1
}
const ok: Promise<Number, Error> = choose(true)
const wrong: Promise<Number, never> = choose(true)
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn divergence_and_handled_rejection_do_not_reach_an_outer_finally() {
    assert_codes(
        r#"
import { Promise } from "std/async"
import { Error } from "std"
declare function stop(): never
declare function request(): Promise<Number, Error>
function exits(flag: Boolean) {
  if (flag) { try { stop() } finally { return "dead" } }
  return 1
}
async function caught(flag: Boolean) {
  if (flag) {
    try {
      while (true) { try { await request() } catch (e: Error) { continue } }
    } finally { return "dead" }
  }
  return 1
}
const ok: Number = exits(true)
const recovered: Promise<Number, never> = caught(true)
const wrong: String = exits(true)
const wrongAsync: Promise<String, never> = caught(true)
"#,
        &["initializer-type-mismatch"; 2],
    );
}

#[test]
fn an_exiting_guard_skips_the_body_and_later_arms() {
    assert_codes(
        r#"
function choose(flag: Boolean) {
  return match (flag) {
    true => 1,
    _ if (match (flag) { _ => { return 2 } }) => "dead",
    _ => { "unreachable"; },
  }
}
const ok: Number = choose(true)
const wrong: String = choose(false)
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn a_release_can_reach_a_catch_only_after_leaving_the_resource_scope() {
    assert_codes(
        r#"
import { Promise } from "std/async"
import type { Disposable } from "std"
import { Error } from "std"
async function choose(flag: Boolean, resource: Disposable<Promise<void, Error>>) {
  if (flag) {
    try { await using r = resource; while (true) {} }
    catch { return "dead" }
  }
  try { await using r = resource; return 1 }
  catch { return 2 }
}
declare const resource: Disposable<Promise<void, Error>>
const ok: Promise<Number, Error> = choose(true, resource)
const wrong: Promise<String, Error> = choose(false, resource)
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn a_literal_subject_skips_incompatible_patterns_and_their_guards() {
    assert_codes(
        r#"
function choose() {
  return match (true) {
    false if (match (0) { _ => { return "dead guard" } }) => "dead body",
    true => 1,
    _ => "dead fallback",
  }
}
const ok: Number = choose()
const wrong: String = choose()
"#,
        &["initializer-type-mismatch"],
    );
}
