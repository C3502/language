//! Integration tests for Phase 2 Milestone 2C: control-flow checks and the
//! read-only [`SemanticModel`] snapshot.
//!
//! Each test analyzes one in-memory entry module through [`SemanticModel`],
//! asserts the relevant flow diagnostic group (`E400*` match exhaustiveness,
//! `E401*` promise rejection flow, `E402*` disposable resources), or verifies
//! the LSP-facing query API against real code and the embedded standard
//! library declaration files.

use std::path::Path;

use tsp_diagnostics::{render_all, SourceId};
use tsp_sema::flow::check_flow;
use tsp_sema::ty::TypeId;
use tsp_sema::{
    check_file, MemberKind, MemberSummary, MemoryFs, ResolvedCall, SemanticModel, SymbolId,
    SymbolKind,
};
use tsp_syntax::ast::{BindingPattern, Expr, ModuleItem, StmtKind};

fn model_of(source: &str) -> SemanticModel {
    SemanticModel::analyze_file("/entry.tsp", source)
}

fn render(model: &SemanticModel) -> String {
    render_all(&model.diagnostics(), model.sources())
}

fn assert_clean(model: &SemanticModel) {
    assert!(
        !model.has_errors(),
        "expected a clean analysis, got:\n{}",
        render(model)
    );
}

fn diagnostic_messages(model: &SemanticModel, code: &str) -> Vec<String> {
    model
        .diagnostics()
        .into_iter()
        .filter(|diagnostic| diagnostic.code.as_deref() == Some(code))
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn assert_has_code(model: &SemanticModel, code: &str) {
    let messages = diagnostic_messages(model, code);
    assert!(
        !messages.is_empty(),
        "expected diagnostic `{code}`, got:\n{}",
        render(model)
    );
}

fn assert_message_mentions(model: &SemanticModel, code: &str, needle: &str) {
    let messages = diagnostic_messages(model, code);
    assert!(
        !messages.is_empty(),
        "expected diagnostic `{code}`, got:\n{}",
        render(model)
    );
    assert!(
        messages.iter().any(|message| message.contains(needle)),
        "expected `{code}` to mention `{needle}`, got {messages:?}\n{}",
        render(model)
    );
}

fn entry_symbol(model: &SemanticModel, name: &str) -> SymbolId {
    model
        .symbols()
        .iter_symbols()
        .find(|symbol| symbol.module == model.modules().entry && symbol.name == name)
        .unwrap_or_else(|| panic!("no entry symbol named `{name}`"))
        .id
}

fn entry_source_id(model: &SemanticModel) -> SourceId {
    model
        .modules()
        .iter()
        .find(|module| module.id == model.modules().entry)
        .expect("entry module is loaded")
        .source_id
}

fn member_names(members: &[MemberSummary]) -> Vec<&str> {
    members.iter().map(|member| member.name.as_str()).collect()
}

fn member<'a>(members: &'a [MemberSummary], name: &str) -> &'a MemberSummary {
    members
        .iter()
        .find(|member| member.name == name)
        .unwrap_or_else(|| panic!("no member named `{name}`"))
}

/// Returns the initializer expression of a top-level `const`/`let` variable.
fn top_level_variable_expr<'a>(model: &'a SemanticModel, name: &str) -> &'a Expr {
    let module = model
        .modules()
        .iter()
        .find(|module| module.id == model.modules().entry)
        .expect("entry module is loaded");
    for item in &module.ast.items {
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        let StmtKind::Variable(variable) = &statement.kind else {
            continue;
        };
        let BindingPattern::Ident { name: ident, .. } = &variable.pattern else {
            continue;
        };
        if ident.name == name {
            return variable
                .default
                .as_deref()
                .unwrap_or_else(|| panic!("variable `{name}` has no initializer"));
        }
    }
    panic!("no top-level variable named `{name}`");
}

// ----------------------------------------------------------------------
// Match exhaustiveness, reachability, and or-pattern bindings
// ----------------------------------------------------------------------

#[test]
fn match_boolean_exhaustiveness() {
    let clean = model_of(
        r#"
let flag: Boolean = true;
const label = match (flag) {
  true => "yes",
  false => "no"
};
"#,
    );
    assert_clean(&clean);

    let missing = model_of(
        r#"
let flag: Boolean = true;
const label = match (flag) {
  true => "yes"
};
"#,
    );
    assert_message_mentions(&missing, "E4001", "false");
}

#[test]
fn match_constant_enum_exhaustiveness() {
    let clean = model_of(
        r#"
enum Color { Red, Green, Blue }
let color: Color = Color.Red;
const code = match (color) {
  Color.Red => 1,
  Color.Green => 2,
  Color.Blue => 3
};
"#,
    );
    assert_clean(&clean);

    let missing = model_of(
        r#"
enum Color { Red, Green, Blue }
let color: Color = Color.Red;
const code = match (color) {
  Color.Red => 1,
  Color.Green => 2
};
"#,
    );
    assert_message_mentions(&missing, "E4001", "Color.Blue");
}

#[test]
fn match_tagged_enum_exhaustiveness() {
    let clean = model_of(
        r#"
enum Shape { Circle(Int), Square(Int) }
function area(shape: Shape): Int {
  return match (shape) {
    Shape.Circle(radius) => radius,
    Shape.Square(side) => side
  };
}
"#,
    );
    assert_clean(&clean);

    let missing = model_of(
        r#"
enum Shape { Circle(Int), Square(Int) }
function area(shape: Shape): Int {
  return match (shape) {
    Shape.Circle(radius) => radius
  };
}
"#,
    );
    assert_message_mentions(&missing, "E4001", "Shape.Square");
}

