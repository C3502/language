//! Effect analysis coverage for the built-in `@Inject` / `@Provide` macros:
//! exact-key matching, tags, aggregation vs exported contracts, lexical
//! closure capture, higher-order array pass-through, OOP overrides, overloads,
//! class-field injection and `@Provide using` escape checks.

use tsp_diagnostics::render_all;
use tsp_sema::effects::CapabilitySource;
use tsp_sema::{MemoryFs, SemanticModel, SymbolId};

fn model_of(source: &str) -> SemanticModel {
    SemanticModel::analyze_file("/entry.tsp", source)
}

fn render(model: &SemanticModel) -> String {
    render_all(&model.diagnostics(), model.sources())
}

fn has_code(model: &SemanticModel, code: &str) -> bool {
    model
        .diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some(code))
}

fn entry_symbol(model: &SemanticModel, name: &str) -> SymbolId {
    model
        .symbols()
        .iter_symbols()
        .find(|symbol| symbol.module == model.modules().entry && symbol.name == name)
        .unwrap_or_else(|| panic!("missing entry-module symbol `{name}`"))
        .id
}

fn key_name(model: &SemanticModel, key: &tsp_sema::ty::CapabilityKey) -> String {
    let ty = model.types().display(key.ty, model.symbols());
    match &key.tag {
        Some(tag) => format!("{ty}@{tag}"),
        None => ty,
    }
}

fn requirement_names(model: &SemanticModel, symbol: SymbolId) -> Vec<String> {
    let mut names: Vec<String> = model
        .effects()
        .requirements_of(symbol)
        .iter()
        .map(|key| key_name(model, key))
        .collect();
    names.sort();
    names
}

fn provider_symbol_named(model: &SemanticModel, name: &str) -> Option<SymbolId> {
    model
        .effects()
        .resolutions
        .values()
        .flatten()
        .find_map(|resolution| match &resolution.source {
            CapabilitySource::LocalProvide { symbol }
            | CapabilitySource::ClosureCapture { provider: symbol } => {
                (model.symbols().symbol(*symbol).name == name).then_some(*symbol)
            }
            CapabilitySource::FunctionParameter { .. } => None,
        })
}

const PRELUDE: &str = r#"
import { Forward, Inject, Provide } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
class L implements Logger { log(): Int { return 1; } }
class C implements Clock { now(): Int { return 2; } }
"#;

#[test]
fn exact_key_matching_does_not_match_subtypes() {
    let source = format!(
        r#"{PRELUDE}
function needsLogger(): Int {{
  @Inject const logger: Logger;
  return logger.log();
}}
function main(): Int {{
  @Provide const file: L = new L();
  return needsLogger();
}}
main();
"#
    );
    let model = model_of(&source);
    // `L` is a `Logger`, but a capability key is matched exactly by
    // `(Type, Tag?)`, so providing `L` does not satisfy a `Logger` need.
    assert_eq!(
        requirement_names(&model, entry_symbol(&model, "main")),
        vec!["Logger".to_string()],
        "{}",
        render(&model)
    );

    let exported = format!(
        r#"{PRELUDE}
function needsLogger(): Int {{
  @Inject const logger: Logger;
  return logger.log();
}}
function main(): Int {{
  @Provide(Logger) const file: L = new L();
  return needsLogger();
}}
main();
"#
    );
    let model = model_of(&exported);
    assert!(!model.has_errors(), "{}", render(&model));
    assert!(requirement_names(&model, entry_symbol(&model, "main")).is_empty());
}

#[test]
fn tagged_providers_resolve_exact_tag() {
    let model = model_of(
        r#"
import { Forward, Inject, Provide } from "std";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
@Provide("primary") const primary: Logger = new L();
@Provide("backup") const backup: Logger = new L();
function pick(): Int {
  @Inject("backup") const logger: Logger;
  return logger.log();
}
pick();
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    assert!(requirement_names(&model, entry_symbol(&model, "pick")).is_empty());
    let backup = entry_symbol(&model, "backup");
    assert!(
        provider_symbol_named(&model, "backup") == Some(backup),
        "the tagged injection must select the `backup` provider, got {:?}",
        model.effects().resolutions
    );
}

#[test]
fn exported_function_with_explicit_contract_is_clean() {
    let model = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
@Inject(Logger)
export function run(): Int {
  @Inject const logger: Logger;
  return logger.log();
}
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    assert_eq!(
        requirement_names(&model, entry_symbol(&model, "run")),
        vec!["Logger".to_string()]
    );
}

#[test]
fn mixing_multiple_types_and_a_tag_is_rejected() {
    let inject = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
@Inject(Logger, Clock, "tag")
function run(): Int { return 0; }
run();
"#,
    );
    assert!(has_code(&inject, "E4042"), "{}", render(&inject));

    let provide = model_of(
        r#"
import { Forward, Provide } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
class L implements Logger, Clock { log(): Int { return 1; } now(): Int { return 2; } }
@Provide(Logger, Clock, "tag") const both: L = new L();
"#,
    );
    assert!(has_code(&provide, "E4042"), "{}", render(&provide));
}

