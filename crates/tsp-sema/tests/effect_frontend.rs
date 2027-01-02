//! Phase 3 frontend rules for `effect`, dual-parameter handlers, and
//! `TryExpression`.

use tsp_diagnostics::render_all;
use tsp_sema::{SemanticModel, SymbolId};

fn model(source: &str) -> SemanticModel {
    SemanticModel::analyze_file("/entry.tsp", source)
}
fn render(model: &SemanticModel) -> String {
    render_all(&model.diagnostics(), model.sources())
}
fn clean(source: &str) -> SemanticModel {
    let model = model(source);
    assert!(
        !model.has_errors(),
        "expected clean model:\n{}",
        render(&model)
    );
    model
}
fn has_code(model: &SemanticModel, code: &str) -> bool {
    model
        .diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.code.as_deref() == Some(code))
}
fn entry(model: &SemanticModel, name: &str) -> SymbolId {
    model
        .symbols()
        .iter_symbols()
        .find(|symbol| symbol.module == model.modules().entry && symbol.name == name)
        .unwrap_or_else(|| panic!("missing symbol `{name}`"))
        .id
}
fn requirement_names(model: &SemanticModel, name: &str) -> Vec<String> {
    let symbol = entry(model, name);
    let mut display: Vec<String> = model
        .effects()
        .requirements_of(symbol)
        .iter()
        .map(|key| {
            let ty = model.types().display(key.ty, model.symbols());
            key.operation
                .as_ref()
                .map_or(ty.clone(), |operation| format!("{ty}.{operation}"))
        })
        .collect();
    display.sort();
    display
}

const CONFIRM: &str = r#"
import { Inject } from "std";
effect AskConfirm { confirm(prompt: String): Boolean }
"#;

#[test]
fn effect_declarations_register_generics_and_inheritance() {
    let source = r#"
effect Base<T> { read(): T }
export effect State<T> extends Base<T> {
  get(): T
  put(value: T): void
}
const effect = 1;
function f(effect: Int, box: Box): Int { return effect + box.effect }
interface Box { readonly effect: Int }
"#;
    let model = clean(source);
    let state = entry(&model, "State");
    let effect = model.symbols().symbol(state);
    assert_eq!(effect.name, "State");
    assert!(model
        .effects()
        .requirements_of(entry(&model, "f"))
        .is_empty());
}

#[test]
fn effect_inheritance_and_implementation_are_strictly_separated() {
    let model = model(
        r#"
interface Ordinary { value(): Int }
effect E extends Ordinary { op(): void }
interface I extends E {}
class C implements E {}
"#,
    );
    assert!(has_code(&model, "E3009"), "{}", render(&model));
    assert!(has_code(&model, "E3004"), "{}", render(&model));
    assert!(has_code(&model, "E3003"), "{}", render(&model));
}

#[test]
fn effect_operations_allow_throws() {
    let clean = clean(
        r#"
import { Error, Throws } from "std";
effect E { @Throws(Error) op(): void }
"#,
    );
    let _ = clean;
}

#[test]
fn effect_operation_throws_flow_to_handle_calls() {
    let bad = model(
        r#"
import { Error, Inject, Throws } from "std";
class NetworkError extends Error {}
effect Http { @Throws(NetworkError) get(url: String): String }
@Throws(never)
function loadUser(): String {
  @Inject const h: Http
  return h.get("/user")
}
"#,
    );
    assert!(
        bad.has_errors(),
        "calling an effect operation must contribute its @Throws type to the caller's flow:\n{}",
        render(&bad)
    );

    clean(
        r#"
import { Error, Inject, Throws } from "std";
import { Promise } from "std/async";
class NetworkError extends Error {}
effect Http { @Throws(NetworkError) get(url: String): String }
@Throws(NetworkError)
function loadUser(): String {
  @Inject const h: Http
  return h.get("/user")
}
async function loadUserAsync(): Promise<String, NetworkError> {
  @Inject const h: Http
  return h.get("/user")
}
"#,
    );
}

#[test]
fn ctx_throw_requires_operation_throws() {
    let bad = model(
        r#"
import { Error, Inject } from "std";
effect E { op(): void }
function run(): void {
  @Inject const h: E
  try { h.op() } catch (E.op(), ctx) {
    ctx.throw(new Error("nope"))
  }
}
"#,
    );
    assert!(
        bad.has_errors(),
        "`ctx.throw` must be rejected when the operation does not declare @Throws:\n{}",
        render(&bad)
    );
}