#[test]
fn match_union_exhaustiveness() {
    let clean = model_of(
        r#"
function describe(value: Int | String | null): String {
  return match (value) {
    (n: Int) => "int",
    (s: String) => "string",
    null => "null"
  };
}

function flagText(value: Boolean | null): String {
  return match (value) {
    true => "true",
    false => "false",
    null => "null"
  };
}
"#,
    );
    assert_clean(&clean);

    let missing = model_of(
        r#"
function describe(value: Int | String | null): String {
  return match (value) {
    (n: Int) => "int",
    (s: String) => "string"
  };
}
"#,
    );
    assert_message_mentions(&missing, "E4001", "null");
}

#[test]
fn guarded_match_arm_does_not_contribute_to_exhaustiveness() {
    let missing = model_of(
        r#"
function repr(flag: Boolean, cond: Boolean): Int {
  return match (flag) {
    true if (cond) => 1,
    false => 2
  };
}
"#,
    );
    assert_message_mentions(&missing, "E4001", "true");

    let complete = model_of(
        r#"
function fallback(flag: Boolean, cond: Boolean): Int {
  return match (flag) {
    value if (cond) => 1,
    true => 2,
    false => 3
  };
}
"#,
    );
    assert_clean(&complete);
}

#[test]
fn match_arm_after_wildcard_is_unreachable() {
    let model = model_of(
        r#"
function pick(flag: Boolean): Int {
  return match (flag) {
    _ => 0,
    true => 1
  };
}
"#,
    );
    assert_has_code(&model, "E4002");
}

#[test]
fn or_pattern_requires_identical_binding_names() {
    let mismatch = model_of(
        r#"
function choose(flag: Boolean): Int {
  return match (flag) {
    ((left: Boolean) || (right: Boolean)) => 1
  };
}
"#,
    );
    assert_has_code(&mismatch, "E4003");

    let matching = model_of(
        r#"
enum Signal { Red, Green, Blue }
function choose(signal: Signal): Int {
  return match (signal) {
    (Signal.Red || Signal.Green) => 1,
    Signal.Blue => 2
  };
}
"#,
    );
    assert_clean(&matching);
}

#[test]
fn type_pattern_does_not_cover_unrelated_union_members() {
    let top_level = model_of(
        r#"
function choose(value: Int | String): Int {
  return match (value) {
    (n: Int) => n
  };
}
"#,
    );
    assert_message_mentions(&top_level, "E4001", "String");

    let nested = model_of(
        r#"
enum Boxed { Value(Int | String) }
function unwrap(boxed: Boxed): Int {
  return match (boxed) {
    Boxed.Value((n: Int)) => n
  };
}
"#,
    );
    assert_message_mentions(&nested, "E4001", "Boxed.Value");
}

#[test]
fn array_pattern_exhaustiveness_respects_exact_length_and_rest() {
    let clean = model_of(
        r#"
function exact(pair: [Int, String]): Int {
  return match (pair) {
    [first, second] => 1
  };
}

function withRest(pair: [Int, String]): Int {
  return match (pair) {
    [first, ...rest] => 1
  };
}
"#,
    );
    assert_clean(&clean);

    let too_short = model_of(
        r#"
function short(pair: [Int, String]): Int {
  return match (pair) {
    [first] => 1
  };
}
"#,
    );
    assert_message_mentions(&too_short, "E4001", "[Int, String]");

    let array_needs_empty = model_of(
        r#"
function nonEmpty(items: Int[]): Int {
  return match (items) {
    [first, ...rest] => 1
  };
}
"#,
    );
    assert_message_mentions(&array_needs_empty, "E4001", "Array<Int>");
}

#[test]
fn malformed_numeric_literal_pattern_does_not_alias_zero() {
    let missing_zero = model_of(
        r#"
function pick(value: 0 | 1): Int {
  return match (value) {
    0x1g => 1,
    1 => 2
  };
}
"#,
    );
    assert_message_mentions(&missing_zero, "E4001", "0");

    let not_unreachable = model_of(
        r#"
function pick(value: 0 | 1): Int {
  return match (value) {
    0x1g => 1,
    0 => 2,
    1 => 3
  };
}
"#,
    );
    assert!(
        diagnostic_messages(&not_unreachable, "E4002").is_empty(),
        "malformed literal must not make the `0` arm unreachable:\n{}",
        render(&not_unreachable)
    );
}

// ----------------------------------------------------------------------
// Promise rejection flow
// ----------------------------------------------------------------------

const PROMISE_PRELUDE: &str = r#"
import { Promise } from "std/async";
import { Error } from "std";
class SubErr extends Error {}
class OtherErr extends Error {}
function failSub(): Promise<Int, SubErr> {
  return Promise.reject<Int, SubErr>(new SubErr());
}
"#;

fn promise_model(body: &str) -> SemanticModel {
    model_of(&format!("{PROMISE_PRELUDE}\n{body}"))
}

