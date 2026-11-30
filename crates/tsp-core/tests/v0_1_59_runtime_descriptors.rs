use tsp::check::analyze_project_sources_with_target;
use tsp::project::ProjectSource;
use tsp::resolve::RuntimeDescriptorKind;
use tsp::target::CompilationTarget;
use tsp::{check, check_project_sources, CheckPhase};

const MODEL: &str = "export class Model {}";
const CHECKS: &str = r#"
export function inspect<T>(value: T): Boolean { return value instanceof T }
export function identity<T>(value: T): T { return value as T }
"#;

fn assert_descriptor_errors(sources: &[(&str, &str)], expected: &[&str]) {
    let project = sources
        .iter()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect::<Vec<_>>();
    let diagnostics = check_project_sources(&project);
    assert_eq!(diagnostics.len(), expected.len(), "{diagnostics:#?}");
    let (_, main) = sources
        .iter()
        .find(|(path, _)| *path == "main.tsp")
        .unwrap();
    let actual = diagnostics
        .iter()
        .map(|item| {
            assert_eq!(item.path.to_str(), Some("main.tsp"));
            assert_eq!(item.phase, CheckPhase::Resolve);
            assert_eq!(
                item.diagnostic.code.as_deref(),
                Some("runtime-descriptor-unavailable"),
                "{diagnostics:#?}"
            );
            &main[item.diagnostic.span.start..item.diagnostic.span.end]
        })
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
}

#[test]
fn linked_calls_require_descriptors_only_for_runtime_parameters() {
    let main = r#"
import { type Model as Hidden } from "./model"
import { inspect as test, identity } from "./checks"
function useModel(value: Hidden): void {
  const explicit = test<Hidden>(value)
  const inferred = test(value)
  const staticExplicit: Hidden = identity<Hidden>(value)
  const staticInferred: Hidden = identity(value)
}
"#;
    assert_descriptor_errors(
        &[
            ("main.tsp", main),
            ("model.tsp", MODEL),
            ("checks.tsp", CHECKS),
        ],
        &["Hidden", "test"],
    );
    let main = main.replace("type Model", "Model");
    assert_descriptor_errors(
        &[
            ("main.tsp", &main),
            ("model.tsp", MODEL),
            ("checks.tsp", CHECKS),
        ],
        &[],
    );
}