#[test]
fn ctx_throw_can_be_caught_by_inner_try_around_the_operation() {
    clean(
        r#"
import { Error, Inject, Throws } from "std";
class NetworkError extends Error { constructor(m: String) { super(m) } }
effect Http {
  @Throws(NetworkError)
  get(url: String): String
}
function loadUser(): String {
  @Inject const h: Http
  return try {
    try {
      h.get("/user")
    } catch ((e: NetworkError)) {
      "cached"
    }
  } catch (Http.get(url), ctx) {
    ctx.throw(new NetworkError("offline"))
  }
}
"#,
    );
}

#[test]
fn ctx_throw_can_be_caught_by_sibling_catch_of_the_same_try() {
    clean(
        r#"
import { Error, Inject, Throws } from "std";
class NetworkError extends Error { constructor(m: String) { super(m) } }
effect Http {
  @Throws(NetworkError)
  get(url: String): String
}
function loadUser(): String {
  @Inject const h: Http
  return try {
    h.get("/user")
  } catch (Http.get(url), ctx) {
    ctx.throw(new NetworkError("offline"))
  } catch ((e: NetworkError)) {
    "unavailable"
  }
}
"#,
    );
}

#[test]
fn async_ctx_throw_requires_await_and_runs_in_async_context() {
    clean(
        r#"
import { Error, Inject, Throws } from "std";
import { Promise } from "std/async";
class NetworkError extends Error { constructor(m: String) { super(m) } }
effect Http {
  @Throws(NetworkError)
  get(url: String): String
}
async function wait(): Promise<void, never> { return; }
async function loadUser(): Promise<String, never> {
  @Inject const h: Http
  return try {
    await wait();
    h.get("/user")
  } catch (Http.get(url), ctx) {
    await ctx.throw(new NetworkError("offline"))
  }
}
"#,
    );
}

#[test]
fn class_cannot_implement_catch_context() {
    let bad = model(
        r#"
import { CatchContext } from "std";
class Bad implements CatchContext<Int, Int> {}
"#,
    );
    assert!(has_code(&bad, "E3088"), "{}", render(&bad));
}

#[test]
fn ctx_resume_and_throw_share_one_shot_budget() {
    let sequential = model(&format!(
        r#"{CONFIRM}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }} catch (AskConfirm.confirm(prompt), ctx) {{
    ctx.resume(true);
    ctx.throw(null)
  }}
}}
"#
    ));
    assert!(has_code(&sequential, "E3084"), "{}", render(&sequential));

    let branches = clean(&format!(
        r#"{CONFIRM}
function run(ok: Boolean): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }} catch (AskConfirm.confirm(prompt), ctx) {{
    if (ok) {{ ctx.resume(true) }} else {{ ctx.resume(false) }}
  }}
}}
"#
    ));
    let _ = branches;
}

#[test]
fn effect_capabilities_reject_provide_tags_and_class_fields() {
    let model = model(
        r#"
import { Inject, Provide } from "std";
effect E { op(): void }
@Provide const badProvide: E = null as E;
function f(): void {
  @Inject(E, "tag") const a: E
  @Inject("tag") const b: E
}
class C {
  @Inject readonly field: E
  constructor() {}
}
"#,
    );
    assert!(has_code(&model, "E4064"), "{}", render(&model));
    assert!(has_code(&model, "E4065"), "{}", render(&model));
    assert!(has_code(&model, "E4066"), "{}", render(&model));
}

#[test]
fn effect_handles_are_call_only() {
    let bad = model(&format!(
        r#"{CONFIRM}
function escaped(): AskConfirm {{
  @Inject const ui: AskConfirm
  return ui
}}
function stored(): void {{
  @Inject const ui: AskConfirm
  const copy = ui
}}
function passed(): void {{
  @Inject const ui: AskConfirm
  consume(ui)
}}
function consume(value: AskConfirm): void {{}}
class Box {{ value: unknown = null }}
function array(): void {{
  @Inject const ui: AskConfirm
  const values = [ui]
}}
function field(): void {{
  @Inject const ui: AskConfirm
  const box = Box()
  box.value = ui
}}
interface VoidThunk {{ (): void }}
function capture(): VoidThunk {{
  @Inject const ui: AskConfirm
  return () => {{ ui.confirm("captured") }}
}}
"#
    ));
    assert!(has_code(&bad, "E3086"), "{}", render(&bad));

    let good = clean(&format!(
        r#"{CONFIRM}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("ok") }} catch (AskConfirm.confirm(prompt), ctx) {{
    ctx.resume(true)
  }}
}}
"#
    ));
    assert!(requirement_names(&good, "run").is_empty());
}