#[test]
fn unhandled_rejection_outside_declared_error_is_reported() {
    let bad = promise_model(
        r#"
async function load(): Promise<Int, never> {
  const value = await failSub();
  return value;
}
"#,
    );
    assert_message_mentions(&bad, "E4011", "SubErr");

    let load = entry_symbol(&bad, "load");
    let inferred = *bad
        .flow()
        .inferred_async_errors
        .get(&load)
        .expect("`load` records its unhandled rejection");
    assert_eq!(bad.display_type(inferred), "SubErr");

    let assignable = promise_model(
        r#"
async function load(): Promise<Int, Error> {
  const value = await failSub();
  return value;
}
"#,
    );
    assert_clean(&assignable);
}

#[test]
fn unguarded_typed_catch_clears_covered_rejections() {
    let model = promise_model(
        r#"
async function load(): Promise<Int, never> {
  try {
    return await failSub();
  } catch ((e: SubErr)) {
    return 0;
  }
}
"#,
    );
    assert_clean(&model);
    let load = entry_symbol(&model, "load");
    assert_eq!(
        model.flow().inferred_async_errors.get(&load).copied(),
        Some(TypeId::NEVER)
    );
}

#[test]
fn selective_typed_catch_leaves_other_rejections() {
    let model = promise_model(
        r#"
function failBoth(): Promise<Int, SubErr | OtherErr> {
  return Promise.reject<Int, SubErr | OtherErr>(new OtherErr());
}

async function load(): Promise<Int, never> {
  try {
    return await failBoth();
  } catch ((e: SubErr)) {
    return 0;
  }
}
"#,
    );
    let messages = diagnostic_messages(&model, "E4011");
    assert!(
        messages.iter().any(|message| message.contains("OtherErr")),
        "expected the unhandled sibling error `OtherErr`, got {messages:?}\n{}",
        render(&model)
    );
    assert!(
        !messages
            .iter()
            .any(|message| message.contains("unhandled rejection `SubErr`")),
        "`SubErr` was caught and must not be reported, got {messages:?}"
    );
}

#[test]
fn guarded_catch_does_not_clear_rejections() {
    let model = promise_model(
        r#"
async function load(cond: Boolean): Promise<Int, never> {
  try {
    return await failSub();
  } catch ((e: SubErr)) if (cond) {
    return 0;
  }
}
"#,
    );
    assert_message_mentions(&model, "E4011", "SubErr");
    let load = entry_symbol(&model, "load");
    let inferred = *model
        .flow()
        .inferred_async_errors
        .get(&load)
        .expect("guarded catch leaves the rejection unhandled");
    assert_eq!(model.display_type(inferred), "SubErr");
}

#[test]
fn array_catch_pattern_does_not_cover_all_rejections() {
    let model = promise_model(
        r#"
async function load(): Promise<Int, never> {
  try {
    return await failSub();
  } catch ([code]) {
    return 0;
  }
}
"#,
    );
    assert_message_mentions(&model, "E4011", "SubErr");
    let load = entry_symbol(&model, "load");
    let inferred = *model
        .flow()
        .inferred_async_errors
        .get(&load)
        .expect("array catch pattern leaves the rejection unhandled");
    assert_eq!(model.display_type(inferred), "SubErr");
}

#[test]
fn guarded_catch_all_does_not_clear_rejections() {
    let model = promise_model(
        r#"
async function load(cond: Boolean): Promise<Int, never> {
  try {
    return await failSub();
  } catch (e) if (cond) {
    return 0;
  }
}
"#,
    );
    assert_message_mentions(&model, "E4011", "SubErr");
}

#[test]
fn catch_all_clears_remaining_rejections() {
    let model = promise_model(
        r#"
async function load(): Promise<Int, never> {
  try {
    return await failSub();
  } catch (e) {
    return 0;
  }
}
"#,
    );
    assert_clean(&model);
    let load = entry_symbol(&model, "load");
    assert_eq!(
        model.flow().inferred_async_errors.get(&load).copied(),
        Some(TypeId::NEVER)
    );
}

#[test]
fn synchronous_catch_is_rejected_but_finally_is_allowed() {
    let with_catch = model_of(
        r#"
function syncCatch(): Int {
  try {
    return 1;
  } catch (e) {
    return 0;
  }
}
"#,
    );
    assert_has_code(&with_catch, "E4010");

    let with_finally = model_of(
        r#"
function syncFinally(): void {
  try {
    let value = 1;
  } finally {
    let cleanup = 2;
  }
}
"#,
    );
    assert_clean(&with_finally);
}

#[test]
fn readonly_check_flow_entry_point_reports_match_errors() {
    let output = check_file(
        "/entry.tsp",
        r#"
let flag: Boolean = true;
const label = match (flag) {
  true => "yes"
};
"#,
    );
    let flow = check_flow(&output.analysis, &output.world, &output.checked);
    assert!(flow.has_errors());
    assert!(flow
        .diagnostics
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some("E4001")));
}

// ----------------------------------------------------------------------
// `using` / `await using` disposal checks
// ----------------------------------------------------------------------

#[test]
fn using_requires_a_disposable_initializer() {
    let model = model_of(
        r#"
function f(): void {
  using bad = 1;
}
"#,
    );
    assert_has_code(&model, "E4020");
}

#[test]
fn private_dispose_does_not_satisfy_public_disposable_protocol() {
    let model = model_of(
        r#"
class PrivateResource {
  private dispose(): void {}
}

function f(): void {
  using resource = new PrivateResource();
}
"#,
    );
    assert_has_code(&model, "E4020");
}

#[test]
fn generic_promise_disposer_requires_await_using() {
    let model = model_of(
        r#"
import { Promise } from "std/async";

interface Resource<T extends Promise<void>> {
  dispose(): T;
}

function f<T extends Promise<void>>(resource: Resource<T>): void {
  using value = resource;
}
"#,
    );
    assert_has_code(&model, "E4021");
}