#[test]
fn descriptor_requirements_follow_linked_reexports_and_generic_forwarding() {
    let main = r#"
import type * as Types from "./model"
import * as Checks from "./barrel"
function useModel(value: Types.Model): void {
  const explicit = Checks.forward<Types.Model>(value)
  const inferred = Checks.forward(value)
}
"#;
    let forward = r#"
import { inspect as test } from "./checks"
export function forward<U>(value: U): Boolean { return test(value) }
"#;
    assert_descriptor_errors(
        &[
            ("main.tsp", main),
            ("barrel.tsp", r#"export { forward } from "./forward""#),
            ("forward.tsp", forward),
            ("checks.tsp", CHECKS),
            ("model.tsp", MODEL),
        ],
        &["Types.Model", "Checks.forward"],
    );
}

#[test]
fn generic_construction_materializes_descriptors_even_without_a_check() {
    let main = r#"
import type { Model } from "./model"
class Box<T> { constructor(value: T) {} }
function wrap<T>(value: T): Box<T> { return new Box(value) }
function useModel(value: Model): void {
  const explicit = new Box<Model>(value)
  const inferred = Box(value)
  const forwarded = wrap<Model>(value)
  const opaque = new Box<unknown>(value)
}
"#;
    assert_descriptor_errors(
        &[("main.tsp", main), ("model.tsp", MODEL)],
        &["Model", "Box", "Model"],
    );
}

#[test]
fn late_declarations_and_shadowing_use_the_selected_callable() {
    let source = r#"
function run(value: unknown): Boolean { return outer<unknown>(value) }
function outer<T>(value: T): Boolean { return test<T>(value) }
function test<T>(value: T): Boolean { return value instanceof T }
function purelyStatic(value: unknown): unknown {
  function test<T>(value: T): T { return value as T }
  return test<unknown>(value)
}
"#;
    let diagnostics = check(source).diagnostics;
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    let diagnostic = &diagnostics[0];
    assert_eq!(diagnostic.phase, CheckPhase::Resolve);
    assert_eq!(diagnostic.code(), "runtime-descriptor-unavailable");
    assert_eq!(
        diagnostic.diagnostic.span.start,
        source.find("<unknown>").unwrap() + 1
    );
}

#[test]
fn linked_cycles_propagate_the_required_slot_and_publish_metadata() {
    let main = r#"
import type { Model } from "./model"
import { forward } from "./forward"
function useModel(value: Model): void {
  const safe = forward<Model, Number>(value, 1)
  const bad = forward<Number, Model>(1, value)
}
"#;
    let forward = r#"
import { inspect } from "./inspect"
export function forward<First, Second>(first: First, second: Second): void {
  inspect<Second, First>(second, first)
}
"#;
    let inspect = r#"
import { forward } from "./forward"
export function inspect<First, Second>(first: First, second: Second): void {
  const checked = (first as unknown) as First
  forward<Second, First>(second, checked)
}
"#;
    let sources = [
        ("main.tsp", main),
        ("inspect.tsp", inspect),
        ("forward.tsp", forward),
        ("model.tsp", MODEL),
    ];
    assert_descriptor_errors(&sources, &["Model"]);
    let project = sources
        .iter()
        .rev()
        .map(|(path, source)| ProjectSource::new(*path, *source))
        .collect::<Vec<_>>();
    let analysis = analyze_project_sources_with_target(&project, CompilationTarget::default());
    let requirements = analysis
        .runtime_descriptor_requirements
        .iter()
        .map(|requirement| {
            assert_eq!(requirement.kind, RuntimeDescriptorKind::RuntimeCheck);
            (requirement.origin.as_str(), requirement.parameter_index)
        })
        .collect::<Vec<_>>();
    assert_eq!(
        requirements,
        [("forward.tsp::forward", 1), ("inspect.tsp::inspect", 0)]
    );
    assert_eq!(analysis.diagnostics.len(), 1, "{analysis:#?}");
}

#[test]
fn linked_methods_and_constructors_propagate_runtime_checks() {
    let main = r#"
import type { Model } from "./model"
import { Box, Decoder, Checker } from "./constructors"
function useModel(value: Model): void {
  const badClass = Box<unknown>(value)
  const badConstructor = new Decoder(value)
  const badMethod = Checker.inspect<Model>(value)
  const ok = Checker.inspect(4)
}
"#;
    let constructors = r#"
export class Box<T> {
  constructor(value: T) { const possible = value instanceof T }
}
export class Decoder {
  constructor<T>(value: T) { const possible = value instanceof T }
}
export class Checker {
  static inspect<T>(value: T): Boolean { return value instanceof T }
}
"#;
    assert_descriptor_errors(
        &[
            ("main.tsp", main),
            ("constructors.tsp", constructors),
            ("model.tsp", MODEL),
        ],
        &["unknown", "Decoder", "Model"],
    );
}

#[test]
fn runtime_type_parameters_do_not_trigger_false_constraint_or_implements_errors() {
    let source = r#"
interface Hashable {
  hash(): Number
}
interface Visitor<K extends Hashable, V, Source> {
  (value: V, key: K, source: Source): void
}
interface ReadonlyStore<K extends Hashable, V> {
  forEach(callback: Visitor<K, V, ReadonlyStore<K, V>>): void
}
class Store<K extends Hashable, V> implements ReadonlyStore<K, V> {
  forEach(callback: Visitor<K, V, Store<K, V>>): void {}
}
class Forward<T extends Hashable> {
  static echo<U extends Hashable>(value: U): U {
    return value
  }
  run(value: T): T {
    return Forward.echo(value)
  }
}
"#;
    let diagnostics = check(source).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:#?}");
}