#[test]
fn effect_catch_checks_target_operation_and_argument_patterns() {
    let bad = model(&format!(
        r#"{CONFIRM}
interface NotEffect {{ op(value: String): Boolean }}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }} catch (NotEffect.op(value), ctx) {{ ctx.resume(true) }}
}}
function unknown(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }} catch (AskConfirm.missing(value), ctx) {{ ctx.resume(true) }}
}}
"#
    ));
    assert!(has_code(&bad, "E3080"), "{}", render(&bad));
    assert!(has_code(&bad, "E3081"), "{}", render(&bad));
}

#[test]
fn explicit_and_inferred_generic_effect_handlers_type_resume_arguments() {
    let explicit = clean(
        r#"
import { Inject } from "std";
effect State<T> { get(): T; put(value: T): void }
function run(): Int {
  @Inject const state: State<Int>
  return try { state.get() } catch (State<Int>.get(), ctx) { ctx.resume(0) }
}
"#,
    );
    assert!(requirement_names(&explicit, "run").is_empty());

    let inferred = clean(
        r#"
import { Inject } from "std";
effect State<T> { get(): T; put(value: T): void }
function run(): Int {
  @Inject const state: State<Int>
  return try { state.get() } catch (State.get(), ctx) { ctx.resume(0) }
}
"#,
    );
    assert!(requirement_names(&inferred, "run").is_empty());

    let bad = model(
        r#"
import { Inject } from "std";
effect State<T> { get(): T; put(value: T): void }
function run(): Int {
  @Inject const state: State<Int>
  return try { state.get() } catch (State<Int>.get(), ctx) { ctx.resume("wrong") }
}
"#,
    );
    assert!(
        bad.has_errors(),
        "ctx value must have the operation return type"
    );

    let ambiguous = model(
        r#"
import { Inject } from "std";
effect State<T> { get(): T }
function run(): Int {
  @Inject const a: State<Int>
  @Inject const b: State<String>
  return try { unknownStateCall() } catch (State.get(), ctx) { ctx.resume(0) }
}
function unknownStateCall(): Int { return 0 }
"#,
    );
    assert!(has_code(&ambiguous, "E3082"), "{}", render(&ambiguous));
}

#[test]
fn try_expression_has_the_union_of_tail_values_and_statement_is_void() {
    let _clean = clean(
        r#"
function choose(flag: Boolean): Int | String {
  return try {
    if (flag) { "value" } else { 1 }
  } catch {
    "fallback"
  }
}
"#,
    );
    let _finally_does_not_contribute = clean(
        r#"
function choose(flag: Boolean): Int {
  return try {
    if (flag) { 1 } else { 2 }
  } catch {
    3
  } finally {
    "ignored"
  }
}
function exits_from_try(): Int {
  return try { return 1 } catch { 2 }
}
"#,
    );
    let bad = model(
        r#"
function wrong(flag: Boolean): Int {
  return try { "no" } catch { 2 }
}
"#,
    );
    assert!(
        bad.has_errors(),
        "TryExpression result widens and must be assignable"
    );

    let bad_return = model(
        r#"
function wrong(): Int {
  try {
    return "not an Int"
  } catch {
    return true
  }
  return 0
}
"#,
    );
    assert!(
        has_code(&bad_return, "E3055"),
        "returns inside both arms must check against the enclosing function:\n{}",
        render(&bad_return)
    );
}

#[test]
fn resume_is_one_shot_along_each_execution_path() {
    let sequential = model(&format!(
        r#"{CONFIRM}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }} catch (AskConfirm.confirm(prompt), ctx) {{
    ctx.resume(true);
    ctx.resume(false)
  }}
}}
"#
    ));
    assert!(has_code(&sequential, "E3084"), "{}", render(&sequential));

    let looped = model(&format!(
        r#"{CONFIRM}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }} catch (AskConfirm.confirm(prompt), ctx) {{
    while (true) {{ ctx.resume(true) }}
  }}
}}
"#
    ));
    assert!(has_code(&looped, "E3084"), "{}", render(&looped));

    let conditional_then_second = model(&format!(
        r#"{CONFIRM}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }} catch (AskConfirm.confirm(prompt), ctx) {{
    if (prompt == "again") {{ ctx.resume(true) }}
    ctx.resume(false)
  }}
}}
"#
    ));
    assert!(
        has_code(&conditional_then_second, "E3084"),
        "{}",
        render(&conditional_then_second)
    );

    for body in [
        "if (prompt == \"ok\") { ctx.resume(true) } else { ctx.resume(false) }",
        "match (prompt == \"ok\") { true => { ctx.resume(true) }, false => { ctx.resume(false) } }",
    ] {
        let source = format!(
            r#"{CONFIRM}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }} catch (AskConfirm.confirm(prompt), ctx) {{
    {body}
  }}
}}
"#
        );
        clean(&source);
    }
}