#[test]
fn or_pattern_bindings_must_agree_on_mutability() {
    let model = model_of(
        r#"
function f(value: Int | String): Int {
  return match (value) {
    ((x: Int) || (let x: String)) => 1
  };
}
"#,
    );
    assert_has_code(&model, "E4005");
}

#[test]
fn sync_disposable_works_with_using() {
    let model = model_of(
        r#"
class SyncResource {
  dispose(): void {}
}

function f(): void {
  using resource = new SyncResource();
}
"#,
    );
    assert_clean(&model);
}

#[test]
fn async_disposable_with_sync_using_suggests_await_using() {
    let model = model_of(
        r#"
import { Promise } from "std/async";

class AsyncResource {
  async dispose(): Promise<void> {}
}

function f(): void {
  using resource = new AsyncResource();
}
"#,
    );
    assert_message_mentions(&model, "E4021", "await using");
}

#[test]
fn await_using_requires_async_function_or_module_top_level() {
    let allowed = model_of(
        r#"
import { Promise } from "std/async";

class AsyncResource {
  async dispose(): Promise<void> {}
}

async function f(): Promise<void> {
  await using resource = new AsyncResource();
}

await using topLevel = new AsyncResource();
"#,
    );
    assert_clean(&allowed);

    let denied = model_of(
        r#"
import { Promise } from "std/async";

class AsyncResource {
  async dispose(): Promise<void> {}
}

function sync(): void {
  await using resource = new AsyncResource();
}
"#,
    );
    assert_has_code(&denied, "E4022");
}

#[test]
fn await_using_inside_trailing_closure_is_reported() {
    let model = model_of(
        r#"
import { Promise } from "std/async";

interface Thunk {
  (): Int;
}

class AsyncResource {
  async dispose(): Promise<void> {}
}

function evaluate(thunk: Thunk): Int {
  return thunk();
}

const value = evaluate {
  await using resource = new AsyncResource();
  0
};
"#,
    );
    assert_has_code(&model, "E4022");
}

// ----------------------------------------------------------------------
// SemanticModel query API
// ----------------------------------------------------------------------

const MODEL_SOURCE: &str = r#"
class Counter {
  readonly step: Int = 1;
  value: Int = 0;

  increment(by: Int): Int {
    return this.value + by;
  }

  static zero(): Counter {
    return new Counter();
  }
}

interface Named {
  name: String;
}

enum Direction {
  Up,
  Down
}

namespace MathTools {
  export function add(a: Int, b: Int): Int {
    return a + b;
  }
}

const counter = new Counter();
const next = counter.increment(2);
const total = MathTools.add(1, 2);
"#;

#[test]
fn model_symbol_and_type_positions() {
    let model = model_of(MODEL_SOURCE);
    assert_clean(&model);
    let source_id = entry_source_id(&model);

    let counter_decl = MODEL_SOURCE
        .find("counter = new")
        .expect("counter declaration") as u32;
    let counter_symbol = model
        .symbol_at(source_id, counter_decl)
        .expect("declaration symbol");
    assert_eq!(model.symbols().symbol(counter_symbol).name, "counter");
    assert_eq!(
        model.symbol_at(source_id, counter_decl + 1),
        Some(counter_symbol)
    );

    let counter_ref = MODEL_SOURCE
        .find("counter.increment")
        .expect("counter reference") as u32;
    assert_eq!(
        model.symbol_at(source_id, counter_ref + 1),
        Some(counter_symbol)
    );

    let definition = model.definition_span(counter_symbol);
    assert_eq!(definition.source, source_id);
    assert_eq!(definition.start, counter_decl);
    assert_eq!(definition.end, counter_decl + "counter".len() as u32);

    let add_ref = MODEL_SOURCE.find("add(1, 2)").expect("add reference") as u32;
    let add_symbol = model
        .symbol_at(source_id, add_ref + 1)
        .expect("namespace member symbol");
    assert_eq!(model.symbols().symbol(add_symbol).name, "add");
    let add_decl = MODEL_SOURCE.find("function add").expect("add declaration") + "function ".len();
    let add_definition = model.definition_span(add_symbol);
    assert_eq!(add_definition.source, source_id);
    assert_eq!(add_definition.start, add_decl as u32);
    assert_eq!(add_definition.end, (add_decl + "add".len()) as u32);

    let counter_ty = model
        .type_at(source_id, counter_ref + 1)
        .expect("counter type");
    assert_eq!(model.display_type(counter_ty), "Counter");

    let increment_call = MODEL_SOURCE.find("increment(2)").expect("increment call");
    let literal_offset = increment_call + "increment(".len();
    let literal_ty = model
        .type_at(source_id, literal_offset as u32)
        .expect("literal type");
    assert_eq!(model.display_type(literal_ty), "2");
    let call_ty = model
        .type_at(source_id, (increment_call + "increment".len()) as u32)
        .expect("call type");
    assert_eq!(model.display_type(call_ty), "Int");

    let next_symbol = entry_symbol(&model, "next");
    let next_decl = MODEL_SOURCE
        .find("next = counter")
        .expect("next declaration") as u32;
    assert_eq!(
        model.type_at(source_id, next_decl + 1),
        model.type_of_symbol(next_symbol)
    );
}