#[test]
fn inner_block_provider_shadows_outer_block() {
    let model = model_of(
        r#"
import { Forward, Inject, Provide } from "std";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
@Provide const outer: Logger = new L();
function pick(): Int {
  {
    @Provide const inner: Logger = new L();
    @Inject const logger: Logger;
    return logger.log();
  }
}
pick();
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    assert_eq!(
        provider_symbol_named(&model, "inner"),
        Some(entry_symbol(&model, "inner"))
    );
}

#[test]
fn module_top_level_provider_does_not_leak_across_modules() {
    let fs = MemoryFs::new()
        .with(
            "/project/log.tsp",
            r#"
import { Forward, Inject } from "std";
export interface Logger { log(): Int; }
@Inject(Logger)
export function needsLogger(): Int {
  @Inject const logger: Logger;
  return logger.log();
}
"#,
        )
        .with(
            "/project/provider.tsp",
            r#"
import { Forward, Inject, Provide } from "std";
import { Logger } from "./log";
class L implements Logger { log(): Int { return 1; } }
@Provide const logger: Logger = new L();
export function useLocal(): Int {
  @Inject const l: Logger;
  return l.log();
}
"#,
        )
        .with(
            "/project/main.tsp",
            r#"
import { Forward, Inject, Provide } from "std";
import { Logger, needsLogger } from "./log";
import { useLocal } from "./provider";
class MainLogger implements Logger { log(): Int { return 0; } }
@Provide const mainLogger: Logger = new MainLogger();
const before: Int = useLocal();
const value: Int = needsLogger();
"#,
        );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert!(!model.has_errors(), "{}", render(&model));
    // `provider.tsp` satisfies its own `Logger` need through its module-top
    // `@Provide`, but that provider is not visible from `main.tsp`; the call
    // to `needsLogger` therefore stays a caller-supplied (module-level) need.
    let needs_logger = model
        .symbols()
        .iter_symbols()
        .find(|symbol| {
            symbol.name == "needsLogger" && symbol.kind == tsp_sema::SymbolKind::Function
        })
        .map(|symbol| symbol.id)
        .expect("needsLogger symbol");
    assert_eq!(
        requirement_names(&model, needs_logger),
        vec!["Logger".to_string()]
    );
    let entry = model.modules().entry;
    let leaked = model
        .effects()
        .resolutions
        .iter()
        .any(|((module, _), resolutions)| {
            *module == entry
                && resolutions.iter().any(|resolution| {
                    matches!(
                        &resolution.source,
                        CapabilitySource::LocalProvide { symbol }
                            | CapabilitySource::ClosureCapture { provider: symbol }
                            if model.symbols().symbol(*symbol).name == "logger"
                    )
                })
        });
    assert!(
        !leaked,
        "the provider module's `@Provide` must not resolve calls in `main.tsp`"
    );
}

#[test]
fn closure_captures_provider_at_definition_or_keeps_it_on_its_type() {
    let captured = model_of(
        r#"
import { Forward, Inject, Provide } from "std";
interface Logger { log(): Int; }
interface IntThunk { (): Int }
class L implements Logger { log(): Int { return 1; } }
function run(): Int {
  @Provide const logger: Logger = new L();
  const f: IntThunk = () => {
    @Inject const inner: Logger;
    return inner.log();
  };
  return f();
}
run();
"#,
    );
    assert!(!captured.has_errors(), "{}", render(&captured));
    assert!(
        captured
            .effects()
            .closure_requirements
            .values()
            .all(|keys| keys.is_empty()),
        "a closure whose need is provided at its definition point captures it lexically: {:?}",
        captured.effects().closure_requirements
    );
    assert!(
        captured
            .effects()
            .closure_resolutions
            .values()
            .flatten()
            .any(|resolution| matches!(resolution.source, CapabilitySource::ClosureCapture { .. })),
        "expected a lexical closure capture resolution"
    );
    assert!(requirement_names(&captured, entry_symbol(&captured, "run")).is_empty());

    let retained = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
interface IntThunk { (): Int }
class L implements Logger { log(): Int { return 1; } }
function run(): IntThunk {
  return () => {
    @Inject const logger: Logger;
    return logger.log();
  };
}
run();
"#,
    );
    assert!(
        retained
            .effects()
            .closure_requirements
            .values()
            .any(|keys| keys.iter().any(|key| key_name(&retained, key) == "Logger")),
        "without a definition-site provider the closure keeps `Logger` on its callable type: {:?}",
        retained.effects().closure_requirements
    );
}

#[test]
fn array_map_callback_injects_propagate_to_the_call_site() {
    let model = model_of(
        r#"
import { Forward, Inject, Provide } from "std";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
function mapWithLogger(values: Int[]): Int[] {
  return values.map((value: Int): Int => {
    @Inject const logger: Logger;
    return value + logger.log();
  });
}
function main(): Int[] {
  @Provide const logger: Logger = new L();
  return mapWithLogger([1, 2]);
}
main();
"#,
    );
    assert!(
        model
            .effects()
            .requirements_of(entry_symbol(&model, "mapWithLogger"))
            .iter()
            .any(|key| key_name(&model, key) == "Logger"),
        "the callback's `Logger` need must propagate to the enclosing function: {}",
        render(&model)
    );
    assert!(
        requirement_names(&model, entry_symbol(&model, "main")).is_empty(),
        "the provider at the call site must satisfy the propagated need: {}",
        render(&model)
    );
}

#[test]
fn override_may_require_fewer_capabilities_but_not_more() {
    let fewer = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
interface Worker { @Inject(Logger) work(): Int; }
class SimpleWorker implements Worker {
  work(): Int { return 1; }
}
"#,
    );
    assert!(!fewer.has_errors(), "{}", render(&fewer));

    let more = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
interface Worker { work(): Int; }
class GreedyWorker implements Worker {
  @Inject(Logger) work(): Int {
    @Inject const logger: Logger;
    return logger.log();
  }
}
"#,
    );
    assert!(has_code(&more, "E4072"), "{}", render(&more));
}