#[test]
fn resume_cannot_escape_or_be_captured() {
    for body in [
        "return ctx",
        "const saved = ctx",
        "return () => ctx.resume(true)",
        "consume(ctx)",
        "const values = [ctx]",
        "saved = ctx",
        "const box = Box(); box.value = ctx",
        "const values = [null]; values[0] = ctx",
        "const f = ctx.resume",
        "const f = ctx.throw",
        "return ctx.resume",
        "consume(ctx.resume)",
        "return () => ctx.throw(null)",
    ] {
        let source = format!(
            r#"{CONFIRM}
interface BoolTransform {{ (value: Boolean): Boolean }}
function consume(value: BoolTransform): void {{}}
class Box {{ value: unknown = null }}
function run(): Boolean {{
  let saved: unknown = null;
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }} catch (AskConfirm.confirm(prompt), ctx) {{
    {body}
  }}
}}
"#
        );
        let model = model(&source);
        assert!(
            has_code(&model, "E3085"),
            "expected ctx escape in `{body}`:\n{}",
            render(&model)
        );
    }
}

#[test]
fn effect_propagation_is_operation_granular_and_guards_do_not_eliminate() {
    let guarded = model(&format!(
        r#"{CONFIRM}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }} catch (AskConfirm.confirm(prompt), ctx) if (prompt == "ok") {{
    ctx.resume(true)
  }}
}}
"#
    ));
    assert_eq!(
        requirement_names(&guarded, "run"),
        vec!["AskConfirm.confirm"]
    );

    let fallback = clean(&format!(
        r#"{CONFIRM}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("x") }}
    catch (AskConfirm.confirm(prompt), ctx) if (prompt == "ok") {{ ctx.resume(true) }}
    catch (AskConfirm.confirm(prompt), ctx) {{ ctx.resume(false) }}
}}
"#
    ));
    assert!(requirement_names(&fallback, "run").is_empty());

    let multi = clean(
        r#"
import { Inject } from "std";
effect State<T> { get(): T; put(value: T): void }
function run(): Int {
  @Inject const state: State<Int>
  state.put(1)
  return try { state.get() } catch (State<Int>.get(), ctx) { ctx.resume(0) }
}
"#,
    );
    assert_eq!(
        requirement_names(&multi, "run"),
        vec!["State<Int>.put"],
        "catching one operation must leave another operation of the same effect required"
    );
}

#[test]
fn async_resume_requires_async_context_and_returns_a_promise() {
    clean(
        r#"
import { Inject } from "std";
import { Promise } from "std/async";
effect AskConfirm { confirm(prompt: String): Boolean }
async function wait(): Promise<void, never> { return; }
async function run(): Promise<Boolean, never> {
  @Inject const ui: AskConfirm
  return try {
    await wait();
    ui.confirm("x")
  } catch (AskConfirm.confirm(prompt), ctx) {
    return await ctx.resume(true)
  }
}
"#,
    );
    let bad = model(
        r#"
import { Inject } from "std";
import { Promise } from "std/async";
effect AskConfirm { confirm(prompt: String): Boolean }
async function wait(): Promise<void, never> { return; }
function run(): Boolean {
  @Inject const ui: AskConfirm
  return try { await wait(); ui.confirm("x") } catch (AskConfirm.confirm(prompt), ctx) {
    ctx.resume(true)
  }
}
"#,
    );
    assert!(has_code(&bad, "E3075"), "{}", render(&bad));

    let missing_await = model(
        r#"
import { Inject } from "std";
import { Promise } from "std/async";
effect AskConfirm { confirm(prompt: String): Boolean }
async function wait(): Promise<void, never> { return; }
async function run(): Promise<Boolean, never> {
  @Inject const ui: AskConfirm
  return try {
    await wait();
    ui.confirm("x")
  } catch (AskConfirm.confirm(prompt), ctx) {
    ctx.resume(true)
  }
}
"#,
    );
    assert!(
        missing_await.has_errors(),
        "an async effect handler must explicitly await `ctx.resume(...)`:\n{}",
        render(&missing_await)
    );
}