#[test]
fn model_resolves_expressions_and_calls() {
    let model = model_of(MODEL_SOURCE);
    assert_clean(&model);

    let entry = model.modules().entry;
    let increment_call = top_level_variable_expr(&model, "next");
    let increment_ty = model
        .type_of_expr(entry, increment_call.id)
        .expect("increment call type");
    assert_eq!(model.display_type(increment_ty), "Int");
    match model
        .resolved_call(entry, increment_call.id)
        .expect("increment call resolution")
    {
        ResolvedCall::Method { name, .. } => assert_eq!(name, "increment"),
        other => panic!("expected a method call, got {other:?}"),
    }

    let add_call = top_level_variable_expr(&model, "total");
    let add_ty = model
        .type_of_expr(entry, add_call.id)
        .expect("add call type");
    assert_eq!(model.display_type(add_ty), "Int");
    match model
        .resolved_call(entry, add_call.id)
        .expect("add call resolution")
    {
        ResolvedCall::Function { symbol, .. } => {
            assert_eq!(model.symbols().symbol(*symbol).name, "add")
        }
        other => panic!("expected a function call, got {other:?}"),
    }

    assert_eq!(
        model.type_of_symbol(entry_symbol(&model, "next")),
        Some(increment_ty)
    );
    assert_eq!(
        model.type_of_symbol(entry_symbol(&model, "total")),
        Some(add_ty)
    );
}

#[test]
fn model_members_cover_classes_interfaces_enums_and_namespaces() {
    let model = model_of(MODEL_SOURCE);
    assert_clean(&model);

    let instance_ty = model
        .type_of_symbol(entry_symbol(&model, "counter"))
        .expect("counter type");
    assert_eq!(model.display_type(instance_ty), "Counter");
    let instance_members = model.members_of_type(instance_ty);
    assert_eq!(
        member_names(&instance_members),
        vec!["increment", "step", "value"]
    );
    let increment = member(&instance_members, "increment");
    assert!(increment.is_method);
    assert!(!increment.is_static);
    assert!(!increment.is_readonly);
    let step = member(&instance_members, "step");
    assert!(step.is_readonly);
    assert!(!step.is_method);
    assert_eq!(model.display_type(step.ty), "Int");

    let class_ty = model
        .type_of_symbol(entry_symbol(&model, "Counter"))
        .expect("class type");
    let static_members = model.members_of_type(class_ty);
    assert_eq!(member_names(&static_members), vec!["zero"]);
    assert!(static_members[0].is_static);
    assert!(static_members[0].is_method);

    let interface_ty = model
        .type_of_symbol(entry_symbol(&model, "Named"))
        .expect("interface type");
    assert_eq!(model.display_type(interface_ty), "Named");
    let interface_members = model.members_of_type(interface_ty);
    assert_eq!(member_names(&interface_members), vec!["name"]);
    assert_eq!(model.display_type(interface_members[0].ty), "String");

    let enum_ty = model
        .type_of_symbol(entry_symbol(&model, "Direction"))
        .expect("enum type");
    let variants = model.members_of_type(enum_ty);
    assert_eq!(member_names(&variants), vec!["Down", "Up"]);
    assert!(variants.iter().all(|variant| variant.is_static));

    let namespace_ty = model
        .type_of_symbol(entry_symbol(&model, "MathTools"))
        .expect("namespace type");
    assert_eq!(model.display_type(namespace_ty), "typeof MathTools");
    let namespace_members = model.members_of_type(namespace_ty);
    assert_eq!(member_names(&namespace_members), vec!["add"]);
    assert!(namespace_members[0].is_static);
    assert!(namespace_members[0].is_method);
}

#[test]
fn declaration_module_namespace_functions_remain_methods() {
    let model = model_of(
        r#"
import * as Math from "std/math"

export function main(): void {}
"#,
    );
    assert_clean(&model);

    let namespace_ty = model
        .type_of_symbol(entry_symbol(&model, "Math"))
        .expect("import namespace type");
    let members = model.members_of_type(namespace_ty);
    let absolute = member(&members, "absolute");
    assert_eq!(absolute.kind, MemberKind::Method);
    assert!(absolute.is_method);
    assert!(absolute.is_static);
    assert!(absolute.is_readonly);
    assert!(matches!(
        model.symbols().symbol(absolute.symbol).kind,
        SymbolKind::Function
    ));
}

#[test]
fn enum_member_descriptor_preserves_static_identity_and_tagged_payloads() {
    let model = model_of(
        r#"
enum ArchitectureTarget {
  X86 = 0,
  Arm64 = 1
}
enum Shape {
  Circle(radius: Float, label?: String),
  Square(side: Float)
}
const value: ArchitectureTarget = ArchitectureTarget.X86;
"#,
    );
    assert_clean(&model);

    let enum_symbol = entry_symbol(&model, "ArchitectureTarget");
    let namespace_ty = model
        .type_of_symbol(enum_symbol)
        .expect("enum namespace type");
    let variants = model.members_of_type(namespace_ty);
    assert_eq!(member_names(&variants), vec!["Arm64", "X86"]);
    let x86 = member(&variants, "X86");
    assert_eq!(x86.kind, MemberKind::EnumMember);
    assert_eq!(x86.owner, enum_symbol);
    assert_eq!(
        model.symbols().symbol(x86.symbol).kind,
        SymbolKind::EnumMember
    );
    assert_eq!(x86.constant_value.as_deref(), Some("0"));
    assert!(x86.is_static);
    assert!(x86.is_readonly);
    assert_eq!(x86.declaration_span.source, entry_source_id(&model));

    let value_ty = model
        .type_of_symbol(entry_symbol(&model, "value"))
        .expect("nominal enum value type");
    assert_eq!(model.display_type(value_ty), "ArchitectureTarget");
    assert!(
        model.members_of_type(value_ty).is_empty(),
        "nominal enum values must not expose static variants"
    );

    let shape_ty = model
        .type_of_symbol(entry_symbol(&model, "Shape"))
        .expect("tagged enum namespace type");
    let shape_members = model.members_of_type(shape_ty);
    let circle = member(&shape_members, "Circle");
    assert_eq!(circle.kind, MemberKind::EnumMember);
    assert!(circle.is_method, "tagged variants retain callable metadata");
    assert_eq!(
        circle
            .params
            .iter()
            .map(|param| param.name.as_str())
            .collect::<Vec<_>>(),
        vec!["radius", "label"]
    );
    assert!(!circle.params[0].is_optional);
    assert!(circle.params[1].is_optional);
}