#[test]
fn class_field_injection_merges_with_inherited_requirements() {
    let model = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
class L implements Logger { log(): Int { return 1; } }
class C implements Clock { now(): Int { return 2; } }
class Base {
  @Inject readonly logger: Logger;
  use(): Int { return this.logger.log(); }
}
class Derived extends Base {
  @Inject readonly clock: Clock;
  both(): Int { return this.clock.now(); }
}
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    let class_keys = |name: &str| -> Vec<String> {
        let symbol = entry_symbol(&model, name);
        let mut keys: Vec<String> = model
            .effects()
            .class_requirements
            .get(&symbol)
            .into_iter()
            .flatten()
            .map(|key| key_name(&model, key))
            .collect();
        keys.sort();
        keys
    };
    assert_eq!(class_keys("Base"), vec!["Logger".to_string()]);
    assert_eq!(
        class_keys("Derived"),
        vec!["Clock".to_string(), "Logger".to_string()]
    );
}

#[test]
fn class_fields_and_initializers_apply_to_every_constructor() {
    let model = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
@Inject(Clock)
function readClock(): Int {
  @Inject const clock: Clock;
  return clock.now();
}
class Service {
  @Inject readonly logger: Logger;
  private value: Int = readClock();
  constructor() {}
  constructor(seed: Int) { const total: Int = seed + this.value; }
}
function zero(): Service { return new Service(); }
function seeded(): Service { return new Service(1); }
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    for name in ["zero", "seeded"] {
        assert_eq!(
            requirement_names(&model, entry_symbol(&model, name)),
            vec!["Clock".to_string(), "Logger".to_string()],
            "`{name}` must require fields and initializers on every constructor: {}",
            render(&model)
        );
    }
}

#[test]
fn arrow_function_forwards_inject_parameter() {
    let model = model_of(
        r#"
import { Forward, Inject, Provide } from "std";
interface Clock { now(): Int; }
interface IntThunk { (): Int }
class C implements Clock { now(): Int { return 2; } }
const run = (@Forward thunk: IntThunk): Int => thunk();
function viaArrow(): Int {
  return run((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
}
function main(): Int {
  @Provide const clock: Clock = new C();
  return viaArrow();
}
main();
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    let run_ty = model
        .type_of_symbol(entry_symbol(&model, "run"))
        .expect("callable type");
    assert_eq!(
        model.callable_inject_param_indices(run_ty, None),
        vec![0],
        "`@Forward` on an arrow parameter must be recorded on the closure type:\n{}",
        render(&model)
    );
    assert_eq!(
        requirement_names(&model, entry_symbol(&model, "viaArrow")),
        vec!["Clock".to_string()],
        "`viaArrow` must acquire the callback's `Clock` requirement: {}",
        render(&model)
    );
    assert!(
        requirement_names(&model, entry_symbol(&model, "main")).is_empty(),
        "the provider satisfies the forwarded requirement: {}",
        render(&model)
    );
}

#[test]
fn explicit_constructor_contract_must_cover_fields_initializers_and_body() {
    let good = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
@Inject(Clock)
function readClock(): Int {
  @Inject const clock: Clock;
  return clock.now();
}
class Service {
  @Inject readonly logger: Logger;
  private value: Int = readClock();
  @Inject(Logger, Clock)
  constructor() {
    @Inject const clock: Clock;
    const total: Int = clock.now() + this.value;
  }
}
"#,
    );
    assert!(!good.has_errors(), "{}", render(&good));

    let missing_initializer = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
@Inject(Clock)
function readClock(): Int {
  @Inject const clock: Clock;
  return clock.now();
}
class Service {
  private value: Int = readClock();
  @Inject(Logger)
  constructor() {}
}
"#,
    );
    assert!(
        has_code(&missing_initializer, "E4070"),
        "explicit constructor contract must cover initializers: {}",
        render(&missing_initializer)
    );

    let missing_body = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
class Service {
  @Inject(Logger)
  constructor() {
    @Inject const clock: Clock;
    const value: Int = clock.now();
  }
}
"#,
    );
    assert!(
        has_code(&missing_body, "E4070"),
        "explicit constructor contract must cover body needs: {}",
        render(&missing_body)
    );
}

#[test]
fn overload_implementation_must_fit_every_overload_signature() {
    let bad = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
@Inject(Logger)
function fetch(x: Int): Int {
  @Inject const logger: Logger;
  return logger.log() + x;
}
function fetch(x: String): Int { return 0; }
"#,
    );
    assert!(has_code(&bad, "E4071"), "{}", render(&bad));

    let good = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
@Inject(Logger)
function fetch(x: Int): Int {
  @Inject const logger: Logger;
  return logger.log() + x;
}
@Inject(Logger)
function fetch(x: String): Int {
  return 0;
}
"#,
    );
    assert!(!good.has_errors(), "{}", render(&good));
}

const SCOPED_PRELUDE: &str = r#"
import { Forward, Inject, Provide } from "std";
import type { Promise } from "std/async";
interface Logger { log(): Int; dispose(): void; }
class L implements Logger {
  log(): Int { return 1; }
  dispose(): void {}
}
"#;

#[test]
fn provide_using_block_escape_scenarios_are_rejected() {
    let closure = model_of(&format!(
        r#"{SCOPED_PRELUDE}
interface IntThunk {{ (): Int }}
function leak(): IntThunk {{
  @Provide using res: Logger = new L();
  return () => res.log();
}}
leak();
"#
    ));
    assert!(has_code(&closure, "E4073"), "{}", render(&closure));

    let instance = model_of(&format!(
        r#"{SCOPED_PRELUDE}
class Holder {{
  @Inject readonly logger: Logger;
}}
function leak(): Holder {{
  @Provide using res: Logger = new L();
  return new Holder();
}}
leak();
"#
    ));
    assert!(has_code(&instance, "E4073"), "{}", render(&instance));

    let promise = model_of(&format!(
        r#"{SCOPED_PRELUDE}
@Inject(Logger)
async function fetchOrders(): Promise<Int, never> {{
  @Inject const logger: Logger;
  return logger.log();
}}
async function leak(): Promise<Int, never> {{
  @Provide await using res: Logger = new L();
  return fetchOrders();
}}
leak();
"#
    ));
    assert!(has_code(&promise, "E4073"), "{}", render(&promise));
}