#[test]
fn declarations_expose_effect_capabilities_and_handlers_scope_correctly() {
    let model = clean(&format!(
        r#"{CONFIRM}
function outer(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{
    inner()
  }} catch (AskConfirm.confirm(prompt), ctx) {{
    ctx.resume(true)
  }}
}}
function inner(): Boolean {{
  @Inject const ui: AskConfirm
  return ui.confirm("nested")
}}
"#
    ));
    assert!(requirement_names(&model, "outer").is_empty());
    assert_eq!(
        requirement_names(&model, "inner"),
        vec!["AskConfirm.confirm"]
    );
}

#[test]
fn handler_body_effects_propagate_to_the_enclosing_scope() {
    let model = clean(&format!(
        r#"{CONFIRM}
effect Audit {{ write(value: String): void }}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  @Inject const audit: Audit
  return try {{ ui.confirm("x") }} catch (AskConfirm.confirm(prompt), ctx) {{
    audit.write(prompt);
    ctx.resume(true)
  }}
}}
"#
    ));
    assert_eq!(requirement_names(&model, "run"), vec!["Audit.write"]);

    let same_effect = clean(&format!(
        r#"{CONFIRM}
function run(): Boolean {{
  @Inject const ui: AskConfirm
  return try {{ ui.confirm("first") }} catch (AskConfirm.confirm(prompt), ctx) {{
    if (prompt == "again") {{
      ui.confirm("from the handler")
    }} else {{
      ctx.resume(true)
    }}
  }}
}}
"#
    ));
    assert_eq!(
        requirement_names(&same_effect, "run"),
        vec!["AskConfirm.confirm"],
        "an operation performed by the handler must propagate outward, not back into its own try"
    );
}

#[test]
fn inherited_effect_operations_substitute_generics_and_cover_declaration_contracts() {
    let valid = clean(
        r#"
import { Inject } from "std";
interface Boxed<T> { readonly value: T }
effect Base<T> { read(): T }
effect State<T> extends Base<Boxed<T>> { get(): T }

function handled(fallback: Boxed<Int>): Boxed<Int> {
  @Inject const state: State<Int>
  return try { state.read() } catch (State<Int>.read(), ctx) {
    ctx.resume(fallback)
  }
}

@Inject(State<Int>)
function contracted(): Boxed<Int> {
  @Inject const state: State<Int>
  return state.read()
}
"#,
    );
    assert!(requirement_names(&valid, "handled").is_empty());
    assert!(
        requirement_names(&valid, "contracted").contains(&"State<Int>.read".to_string()),
        "`@Inject(Eff)` must cover operations inherited from a parent effect"
    );

    let wrong = model(
        r#"
import { Inject } from "std";
interface Boxed<T> { readonly value: T }
effect Base<T> { read(): T }
effect State<T> extends Base<Boxed<T>> { get(): T }
function run(fallback: Boxed<Int>): Boxed<Int> {
  @Inject const state: State<Int>
  return try { state.read() } catch (State<Int>.read(), ctx) {
    ctx.resume(0)
  }
}
"#,
    );
    assert!(
        wrong.has_errors(),
        "an inherited operation's return type must be substituted through the `extends` arguments:\n{}",
        render(&wrong)
    );
}

#[test]
fn effectful_generators_are_scoped_to_the_handling_try() {
    let allowed = clean(&format!(
        r#"{CONFIRM}
import {{ Generator }} from "std/collections";
function* confirmations(): Generator<Boolean, void> {{
  @Inject const ui: AskConfirm
  yield ui.confirm("generator")
}}
function run(): void {{
  try {{
    const values = confirmations()
    for (const value of values) {{ consume(value) }}
  }} catch (AskConfirm.confirm(prompt), ctx) {{
    ctx.resume(true)
  }}
}}
function consume(value: Boolean): void {{}}
"#
    ));
    assert!(requirement_names(&allowed, "run").is_empty());
    assert_eq!(
        requirement_names(&allowed, "confirmations"),
        vec!["AskConfirm.confirm"]
    );

    for body in [
        "return confirmations()",
        "const values = confirmations(); return values",
        "consumeGenerator(confirmations())",
    ] {
        let bad = model(&format!(
            r#"{CONFIRM}
import {{ Generator }} from "std/collections";
function* confirmations(): Generator<Boolean, void> {{
  @Inject const ui: AskConfirm
  yield ui.confirm("generator")
}}
function consumeGenerator(values: Generator<Boolean, void>): void {{}}
function run(): Generator<Boolean, void> {{
  return try {{
    {body}
  }} catch (AskConfirm.confirm(prompt), ctx) {{
    ctx.resume(true)
  }}
}}
"#
        ));
        assert!(
            has_code(&bad, "E3087"),
            "expected scoped generator escape for `{body}`:\n{}",
            render(&bad)
        );
    }
}