#[test]
fn model_lists_visible_symbols_in_module() {
    let model = model_of(MODEL_SOURCE);
    assert_clean(&model);
    let visible: Vec<String> = model
        .visible_symbols_in_module(model.modules().entry)
        .into_iter()
        .map(|symbol| model.symbols().symbol(symbol).name.clone())
        .collect();
    for expected in [
        "Counter",
        "Named",
        "Direction",
        "MathTools",
        "counter",
        "next",
        "total",
    ] {
        assert!(
            visible.iter().any(|name| name == expected),
            "`{expected}` should be visible in the entry module, got:\n{visible:?}"
        );
    }
}

#[test]
fn model_inspects_standard_library_class_members_and_definitions() {
    let source = r#"
import { AbortController } from "std/async";
const controller = new AbortController();
"#;
    let model = model_of(source);
    assert_clean(&model);

    let controller_ty = model
        .type_of_symbol(entry_symbol(&model, "controller"))
        .expect("controller type");
    assert_eq!(model.display_type(controller_ty), "AbortController");
    let members = model.members_of_type(controller_ty);
    assert_eq!(member_names(&members), vec!["abort", "dispose", "signal"]);
    assert!(member(&members, "abort").is_method);
    assert!(member(&members, "dispose").is_method);
    let signal = member(&members, "signal");
    assert!(signal.is_readonly);
    assert!(!signal.is_method);

    let source_id = entry_source_id(&model);
    let class_ref = source
        .find("new AbortController")
        .expect("AbortController reference")
        + "new ".len();
    let class_symbol = model
        .symbol_at(source_id, class_ref as u32)
        .expect("imported class symbol");
    assert_eq!(model.symbols().symbol(class_symbol).name, "AbortController");
    let definition = model.definition_span(class_symbol);
    assert_ne!(definition.source, source_id);
}

#[test]
fn model_analyze_project_uses_the_supplied_module_source() {
    let fs = MemoryFs::new().with(
        "/project/main.tsp",
        r#"
import { value } from "./missing";
const result = value;
"#,
    );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert!(model.has_errors());
    assert_eq!(
        model
            .modules()
            .iter()
            .find(|module| module.id == model.modules().entry)
            .expect("entry module is loaded")
            .path,
        "/project/main.tsp"
    );
}

// ----------------------------------------------------------------------
// Standard library declaration files
// ----------------------------------------------------------------------

#[test]
fn standard_library_declaration_files_check_without_errors() {
    let std_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../stdlib/std");
    let files = [
        "ast.d.tsp",
        "async.d.tsp",
        "collections.d.tsp",
        "encoding.d.tsp",
        "index.d.tsp",
        "math.d.tsp",
        "operator.d.tsp",
        "process.d.tsp",
        "time.d.tsp",
        "types.d.tsp",
    ];
    for file in files {
        let path = std_dir.join(file);
        let model = SemanticModel::analyze_disk_file(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()));
        assert!(
            !model.has_errors(),
            "{} reported errors:\n{}",
            path.display(),
            render(&model)
        );
        assert!(
            !model.flow().has_errors(),
            "flow checks must skip declaration file {}:\n{}",
            path.display(),
            render(&model)
        );
    }
}

#[test]
fn declaration_files_skip_control_flow_checks() {
    let model = SemanticModel::analyze_file(
        "/probe.d.tsp",
        r#"
function pick(flag: Boolean): Int {
  return match (flag) {
    true => 1
  };
}
"#,
    );
    assert!(
        !model.flow().has_errors(),
        "declaration files must skip flow checks:\n{}",
        render(&model)
    );
}

// ----------------------------------------------------------------------
// Multi-module flow checks and `(ModuleId, NodeId)` keying (P0-1)
// ----------------------------------------------------------------------

fn module_id_by_path(model: &SemanticModel, suffix: &str) -> tsp_sema::ModuleId {
    model
        .modules()
        .iter()
        .find(|module| module.path.ends_with(suffix))
        .unwrap_or_else(|| panic!("no loaded module with path ending in `{suffix}`"))
        .id
}