#[test]
fn await_of_a_scoped_call_inside_the_block_is_allowed() {
    let model = model_of(&format!(
        r#"{SCOPED_PRELUDE}
@Inject(Logger)
async function fetchOrders(): Promise<Int, never> {{
  @Inject const logger: Logger;
  return logger.log();
}}
async function ok(): Promise<Int, never> {{
  @Provide await using res: Logger = new L();
  return await fetchOrders();
}}
ok();
"#
    ));
    assert!(!model.has_errors(), "{}", render(&model));
}

#[test]
fn declaration_contract_must_cover_implementation_requirements() {
    let covered = MemoryFs::new()
        .with(
            "/project/index.d.tsp",
            r#"
import { Forward, Implementation, Inject } from "std";
interface Logger { log(): Int; }
@Inject(Logger)
@Implementation("./impl.tsp")
export function save(): Int;
"#,
        )
        .with(
            "/project/impl.tsp",
            r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
export function save(): Int {
  @Inject const logger: Logger;
  return logger.log();
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/index.d.tsp", &covered);
    assert!(!model.has_errors(), "{}", render(&model));

    let omitted = MemoryFs::new()
        .with(
            "/project/index.d.tsp",
            r#"
import { Forward, Implementation } from "std";
interface Logger { log(): Int; }
@Implementation("./impl.tsp")
export function save(): Int;
"#,
        )
        .with(
            "/project/impl.tsp",
            r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
export function save(): Int {
  @Inject const logger: Logger;
  return logger.log();
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/index.d.tsp", &omitted);
    assert!(has_code(&model, "E4070"), "{}", render(&model));
}

#[test]
fn declaration_class_contract_must_cover_implementation_requirements() {
    let covered = MemoryFs::new()
        .with(
            "/project/index.d.tsp",
            r#"
import { Forward, Implementation, Inject } from "std";
interface Logger { log(): Int; }
@Implementation("./impl.tsp")
export class Service {
  @Inject readonly logger: Logger;
  run(): Int;
}
"#,
        )
        .with(
            "/project/impl.tsp",
            r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
export class Service {
  @Inject readonly logger: Logger;
  run(): Int { return this.logger.log(); }
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/index.d.tsp", &covered);
    assert!(!model.has_errors(), "{}", render(&model));

    let extra = MemoryFs::new()
        .with(
            "/project/index.d.tsp",
            r#"
import { Forward, Implementation, Inject } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
@Implementation("./impl.tsp")
export class Service {
  @Inject readonly logger: Logger;
  run(): Int;
}
"#,
        )
        .with(
            "/project/impl.tsp",
            r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
export class Service {
  @Inject readonly logger: Logger;
  run(): Int {
    @Inject const clock: Clock;
    return this.logger.log() + clock.now();
  }
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/index.d.tsp", &extra);
    assert!(has_code(&model, "E4070"), "{}", render(&model));
}

#[test]
fn declaration_constructor_contract_must_cover_implementation_construction() {
    let covered = MemoryFs::new()
        .with(
            "/project/index.d.tsp",
            r#"
import { Forward, Implementation, Inject } from "std";
interface Clock { now(): Int; }
@Implementation("./impl.tsp")
export class Service {
  @Inject(Clock)
  constructor();
}
"#,
        )
        .with(
            "/project/impl.tsp",
            r#"
import { Forward, Inject } from "std";
interface Clock { now(): Int; }
@Inject(Clock)
function readClock(): Int {
  @Inject const clock: Clock;
  return clock.now();
}
export class Service {
  private value: Int = readClock();
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/index.d.tsp", &covered);
    assert!(!model.has_errors(), "{}", render(&model));

    let omitted = MemoryFs::new()
        .with(
            "/project/index.d.tsp",
            r#"
import { Forward, Implementation } from "std";
interface Clock { now(): Int; }
@Implementation("./impl.tsp")
export class Service {
  constructor();
}
"#,
        )
        .with(
            "/project/impl.tsp",
            r#"
import { Forward, Inject } from "std";
interface Clock { now(): Int; }
@Inject(Clock)
function readClock(): Int {
  @Inject const clock: Clock;
  return clock.now();
}
export class Service {
  private value: Int = readClock();
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/index.d.tsp", &omitted);
    assert!(has_code(&model, "E4070"), "{}", render(&model));
}

#[test]
fn array_reduce_right_callback_injects_propagate_for_array_and_readonly_array() {
    let model = model_of(
        r#"
import { Forward, Inject } from "std";
import type { ReadonlyArray } from "std/collections";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
function foldMutable(values: Int[]): Int {
  return values.reduceRight((acc: Int, value: Int): Int => {
    @Inject const logger: Logger;
    return acc + value + logger.log();
  }, 0);
}
function foldReadonly(values: ReadonlyArray<Int>): Int {
  return values.reduceRight((acc: Int, value: Int): Int => {
    @Inject const logger: Logger;
    return acc + value + logger.log();
  }, 0);
}
"#,
    );
    for name in ["foldMutable", "foldReadonly"] {
        assert!(
            requirement_names(&model, entry_symbol(&model, name))
                .iter()
                .any(|key| key == "Logger"),
            "reduceRight callback `Logger` must propagate to `{name}`: {}",
            render(&model)
        );
    }
}

#[test]
fn bodyless_custom_hof_does_not_propagate_callback_injects() {
    let model = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
interface IntCallback { (value: Int): Int }
interface ReduceCallback { (acc: Int, value: Int): Int }
interface Custom {
  map(callback: IntCallback): Int;
  reduce(callback: ReduceCallback): Int;
}
function drive(custom: Custom): Int {
  return custom.map((value: Int): Int => {
    @Inject const logger: Logger;
    return value + logger.log();
  });
}
function fold(custom: Custom): Int {
  return custom.reduce((acc: Int, value: Int): Int => {
    @Inject const logger: Logger;
    return acc + value + logger.log();
  });
}
"#,
    );
    for name in ["drive", "fold"] {
        assert!(
            !requirement_names(&model, entry_symbol(&model, name))
                .iter()
                .any(|key| key == "Logger"),
            "a bodyless declaration `{name}` must not inherit Array callback propagation: {}",
            render(&model)
        );
    }
}

#[test]
fn accessor_body_injects_propagate_to_reads_and_writes() {
    let model = model_of(
        r#"
import { Forward, Inject } from "std";
interface Logger { log(): Int; }
interface Clock { now(): Int; }
class L implements Logger { log(): Int { return 1; } }
class C implements Clock { now(): Int { return 2; } }
class Reader {
  get time(): Int {
    @Inject const clock: Clock;
    return clock.now();
  }
  set time(value: Int) {
    @Inject const logger: Logger;
    logger.log();
  }
}
function read(r: Reader): Int { return r.time; }
function write(r: Reader, value: Int): void { r.time = value; }
function bump(r: Reader): void { r.time += 1; }
"#,
    );
    let keys = |name: &str| requirement_names(&model, entry_symbol(&model, name));
    assert_eq!(
        keys("read"),
        vec!["Clock".to_string()],
        "{}",
        render(&model)
    );
    assert_eq!(
        keys("write"),
        vec!["Logger".to_string()],
        "{}",
        render(&model)
    );
    assert_eq!(
        keys("bump"),
        vec!["Clock".to_string(), "Logger".to_string()],
        "{}",
        render(&model)
    );
}

#[test]
fn declared_accessor_contracts_propagate_from_interfaces_and_classes() {
    let model = model_of(
        r#"
import { Forward, Inject } from "std";
interface Clock { now(): Int; }
interface TimeSource {
  @Inject(Clock) get time(): Int;
  @Inject(Clock) set time(value: Int);
}
class DeclarationOnly {
  @Inject(Clock) get time(): Int;
  @Inject(Clock) set time(value: Int);
}
function readInterface(source: TimeSource): Int { return source.time; }
function writeInterface(source: TimeSource, value: Int): void { source.time = value; }
function readClass(source: DeclarationOnly): Int { return source.time; }
function writeClass(source: DeclarationOnly, value: Int): void { source.time = value; }
"#,
    );
    for name in ["readInterface", "writeInterface", "readClass", "writeClass"] {
        assert_eq!(
            requirement_names(&model, entry_symbol(&model, name)),
            vec!["Clock".to_string()],
            "declared accessor contract must propagate to `{name}`: {}",
            render(&model)
        );
    }
}

#[test]
fn instance_field_initializer_capabilities_aggregate_into_the_class() {
    let model = model_of(
        r#"
import { Forward, Inject } from "std";
interface Clock { now(): Int; }
class C implements Clock { now(): Int { return 1; } }
@Inject(Clock)
function readClock(): Int {
  @Inject const clock: Clock;
  return clock.now();
}
class Reader {
  readonly value: Int = readClock();
}
function build(): Reader {
  return new Reader();
}
"#,
    );
    assert!(
        requirement_names(&model, entry_symbol(&model, "build"))
            .iter()
            .any(|key| key == "Clock"),
        "instance field initializer capability must flow into `new Reader()` callers: {}",
        render(&model)
    );
    let reader = entry_symbol(&model, "Reader");
    assert!(
        model
            .effects()
            .class_requirements_of(reader)
            .iter()
            .any(|key| key_name(&model, key) == "Clock"),
        "field initializer requirements belong to the class: {}",
        render(&model)
    );
}

#[test]
fn static_field_initializer_requirements_are_checked_at_module_scope() {
    let bad = model_of(
        r#"
import { Forward, Inject } from "std";
interface Clock { now(): Int; }
class C implements Clock { now(): Int { return 1; } }
@Inject(Clock)
function readClock(): Int {
  @Inject const clock: Clock;
  return clock.now();
}
class Config {
  static value: Int = readClock();
}
"#,
    );
    assert!(
        has_code(&bad, "E4070"),
        "static field initializer needing an unprovided capability must report E4070: {}",
        render(&bad)
    );
}

#[test]
fn scoped_provider_escape_through_member_and_index_writes_is_rejected() {
    let member = model_of(&format!(
        r#"{SCOPED_PRELUDE}
interface Box {{ slot: Logger; }}
function leak(box: Box) {{
  @Provide using res: Logger = new L();
  box.slot = res;
}}
leak;
"#
    ));
    assert!(has_code(&member, "E4073"), "{}", render(&member));

    let index = model_of(&format!(
        r#"{SCOPED_PRELUDE}
function leak(arr: Logger[]) {{
  @Provide using res: Logger = new L();
  arr[0] = res;
}}
leak;
"#
    ));
    assert!(has_code(&index, "E4073"), "{}", render(&index));
}

#[test]
fn scoped_provider_escape_through_container_calls_is_rejected() {
    let push = model_of(&format!(
        r#"{SCOPED_PRELUDE}
function leak(arr: Logger[]) {{
  @Provide using res: Logger = new L();
  arr.push(res);
}}
leak;
"#
    ));
    assert!(has_code(&push, "E4073"), "{}", render(&push));

    let set = model_of(&format!(
        r#"{SCOPED_PRELUDE}
interface Store {{ set(value: Logger): void; }}
function leak(store: Store) {{
  @Provide using res: Logger = new L();
  store.set(res);
}}
leak;
"#
    ));
    assert!(has_code(&set, "E4073"), "{}", render(&set));
}

#[test]
fn scoped_provider_escape_through_returned_containers_is_rejected() {
    let returned = model_of(&format!(
        r#"{SCOPED_PRELUDE}
function leak(): Logger[] {{
  @Provide using res: Logger = new L();
  return [res];
}}
leak;
"#
    ));
    assert!(has_code(&returned, "E4073"), "{}", render(&returned));

    let container = model_of(&format!(
        r#"{SCOPED_PRELUDE}
function leak(outer: Logger[]) {{
  @Provide using res: Logger = new L();
  outer = [res];
}}
leak;
"#
    ));
    assert!(has_code(&container, "E4073"), "{}", render(&container));
}

#[test]
fn scoped_provider_local_containers_and_read_only_calls_stay_valid() {
    let model = model_of(&format!(
        r#"{SCOPED_PRELUDE}
function useDb(res: Logger): Int {{
  return res.log();
}}
function ok(flag: Boolean): Int {{
  @Provide using res: Logger = new L();
  const arr: Logger[] = [];
  arr.push(res);
  arr[0] = res;
  if (flag) {{
    arr.push(res);
  }}
  return res.log() + useDb(res);
}}
ok(true);
"#
    ));
    assert!(!model.has_errors(), "{}", render(&model));
}

#[test]
fn explicit_inject_param_forwards_direct_and_forwarded_requirements() {
    let model = model_of(
        r#"
import { Forward, Inject, Provide } from "std";
interface Clock { now(): Int; }
interface IntThunk { (): Int }
class C implements Clock { now(): Int { return 2; } }
function call(@Forward fn: IntThunk): Int {
  return fn();
}
function inner(@Forward g: IntThunk): Int {
  return g();
}
function forward(@Forward fn: IntThunk): Int {
  return inner(fn);
}
function viaMatch(flag: Boolean, @Forward fn: IntThunk): Int {
  return match (flag) {
    true => fn(),
    false => 0
  };
}
function direct(): Int {
  return call((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
}
function relayed(): Int {
  return forward((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
}
function main(): Int {
  @Provide const clock: Clock = new C();
  return direct() + relayed();
}
main();
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    for (name, expected_index) in [("call", 0), ("inner", 0), ("forward", 0), ("viaMatch", 1)] {
        assert!(
            requirement_names(&model, entry_symbol(&model, name)).is_empty(),
            "callback capabilities stay with the caller of `{name}`: {}",
            render(&model)
        );
        let ty = model
            .type_of_symbol(entry_symbol(&model, name))
            .expect("callable type");
        assert_eq!(
            model.callable_inject_param_indices(ty, None),
            vec![expected_index],
            "`{name}` must record the callback parameter index"
        );
    }
    for name in ["direct", "relayed"] {
        assert_eq!(
            requirement_names(&model, entry_symbol(&model, name)),
            vec!["Clock".to_string()],
            "`{name}` must acquire the callback's `Clock` requirement: {}",
            render(&model)
        );
    }
    assert!(
        requirement_names(&model, entry_symbol(&model, "main")).is_empty(),
        "the local provider satisfies the forwarded requirement: {}",
        render(&model)
    );
}

#[test]
fn explicit_inject_param_mixes_with_concrete_capability() {
    let model = model_of(
        r#"
import { Forward, Inject, Provide } from "std";
interface Clock { now(): Int; }
interface IntThunk { (): Int }
class C implements Clock { now(): Int { return 2; } }
@Inject(Clock)
function both(@Forward fn: IntThunk): Int {
  @Inject const clock: Clock;
  return fn() + clock.now();
}
function run(): Int {
  return both((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
}
function main(): Int {
  @Provide const clock: Clock = new C();
  return run();
}
main();
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    let both = entry_symbol(&model, "both");
    assert_eq!(
        requirement_names(&model, both),
        vec!["Clock".to_string()],
        "{}",
        render(&model)
    );
    assert_eq!(
        requirement_names(&model, entry_symbol(&model, "run")),
        vec!["Clock".to_string()],
        "{}",
        render(&model)
    );
    assert!(requirement_names(&model, entry_symbol(&model, "main")).is_empty());
    let ty = model.type_of_symbol(both).expect("callable type");
    assert_eq!(model.callable_inject_param_indices(ty, None), vec![0]);
}

#[test]
fn tsp_bodies_infer_inject_params_for_non_escaping_callbacks() {
    let model = model_of(
        r#"
import { Forward, Inject, Provide, Throws } from "std";
interface Clock { now(): Int; }
interface IntThunk { (): Int }
interface RetryThunk<T> { (): T }
class C implements Clock { now(): Int { return 2; } }
function withClock(fn: IntThunk): Int {
  return fn();
}
function forward(fn: IntThunk): Int {
  return withClock(fn);
}
class Runner {
  run(fn: IntThunk): Int { return fn(); }
}
function retry<T>(times: Int, @Forward fn: RetryThunk<T>): T {
  return fn();
}
function useAll(runner: Runner): Int {
  const a: Int = withClock((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
  const b: Int = forward((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
  const c: Int = runner.run((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
  const d: Int = retry(1, (): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
  return a + b + c + d;
}
function main(): Int {
  @Provide const clock: Clock = new C();
  return useAll(new Runner());
}
main();
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    for name in ["withClock", "forward"] {
        let symbol = entry_symbol(&model, name);
        let ty = model.type_of_symbol(symbol).expect("callable type");
        assert_eq!(
            model.callable_inject_param_indices(ty, None),
            vec![0],
            "`{name}` infers forwarding for capabilities from its body"
        );
        assert_eq!(
            model.callable_throws_param_indices(ty, None),
            vec![0],
            "`{name}` infers forwarding for errors from its body"
        );
        assert!(
            requirement_names(&model, symbol).is_empty(),
            "inferred forwarding keeps the capability on the caller: {}",
            render(&model)
        );
    }
    let runner = entry_symbol(&model, "Runner");
    let run_ty = model
        .registry()
        .class(runner)
        .and_then(|info| info.members.get("run"))
        .and_then(|member| member.overloads.first())
        .map(|signature| signature.ty)
        .expect("Runner.run signature");
    assert_eq!(model.callable_inject_param_indices(run_ty, None), vec![0]);
    assert_eq!(model.callable_throws_param_indices(run_ty, None), vec![0]);
    let retry_ty = model
        .type_of_symbol(entry_symbol(&model, "retry"))
        .expect("retry callable");
    assert_eq!(
        model.callable_inject_param_indices(retry_ty, None),
        vec![1],
        "`retry` infers `@Forward` for its second parameter"
    );
    assert_eq!(
        model.callable_throws_param_indices(retry_ty, None),
        vec![1],
        "inferred forwarding records the same index for throws"
    );
    assert_eq!(
        requirement_names(&model, entry_symbol(&model, "useAll")),
        vec!["Clock".to_string()],
        "{}",
        render(&model)
    );
    assert!(requirement_names(&model, entry_symbol(&model, "main")).is_empty());
}

#[test]
fn function_type_and_constructor_forward_callback_injects() {
    let model = model_of(
        r#"
import { Forward, Inject, Provide } from "std";
interface Clock { now(): Int; }
interface IntThunk { (): Int }
class C implements Clock { now(): Int { return 2; } }
interface Apply {
  (@Forward fn: IntThunk): Int
}
function apply(@Forward fn: IntThunk): Int { return fn(); }
class Runner {
  value: Int;
  constructor(@Forward fn: IntThunk) {
    this.value = fn();
  }
}
function viaType(): Int {
  const typed: Apply = apply;
  return typed((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
}
function viaConstructor(): Int {
  const runner = new Runner((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
  return runner.value;
}
function main(): Int {
  @Provide const clock: Clock = new C();
  return viaType() + viaConstructor();
}
main();
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    for name in ["viaType", "viaConstructor"] {
        assert_eq!(
            requirement_names(&model, entry_symbol(&model, name)),
            vec!["Clock".to_string()],
            "`{name}` must acquire the callback's `Clock` requirement: {}",
            render(&model)
        );
    }
    assert!(
        requirement_names(&model, entry_symbol(&model, "main")).is_empty(),
        "the provider satisfies both forwarded requirements: {}",
        render(&model)
    );
}

#[test]
fn escaping_callback_is_never_inferred_and_explicit_escapes_are_rejected() {
    let inferred = model_of(
        r#"
import { Forward, Inject } from "std";
interface IntThunk { (): Int }
class Box {
  slot: IntThunk = () => 1;
}
function escapeReturn(fn: IntThunk): IntThunk { return fn; }
function escapeClosure(fn: IntThunk): IntThunk { return () => fn(); }
function escapeField(box: Box, fn: IntThunk): void { box.slot = fn; }
function escapeIndex(arr: IntThunk[], fn: IntThunk): void { arr[0] = fn; }
function escapePush(arr: IntThunk[], fn: IntThunk): void { arr.push(fn); }
"#,
    );
    for name in [
        "escapeReturn",
        "escapeClosure",
        "escapeField",
        "escapeIndex",
        "escapePush",
    ] {
        let ty = inferred
            .type_of_symbol(entry_symbol(&inferred, name))
            .expect("callable type");
        assert!(
            inferred.callable_inject_param_indices(ty, None).is_empty(),
            "escaping parameters must not be inferred as `@Inject`: {name}"
        );
    }

    let cases = [
        r#"
import { Forward, Inject } from "std";
interface IntThunk { (): Int }
function leak(@Forward fn: IntThunk): IntThunk { return fn; }
"#,
        r#"
import { Forward, Inject } from "std";
interface IntThunk { (): Int }
function leak(@Forward fn: IntThunk): IntThunk { return () => fn(); }
"#,
        r#"
import { Forward, Inject } from "std";
interface IntThunk { (): Int }
class Box { slot: IntThunk = () => 1; }
function leak(box: Box, @Forward fn: IntThunk): void { box.slot = fn; }
"#,
        r#"
import { Forward, Inject } from "std";
interface IntThunk { (): Int }
function leak(arr: IntThunk[], @Forward fn: IntThunk): void { arr.push(fn); }
"#,
    ];
    for source in cases {
        let model = model_of(source);
        assert!(
            has_code(&model, "E4075"),
            "explicit `@Forward` escape must report E4075: {}",
            render(&model)
        );
    }

    let ok = model_of(
        r#"
import { Forward, Inject } from "std";
interface Clock { now(): Int; }
interface IntThunk { (): Int }
function inner(@Forward g: IntThunk): Int { return g(); }
function ok(@Forward fn: IntThunk): Int { return fn() + inner(fn); }
"#,
    );
    assert!(!ok.has_errors(), "{}", render(&ok));
}

#[test]
fn inject_parameter_reference_must_be_callable() {
    let model = model_of(
        r#"
import { Forward, Inject } from "std";
@Inject(x)
function bad(x: Int): Int { return x; }
"#,
    );
    let diagnostics = model.diagnostics();
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.code.as_deref() == Some("E4046")
                && diagnostic.message.contains("`@Forward`")
                && diagnostic.message.contains("`x`")
        }),
        "a parameter-name argument must point at `@Forward`: {}",
        render(&model)
    );
    assert!(
        !has_code(&model, "E4075"),
        "a non-callable argument is not a non-escaping callback: {}",
        render(&model)
    );
}

#[test]
fn map_and_set_for_each_forward_callback_injects_while_lazy_iterator_does_not() {
    let model = model_of(
        r#"
import { Forward, Inject } from "std";
import type { Map, Set } from "std/collections";
interface Logger { log(): Int; }
class L implements Logger { log(): Int { return 1; } }
function eachMap(map: Map<String, Int>): void {
  map.forEach((value: Int, key: String): void => {
    @Inject const logger: Logger;
    logger.log();
  });
}
function eachSet(set: Set<Int>): void {
  set.forEach((value: Int): void => {
    @Inject const logger: Logger;
    logger.log();
  });
}
function lazyMap(values: Int[]): Int {
  const mapped = values.values().map((value: Int): Int => {
    @Inject const logger: Logger;
    return value + logger.log();
  });
  return 0;
}
function lazyFilter(values: Int[]): Int {
  const filtered = values.values().filter((value: Int): Boolean => {
    @Inject const logger: Logger;
    return value > logger.log();
  });
  return 0;
}
"#,
    );
    for name in ["eachMap", "eachSet"] {
        assert_eq!(
            requirement_names(&model, entry_symbol(&model, name)),
            vec!["Logger".to_string()],
            "eager `{name}` must propagate the callback's `Logger` need: {}",
            render(&model)
        );
    }
    for name in ["lazyMap", "lazyFilter"] {
        assert!(
            requirement_names(&model, entry_symbol(&model, name)).is_empty(),
            "lazy `{name}` must not propagate callback capabilities: {}",
            render(&model)
        );
    }
}

#[test]
fn interface_head_and_call_signature_inject_annotations_merge() {
    let model = model_of(
        r#"
import { Forward, Inject, Provide } from "std";
interface Clock { now(): Int; }
interface Logger { log(): Int; }
class C implements Clock { now(): Int { return 2; } }
class L implements Logger { log(): Int { return 3; } }
@Inject(Clock)
interface Task {
  @Inject(Logger)
  (): Int
}
function drive(@Forward fn: Task): Int { return fn(); }
function work(): Int {
  @Inject const clock: Clock;
  @Inject const logger: Logger;
  return clock.now() + logger.log();
}
function main(): Int {
  @Provide const clock: Clock = new C();
  @Provide const logger: Logger = new L();
  return drive(() => work());
}
main();
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    for name in ["drive", "main"] {
        assert!(
            requirement_names(&model, entry_symbol(&model, name)).is_empty(),
            "`{name}` must see both the interface-head and call-signature capabilities as handled: {:?}",
            requirement_names(&model, entry_symbol(&model, name))
        );
    }
}

#[test]
fn forward_annotation_is_threaded_through_interface_methods_and_constructors() {
    let model = model_of(
        r#"
import { Forward, Inject, Provide } from "std";
interface Clock { now(): Int; }
interface IntThunk { (): Int }
class C implements Clock { now(): Int { return 7; } }
class Runner {
  value: Int = 0;
  constructor(@Forward init: IntThunk) {
    this.value = init();
  }
  run(@Forward fn: IntThunk): Int {
    return fn() + this.value;
  }
}
interface Service {
  handle(@Forward fn: IntThunk): Int
}
function viaInterface(service: Service): Int {
  return service.handle((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
}
function viaConstructorAndMethod(): Int {
  const runner = new Runner((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
  return runner.run((): Int => {
    @Inject const clock: Clock;
    return clock.now();
  });
}
function main(): Int {
  @Provide const clock: Clock = new C();
  const service = new ServiceImpl();
  return viaInterface(service) + viaConstructorAndMethod();
}
class ServiceImpl implements Service {
  handle(@Forward fn: IntThunk): Int { return fn(); }
}
main();
"#,
    );
    assert!(!model.has_errors(), "{}", render(&model));
    for name in ["viaInterface", "viaConstructorAndMethod"] {
        assert_eq!(
            requirement_names(&model, entry_symbol(&model, name)),
            vec!["Clock".to_string()],
            "`{name}` must acquire both callback requirements: {}",
            render(&model)
        );
    }
    assert!(
        requirement_names(&model, entry_symbol(&model, "main")).is_empty(),
        "the provider satisfies the forwarded requirements: {}",
        render(&model)
    );
}

#[test]
fn forward_annotation_rejects_arguments_non_callable_and_non_parameter_placement() {
    let cases = [
        (
            "E4045",
            "`@Forward` does not accept arguments",
            r#"
import { Forward } from "std";
interface IntThunk { (): Int }
function bad(@Forward(IntThunk) fn: IntThunk): Int { return fn(); }
"#,
        ),
        (
            "E4042",
            "`@Forward` is only valid on a callable parameter",
            r#"
import { Forward } from "std";
function bad(@Forward value: Int): Int { return value; }
"#,
        ),
        (
            "E4051",
            "`@Forward` is only valid on a callable parameter",
            r#"
import { Forward } from "std";
@Forward
function bad(): Int { return 0; }
"#,
        ),
        (
            "E4051",
            "`@Forward` is only valid on a callable parameter",
            r#"
import { Forward } from "std";
@Forward
class Bad {}
"#,
        ),
        (
            "E4051",
            "`@Forward` is only valid on a callable parameter",
            r#"
import { Forward } from "std";
@Forward
interface Bad { (): Int }
"#,
        ),
        (
            "E4051",
            "`@Forward` is only valid on a callable parameter",
            r#"
import { Forward } from "std";
@Forward const value: Int = 1;
"#,
        ),
    ];
    for (code, message, source) in cases {
        let model = model_of(source);
        assert!(
            model.diagnostics().iter().any(|diagnostic| {
                diagnostic.code.as_deref() == Some(code) && diagnostic.message.contains(message)
            }),
            "expected {code} containing `{message}`:\n{}",
            render(&model)
        );
    }
}