#[test]
fn effects_cross_module_imports_and_exports() {
    use tsp_sema::MemoryFs;

    let fs = MemoryFs::new()
        .with(
            "/project/effects.tsp",
            r#"
export effect AskConfirm {
  confirm(prompt: String): Boolean
}
effect Private {
  ping(): void
}
"#,
        )
        .with(
            "/project/main.tsp",
            r#"
import { Inject } from "std";
import { AskConfirm } from "./effects";

function run(): Boolean {
  @Inject const ui: AskConfirm
  return ui.confirm("cross-module")
}

function handled(): Boolean {
  @Inject const ui: AskConfirm
  return try {
    ui.confirm("handled")
  } catch (AskConfirm.confirm(prompt), ctx) {
    ctx.resume(true)
  }
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert!(!model.has_errors(), "{}", render(&model));
    assert_eq!(requirement_names(&model, "run"), vec!["AskConfirm.confirm"]);
    assert!(requirement_names(&model, "handled").is_empty());

    // A non-exported effect stays private to its declaring module.
    let fs = MemoryFs::new()
        .with("/project/effects.tsp", "effect Private { ping(): void }")
        .with(
            "/project/main.tsp",
            r#"
import { Private } from "./effects";
function run(): void {
  @Inject const p: Private
  p.ping()
}
"#,
        );
    let model = SemanticModel::analyze_project("/project/main.tsp", &fs);
    assert!(model.has_errors(), "expected a missing-export error");
}

#[test]
fn async_effectful_generators_are_scoped_to_the_handling_try() {
    let allowed = clean(&format!(
        r#"{CONFIRM}
import {{ Promise }} from "std/async";
async function* confirmationsAsync() {{
  @Inject const ui: AskConfirm
  yield ui.confirm("generator")
}}
async function run(): Promise<void, never> {{
  try {{
    const values = confirmationsAsync()
    for await (const value of values) {{ consume(value) }}
  }} catch (AskConfirm.confirm(prompt), ctx) {{
    await ctx.resume(true)
  }}
}}
function consume(value: Boolean): void {{}}
"#
    ));
    assert!(requirement_names(&allowed, "run").is_empty());

    let escaped = model(&format!(
        r#"{CONFIRM}
async function* confirmationsAsync() {{
  @Inject const ui: AskConfirm
  yield ui.confirm("generator")
}}
async function run(): Boolean {{
  const values = try {{
    confirmationsAsync()
  }} catch (AskConfirm.confirm(prompt), ctx) {{
    await ctx.resume(true)
  }};
  return true
}}
"#
    ));
    assert!(has_code(&escaped, "E3087"), "{}", render(&escaped));
}

#[test]
fn handler_reuse_subtracts_declared_effect_from_callback_requirements() {
    let model = clean(
        r#"
import { Inject } from "std";
effect AskConfirm { confirm(prompt: String): Boolean }
effect State<T> { get(): T; put(value: T): void }
@Inject(AskConfirm)
interface ConfirmThunk<T> { (): T }
function withAutoConfirm<T>(fn: ConfirmThunk<T>): T {
  return try {
    fn()
  } catch (AskConfirm.confirm(_), ctx) {
    ctx.resume(true)
  }
}
function run(): String {
  @Inject const ui: AskConfirm
  @Inject const state: State<Int>
  ui.confirm("ok?")
  return `${state.get()}`
}
function caught(): String {
  const out = try {
    withAutoConfirm(() => run())
  } catch (State<Int>.get(), ctx) {
    ctx.resume(42)
  }
  return out
}
function uncaught(): String {
  return withAutoConfirm(() => run())
}
"#,
    );
    assert!(
        requirement_names(&model, "withAutoConfirm").is_empty(),
        "{:?}",
        requirement_names(&model, "withAutoConfirm")
    );
    assert!(
        requirement_names(&model, "caught").is_empty(),
        "`AskConfirm` is subtracted by the parameter contract and `State.get` is caught: {:?}",
        requirement_names(&model, "caught")
    );
    assert_eq!(
        requirement_names(&model, "uncaught"),
        vec!["State<Int>.get".to_string()],
        "only the unhandled remainder escapes to the caller"
    );
}

#[test]
fn handler_reuse_subtracts_declared_capability_from_callback_requirements() {
    let model = clean(
        r#"
import { Inject, Provide } from "std";
interface Clock { now(): Int; }
interface Logger { log(): String; }
class C implements Clock { now(): Int { return 2; } }
@Inject(Clock)
interface ClockThunk<T> { (): T }
function withClock<T>(fn: ClockThunk<T>): T {
  @Provide const clock: Clock = new C();
  return fn();
}
function work(): String {
  @Inject const clock: Clock
  @Inject const logger: Logger
  return `${clock.now()}${logger.log()}`
}
function outer(): String {
  return withClock(() => work())
}
"#,
    );
    assert_eq!(
        requirement_names(&model, "outer"),
        vec!["Logger".to_string()],
        "Clock is satisfied by the handler, only Logger remains"
    );
}

#[test]
fn handler_reuse_subtracts_auto_inferred_inject_param_contract() {
    let model = clean(
        r#"
import { Inject, Provide } from "std";
interface Clock { now(): Int; }
interface Logger { log(): String; }
class C implements Clock { now(): Int { return 2; } }
@Inject(Clock)
interface ClockThunk<T> { (): T }
function withClock<T>(fn: ClockThunk<T>): T {
  @Provide const clock: Clock = new C();
  return fn();
}
function work(): String {
  @Inject const clock: Clock
  @Inject const logger: Logger
  return `${clock.now()}${logger.log()}`
}
function outer(): String {
  return withClock(() => work())
}
"#,
    );
    // `withClock` never mentions `@Inject(fn)`; the fixed-point inference in
    // `check/param_effects.rs` adds the callback parameter index, and the
    // effects pass must observe the same contract for subtraction.
    assert_eq!(
        requirement_names(&model, "outer"),
        vec!["Logger".to_string()],
        "Clock is satisfied by the auto-inferred handler parameter"
    );
}

#[test]
fn handler_reuse_effect_subtraction_respects_generic_ancestry() {
    // `Base<Int>` is a parent of `Sub`, but `Base<String>` is a different
    // instantiation and must not cover `Sub`'s inherited `Base<Int>.read`.
    let model = model(
        r#"
import { Inject } from "std";
interface Boxed<T> { readonly value: T }
effect Base<T> { read(): T }
effect Sub extends Base<Int> { only(): Int }
@Inject(Base<String>)
interface WrongThunk { (): Int }
@Inject(Base<Int>)
interface RightThunk { (): Int }
function withWrong(fn: WrongThunk): Int {
  return fn()
}
function withRight(fn: RightThunk): Int {
  return fn()
}
function work(): Int {
  @Inject const sub: Sub
  return sub.read()
}
function wrong(): Int {
  return withWrong(() => work())
}
function right(): Int {
  return withRight(() => work())
}
"#,
    );
    assert!(
        requirement_names(&model, "right").is_empty(),
        "`Base<Int>` in the parameter contract covers the inherited `read` operation: {:?}",
        requirement_names(&model, "right")
    );
    assert!(
        requirement_names(&model, "wrong").contains(&"Sub.read".to_string()),
        "`Base<String>` must not cover the inherited `Base<Int>.read` operation"
    );
}

#[test]
fn handler_subtraction_does_not_leak_into_nested_closures() {
    let model = clean(&format!(
        r#"{CONFIRM}
function needs(): Boolean {{
  @Inject const ui: AskConfirm
  return ui.confirm("x")
}}
interface BoolThunk {{ (): Boolean }}
@Inject(AskConfirm)
interface ConfirmThunk<T> {{ (): T }}
function escaping(): BoolThunk {{
  const f = try {{
    () => needs()
  }} catch (AskConfirm.confirm(prompt), ctx) {{
    ctx.resume(true)
  }}
  return f
}}
function withAuto<T>(fn: ConfirmThunk<T>): T {{
  return fn()
}}
function inlineHandled(): Boolean {{
  return try {{
    withAuto(() => needs())
  }} catch (AskConfirm.confirm(prompt), ctx) {{
    ctx.resume(true)
  }}
}}
"#
    ));
    // The closure created inside the handled `try` still carries its own
    // requirement in the closure requirement set that is consulted when the
    // closure is called after it has escaped the `try`.
    let carries_requirement = model.effects().closure_requirements.values().any(|keys| {
        keys.iter()
            .any(|key| key.operation.as_deref() == Some("confirm"))
    });
    assert!(
        carries_requirement,
        "a closure created inside a handled `try` must keep `AskConfirm.confirm`: {:?}",
        model.effects().closure_requirements
    );
    // The enclosing function does not itself require the handled effect.
    assert!(
        requirement_names(&model, "escaping").is_empty(),
        "{:?}",
        requirement_names(&model, "escaping")
    );
    // A closure passed to an `@Forward` callback inside the `try` is
    // still handled at that dynamic call site.
    assert!(
        requirement_names(&model, "inlineHandled").is_empty(),
        "an immediately-invoked closure inside the `try` is still handled: {:?}",
        requirement_names(&model, "inlineHandled")
    );
}

#[test]
fn try_expression_catch_fallthrough_contributes_void_while_diverging_branches_do_not() {
    let fallthrough = model(
        r#"
import { Inject } from "std";
effect AskConfirm { confirm(prompt: String): Boolean }
function ask(): Int {
  @Inject const ui: AskConfirm
  return ui.confirm("go") ? 1 : 0
}
function run(): Int {
  const value: Int = try {
    ask()
  } catch (AskConfirm.confirm(_), ctx) {
    const _ = ctx.resume(true)
  }
  return value
}
"#,
    );
    assert!(
        has_code(&fallthrough, "E3055"),
        "a catch branch ending with a statement falls through with `void` and must not silently satisfy `Int`: {}",
        render(&fallthrough)
    );

    let _diverging = clean(
        r#"
import { Error, Inject } from "std";
effect AskConfirm { confirm(prompt: String): Boolean }
class Boom extends Error {
  constructor() { super("boom") }
}
function ask(): Int {
  @Inject const ui: AskConfirm
  return ui.confirm("go") ? 1 : 0
}
function withReturn(): Int {
  const value: Int = try {
    ask()
  } catch (AskConfirm.confirm(_), _ctx) {
    return 0
  }
  return value
}
function withThrow(): Int {
  const value: Int = try {
    throw new Boom()
  } catch (e) {
    return 1
  }
  return value
}
"#,
    );
}

#[test]
fn try_expression_effect_handler_resume_observes_widened_result_union() {
    let source = r#"
import { Inject } from "std";
effect AskConfirm { confirm(prompt: String): Boolean }
function ask(): Int {
  @Inject const ui: AskConfirm
  return ui.confirm("go") ? 1 : 0
}
function widensToString(): Int | String {
  return try {
    ask()
  } catch (AskConfirm.confirm(_), ctx) {
    const widened = ctx.resume(true)
    const _ = widened
    const out: String = "handled"
    out
  }
}
function widensToVoid(): Int | void {
  return try {
    ask()
  } catch (AskConfirm.confirm(_), ctx) {
    const fallthrough = ctx.resume(true)
  }
}
"#;
    let model = clean(source);
    let source_id = model
        .modules()
        .iter()
        .find(|module| module.id == model.modules().entry)
        .expect("entry module is loaded")
        .source_id;

    // `ctx.resume(...)` inside a handler sees the final union of the try body
    // (`Int`) and the handler tail (`String`), not only the body type.
    let widened_at = (source
        .find("const widened = ctx.resume(true)\n    const _ = widened\n    const out")
        .unwrap()
        + "const ".len()) as u32;
    let widened_ty = model
        .type_at(source_id, widened_at)
        .expect("widened binding type");
    assert_eq!(model.display_type(widened_ty), "Int | String");

    let ctx_at = (source
        .find(
            "AskConfirm.confirm(_), ctx) {
    const widened",
        )
        .unwrap()
        + "AskConfirm.confirm(_), ".len()) as u32;
    let ctx_symbol = model.symbol_at(source_id, ctx_at).expect("ctx symbol");
    let ctx_ty = model.type_of_symbol(ctx_symbol).expect("ctx binding type");
    assert_eq!(
        model.display_type(ctx_ty),
        "CatchContext<Boolean, Int | String, never, never>"
    );

    // A handler that falls through contributes `void`, so `ctx.resume(...)`
    // observes the same widened union (`void | Int` in arena order).
    let fallthrough_at =
        (source.find("const fallthrough = ctx.resume(true)").unwrap() + "const ".len()) as u32;
    let fallthrough_ty = model
        .type_at(source_id, fallthrough_at)
        .expect("fallthrough binding type");
    assert_eq!(model.display_type(fallthrough_ty), "void | Int");
}