fn module_var_init<'a>(
    model: &'a SemanticModel,
    module: tsp_sema::ModuleId,
    name: &str,
) -> &'a Expr {
    let loaded = model
        .modules()
        .iter()
        .find(|loaded| loaded.id == module)
        .expect("module is loaded");
    for item in &loaded.ast.items {
        let ModuleItem::Statement(statement) = item else {
            continue;
        };
        let StmtKind::Variable(variable) = &statement.kind else {
            continue;
        };
        let BindingPattern::Ident { name: ident, .. } = &variable.pattern else {
            continue;
        };
        if ident.name == name {
            return variable
                .default
                .as_deref()
                .unwrap_or_else(|| panic!("variable `{name}` has no initializer"));
        }
    }
    panic!("no variable named `{name}` in module");
}

#[test]
fn imported_module_non_exhaustive_match_is_reported() {
    let fs = MemoryFs::new()
        .with(
            "/project/main.tsp",
            r#"
import { classify } from "./lib";
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
export function classify(flag: Boolean): String {
  return match (flag) {
    true => "yes"
  };
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert_message_mentions(&model, "E4001", "false");
}

#[test]
fn imported_module_unhandled_await_rejection_is_reported() {
    let fs = MemoryFs::new()
        .with(
            "/project/main.tsp",
            r#"
import { load } from "./lib";
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
import { Promise } from "std/async";
import { Error } from "std";

class LibErr extends Error {}

function fail(): Promise<Int, LibErr> {
  return Promise.reject<Int, LibErr>(new LibErr());
}

export async function load(): Promise<Int, never> {
  const value = await fail();
  return value;
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert_message_mentions(&model, "E4011", "LibErr");
}

#[test]
fn imported_module_invalid_using_resource_is_reported() {
    let fs = MemoryFs::new()
        .with(
            "/project/main.tsp",
            r#"
import { run } from "./lib";
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
export function run(): void {
  using bad = 1;
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert_message_mentions(&model, "E4020", "does not implement `Disposable`");
}

#[test]
fn colliding_node_ids_keep_distinct_expr_types_across_modules() {
    let fs = MemoryFs::new()
        .with(
            "/project/main.tsp",
            r#"
import { result } from "./lib";
const marker: Int = 1;
export const total: Int = marker;
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
import { Promise } from "std/async";
const marker: String = "text";
export const result: String = marker;
"#,
        );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert_clean(&model);

    let entry = model.modules().entry;
    let lib = module_id_by_path(&model, "lib.tsp");
    assert_ne!(entry, lib);

    let entry_literal = module_var_init(&model, entry, "marker");
    let lib_literal = module_var_init(&model, lib, "marker");
    // The two files have identical statement shapes, so their node ids collide.
    assert_eq!(
        entry_literal.id, lib_literal.id,
        "expected the two literal nodes to share a numeric NodeId"
    );

    let entry_ty = model
        .type_of_expr(entry, entry_literal.id)
        .expect("entry literal type");
    let lib_ty = model
        .type_of_expr(lib, lib_literal.id)
        .expect("lib literal type");
    assert_ne!(entry_ty, lib_ty);
    assert_eq!(model.display_type(entry_ty), "1");
    assert!(
        model.display_type(lib_ty).contains("text"),
        "expected the library literal type, got {}",
        model.display_type(lib_ty)
    );

    let entry_marker = module_var_init(&model, entry, "total");
    let lib_marker = module_var_init(&model, lib, "result");
    assert_eq!(entry_marker.id, lib_marker.id);
    let entry_ref = model
        .analysis()
        .value_refs
        .get(&(entry, entry_marker.id))
        .copied()
        .expect("entry marker reference");
    let lib_ref = model
        .analysis()
        .value_refs
        .get(&(lib, lib_marker.id))
        .copied()
        .expect("lib marker reference");
    assert_ne!(entry_ref, lib_ref);
    assert_eq!(model.symbols().symbol(entry_ref).name, "marker");
    assert_eq!(model.symbols().symbol(entry_ref).module, entry);
    assert_eq!(model.symbols().symbol(lib_ref).name, "marker");
    assert_eq!(model.symbols().symbol(lib_ref).module, lib);
}

// ----------------------------------------------------------------------
// Dynamic `import()` and `typeof import(...)` (P0-2)
// ----------------------------------------------------------------------

const DYNAMIC_IMPORT_MAIN: &str = r#"
import { Promise } from "std/async";
import { Error } from "std";
import { value } from "./lib";

const loaded = import("./lib");
const modulePromise: Promise<typeof import("./lib"), Error> = import("./lib");

async function load(): Promise<Int, Error> {
  const namespace = await import("./lib");
  return namespace.value;
}
"#;

const DYNAMIC_IMPORT_LIB: &str = r#"
export const value: Int = 7;
"#;

#[test]
fn dynamic_import_loads_target_and_types_as_promise_namespace() {
    let fs = MemoryFs::new()
        .with("/project/main.tsp", DYNAMIC_IMPORT_MAIN)
        .with("/project/lib.tsp", DYNAMIC_IMPORT_LIB);
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert_clean(&model);

    let entry = model.modules().entry;
    let lib = module_id_by_path(&model, "lib.tsp");
    // The dynamic specifier alone must pull `./lib` into the module graph.
    assert_ne!(entry, lib);

    let loaded = module_var_init(&model, entry, "loaded");
    assert!(matches!(loaded.kind, tsp_syntax::ast::ExprKind::Import(_)));
    let loaded_ty = model
        .type_of_expr(entry, loaded.id)
        .expect("dynamic import type");
    let display = model.display_type(loaded_ty);
    assert!(
        display.starts_with("Promise<") && display.contains("typeof"),
        "expected `Promise<typeof ...>`, got `{display}`"
    );
}

#[test]
fn typeof_import_resolves_to_the_target_namespace_type() {
    let fs = MemoryFs::new()
        .with(
            "/project/main.tsp",
            r#"
type LibNamespace = typeof import("./lib");

function readValue(lib: LibNamespace): Int {
  return lib.value + lib.twice(1);
}
"#,
        )
        .with(
            "/project/lib.tsp",
            r#"
export const value: Int = 7;
export function twice(input: Int): Int {
  return input * 2;
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert_clean(&model);
    let lib = module_id_by_path(&model, "lib.tsp");
    assert_ne!(model.modules().entry, lib);
}

#[test]
fn dynamic_import_of_a_missing_module_is_reported() {
    let model = model_of(
        r#"
const loaded = import("./missing");
"#,
    );
    assert_message_mentions(&model, "E2103", "cannot resolve module `./missing`");
}

#[test]
fn typeof_import_of_a_missing_module_is_reported() {
    let model = model_of(
        r#"
type Missing = typeof import("./missing");

function read(missing: Missing): void {}
"#,
    );
    assert_message_mentions(&model, "E2103", "cannot resolve module `./missing`");
}

// ----------------------------------------------------------------------
// `using` / `await using` completions (P0-3)
// ----------------------------------------------------------------------

#[test]
fn using_declaration_requires_an_initializer() {
    let model = model_of(
        r#"
function f(): void {
  using missing;
  await using alsoMissing;
}
"#,
    );
    let messages = diagnostic_messages(&model, "E4023");
    assert_eq!(
        messages.len(),
        2,
        "expected one missing-initializer diagnostic per declaration, got {messages:?}\n{}",
        render(&model)
    );
}

#[test]
fn annotated_await_using_keeps_await_semantics() {
    let clean = model_of(
        r#"
import { Promise } from "std/async";

class AsyncResource {
  async dispose(): Promise<void> {}
}

async function create(): Promise<AsyncResource> {
  return new AsyncResource();
}

async function f(): Promise<void> {
  await using direct: AsyncResource = new AsyncResource();
  await using awaited: AsyncResource = create();
}
"#,
    );
    assert_clean(&clean);

    let mismatch = model_of(
        r#"
import { Promise } from "std/async";

class AsyncResource {
  async dispose(): Promise<void> {}
}

async function f(): Promise<void> {
  await using wrong: Int = new AsyncResource();
}
"#,
    );
    assert_has_code(&mismatch, "E3055");
}

#[test]
fn for_using_initializer_and_loop_bindings_are_checked() {
    let clean = model_of(
        r#"
import { Promise } from "std/async";

class SyncResource {
  dispose(): void {}
}

class AsyncResource {
  async dispose(): Promise<void> {}
}

function classic(): void {
  for (using resource = new SyncResource(); false; ) {
  }
}

async function loops(): Promise<void> {
  const syncItems = [new SyncResource()];
  for (using item of syncItems) {
  }
  for (await using item of syncItems) {
  }
  for await (using item of syncItems) {
  }
  const asyncItems = [new AsyncResource()];
  for (await using item of asyncItems) {
  }
  for await (await using item of asyncItems) {
  }
}
"#,
    );
    assert_clean(&clean);

    let bad_initializer = model_of(
        r#"
function classic(): void {
  for (using bad = 1; false; ) {
  }
}
"#,
    );
    assert_has_code(&bad_initializer, "E4020");

    let missing_initializer = model_of(
        r#"
function classic(): void {
  for (using missing; false; ) {
  }
}
"#,
    );
    assert_has_code(&missing_initializer, "E4023");

    let bad_binding = model_of(
        r#"
function loops(): void {
  const items = [1, 2, 3];
  for (using item of items) {
  }
}
"#,
    );
    assert_has_code(&bad_binding, "E4020");

    let sync_await_binding = model_of(
        r#"
import { Promise } from "std/async";

class AsyncResource {
  async dispose(): Promise<void> {}
}

function loops(): void {
  const items = [new AsyncResource()];
  for (await using item of items) {
  }
}
"#,
    );
    assert_has_code(&sync_await_binding, "E4022");
}

#[test]
fn union_resource_requires_every_member_to_be_disposable() {
    let bad = model_of(
        r#"
class DisposableResource {
  dispose(): void {}
}

class PlainResource {}

function f(resource: DisposableResource | PlainResource): void {
  using active = resource;
}
"#,
    );
    assert_message_mentions(&bad, "E4020", "PlainResource");

    let clean = model_of(
        r#"
class FirstResource {
  dispose(): void {}
}

class SecondResource {
  dispose(): void {}
}

function f(resource: FirstResource | SecondResource | null): void {
  using active = resource;
}
"#,
    );
    assert_clean(&clean);
}

#[test]
fn intersection_and_deep_inheritance_resources_are_disposable() {
    let intersection = model_of(
        r#"
class DisposableResource {
  dispose(): void {}
}

class Marker {}

function f(resource: DisposableResource & Marker): void {
  using active = resource;
}
"#,
    );
    assert_clean(&intersection);

    let mut source = String::from("class Base {\n  dispose(): void {}\n}\n");
    source.push_str("class Level0 extends Base {}\n");
    for level in 1..20 {
        source.push_str(&format!(
            "class Level{level} extends Level{} {{}}\n",
            level - 1
        ));
    }
    source.push_str("function deep(resource: Level19): void {\n  using active = resource;\n}\n");
    let deep = model_of(&source);
    assert_clean(&deep);
}
