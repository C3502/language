//! `Scoped Promise` escape, discard, and unawaited-binding checks (language
//! design §1.13.10): promises derived from `using` / `await using` resources
//! must be awaited before leaving their lexical block.

use tsp_diagnostics::render_all;
use tsp_sema::SemanticModel;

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

const PRELUDE: &str = r#"
import { Inject, Provide } from "std";
import { Promise, Timer } from "std/async";

interface Db {
  query(sql: String): Promise<String, never>;
  dispose(): Promise<void>;
}

class MockDb implements Db {
  query(sql: String): Promise<String, never> {
    return Promise.resolve(sql);
  }
  dispose(): Promise<void> {
    return Promise.resolve();
  }
}

@Inject(Db)
async function load(): Promise<String, never> {
  @Inject const db: Db;
  return await db.query("select");
}
"#;

#[test]
fn returning_a_scoped_promise_without_await_is_rejected() {
    let direct = model_of(&format!(
        r#"{PRELUDE}
async function leakDirect(): Promise<String, never> {{
  @Provide(Db) await using db: Db = new MockDb();
  return db.query("SELECT 1");
}}
leakDirect();
"#
    ));
    assert!(has_code(&direct, "E4073"), "{}", render(&direct));

    let capability = model_of(&format!(
        r#"{PRELUDE}
async function leakCapability(): Promise<String, never> {{
  @Provide(Db) await using db: Db = new MockDb();
  return load();
}}
leakCapability();
"#
    ));
    assert!(has_code(&capability, "E4073"), "{}", render(&capability));
}

#[test]
fn assigning_a_scoped_promise_to_an_outer_binding_is_rejected() {
    let model = model_of(&format!(
        r#"{PRELUDE}
async function leak(): Promise<void> {{
  let outer: Promise<String, never> = Promise.resolve("ok");
  {{
    @Provide(Db) await using db: Db = new MockDb();
    outer = db.query("SELECT 1");
  }}
  await outer;
}}
leak();
"#
    ));
    assert!(has_code(&model, "E4073"), "{}", render(&model));
}

#[test]
fn storing_a_scoped_promise_in_an_outer_member_or_index_is_rejected() {
    let member = model_of(&format!(
        r#"{PRELUDE}
interface Holder {{ pending: Promise<String, never>; }}
async function leak(holder: Holder): Promise<void> {{
  {{
    @Provide(Db) await using db: Db = new MockDb();
    holder.pending = db.query("SELECT 1");
  }}
}}
leak;
"#
    ));
    assert!(has_code(&member, "E4073"), "{}", render(&member));

    let index = model_of(&format!(
        r#"{PRELUDE}
async function leak(arr: Promise<String, never>[]): Promise<void> {{
  {{
    @Provide(Db) await using db: Db = new MockDb();
    arr[0] = db.query("SELECT 1");
  }}
}}
leak;
"#
    ));
    assert!(has_code(&index, "E4073"), "{}", render(&index));
}

#[test]
fn pushing_a_scoped_promise_into_an_outer_container_is_rejected() {
    let model = model_of(&format!(
        r#"{PRELUDE}
async function leak(outer: Promise<String, never>[]): Promise<void> {{
  {{
    @Provide(Db) await using db: Db = new MockDb();
    outer.push(db.query("SELECT 1"));
  }}
}}
leak;
"#
    ));
    assert!(has_code(&model, "E4073"), "{}", render(&model));
}

#[test]
fn discarded_scoped_promise_statements_are_rejected() {
    let direct = model_of(&format!(
        r#"{PRELUDE}
async function discardDirect(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  db.query("SELECT 1");
}}
discardDirect();
"#
    ));
    assert!(has_code(&direct, "E4073"), "{}", render(&direct));

    let capability = model_of(&format!(
        r#"{PRELUDE}
async function discardCapability(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  load();
}}
discardCapability();
"#
    ));
    assert!(has_code(&capability, "E4073"), "{}", render(&capability));
}

#[test]
fn unawaited_scoped_promise_bindings_are_rejected_at_block_exit() {
    let single = model_of(&format!(
        r#"{PRELUDE}
async function leak(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  const p = load();
}}
leak();
"#
    ));
    assert!(has_code(&single, "E4073"), "{}", render(&single));

    let direct = model_of(&format!(
        r#"{PRELUDE}
async function leak(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  const p = db.query("SELECT 1");
}}
leak();
"#
    ));
    assert!(has_code(&direct, "E4073"), "{}", render(&direct));

    let tasks = model_of(&format!(
        r#"{PRELUDE}
async function leak(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  const tasks = [load(), load()];
}}
leak();
"#
    ));
    assert!(has_code(&tasks, "E4073"), "{}", render(&tasks));
}

#[test]
fn awaiting_a_scoped_promise_consumes_the_taint() {
    let model = model_of(&format!(
        r#"{PRELUDE}
async function ok(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  const res = await db.query("SELECT 1");
  const results = await Promise.all([load(), load()]);
  const p = load();
  const r = await p;
  const tasks = [load(), load()];
  await Promise.all(tasks);
  const raced = await Promise.race([load(), load()]);
  const chained = await load().then<String, String>(value => value, reason => "failed");
  const recovered = await load().catch(reason => "recovered");
  const cleaned = await load().finally(() => {{}});
}}
ok();
"#
    ));
    assert!(!model.has_errors(), "{}", render(&model));
}

#[test]
fn returning_an_awaited_scoped_promise_is_allowed() {
    let model = model_of(&format!(
        r#"{PRELUDE}
async function okDirect(): Promise<String, never> {{
  @Provide(Db) await using db: Db = new MockDb();
  return await db.query("SELECT 1");
}}
async function okCapability(): Promise<String, never> {{
  @Provide(Db) await using db: Db = new MockDb();
  return await load();
}}
okDirect();
okCapability();
"#
    ));
    assert!(!model.has_errors(), "{}", render(&model));
}

#[test]
fn awaiting_a_scoped_promise_bound_after_the_fact_is_allowed() {
    let model = model_of(&format!(
        r#"{PRELUDE}
async function ok(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  const p = load();
  const r = await p;
  const tasks = [load(), load()];
  await Promise.all(tasks);
}}
ok();
"#
    ));
    assert!(!model.has_errors(), "{}", render(&model));
}

#[test]
fn independent_promises_may_escape_a_using_block() {
    let model = model_of(&format!(
        r#"{PRELUDE}
async function independent(): Promise<void> {{
  let p: Promise<void, never> = Promise.resolve();
  {{
    @Provide(Db) await using db: Db = new MockDb();
    p = Timer.sleep(10);
  }}
  await p;
}}
independent();
"#
    ));
    assert!(!model.has_errors(), "{}", render(&model));
}

#[test]
fn plain_using_bindings_also_scope_direct_promises() {
    let rejected = model_of(&format!(
        r#"{PRELUDE}
class SyncDb {{
  query(sql: String): Promise<String, never> {{
    return Promise.resolve(sql);
  }}
  dispose(): void {{}}
}}
async function leak(): Promise<void> {{
  using db = new SyncDb();
  db.query("SELECT 1");
}}
leak();
"#
    ));
    assert!(has_code(&rejected, "E4073"), "{}", render(&rejected));

    let accepted = model_of(&format!(
        r#"{PRELUDE}
class SyncDb {{
  query(sql: String): Promise<String, never> {{
    return Promise.resolve(sql);
  }}
  dispose(): void {{}}
}}
async function ok(): Promise<void> {{
  using db = new SyncDb();
  const result = await db.query("SELECT 1");
}}
ok();
"#
    ));
    assert!(!accepted.has_errors(), "{}", render(&accepted));
}

#[test]
fn closures_returning_scoped_promises_taint_their_call_results() {
    let discarded = model_of(&format!(
        r#"{PRELUDE}
async function leak(): Promise<void> {{
  @Provide await using db: Db = new MockDb();
  const query = () => db.query("SELECT 1");
  query();
}}
leak();
"#
    ));
    assert!(has_code(&discarded, "E4073"), "{}", render(&discarded));

    let unawaited = model_of(&format!(
        r#"{PRELUDE}
async function leak(): Promise<void> {{
  @Provide await using db: Db = new MockDb();
  const query = () => db.query("SELECT 1");
  const pending = query();
}}
leak();
"#
    ));
    assert!(has_code(&unawaited, "E4073"), "{}", render(&unawaited));

    let second_call = model_of(&format!(
        r#"{PRELUDE}
async function leak(): Promise<void> {{
  @Provide await using db: Db = new MockDb();
  const query = () => db.query("SELECT 1");
  const first = await query();
  query();
}}
leak();
"#
    ));
    assert!(has_code(&second_call, "E4073"), "{}", render(&second_call));

    let awaited = model_of(&format!(
        r#"{PRELUDE}
async function ok(): Promise<void> {{
  @Provide await using db: Db = new MockDb();
  const query = () => db.query("SELECT 1");
  const pending = query();
  const result = await pending;
}}
ok();
"#
    ));
    assert!(!awaited.has_errors(), "{}", render(&awaited));
}

#[test]
fn promise_combinator_results_can_be_returned_after_await() {
    let model = model_of(&format!(
        r#"{PRELUDE}
async function queryAll(): Promise<String[], never> {{
  @Provide await using db: Db = new MockDb();
  return await Promise.all([load(), load()]);
}}
queryAll();
"#
    ));
    assert!(!model.has_errors(), "{}", render(&model));
}

#[test]
fn overwriting_a_binding_keeps_the_earlier_promise_obligation() {
    let leaked = model_of(&format!(
        r#"{PRELUDE}
async function leak(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  let p = load();
  p = load();
  await p;
}}
leak();
"#
    ));
    assert!(has_code(&leaked, "E4073"), "{}", render(&leaked));

    let accepted = model_of(&format!(
        r#"{PRELUDE}
async function ok(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  let p = load();
  await p;
  p = load();
  await p;
}}
ok();
"#
    ));
    assert!(!accepted.has_errors(), "{}", render(&accepted));
}

#[test]
fn awaiting_a_conditional_promise_only_consumes_tokens_present_on_all_paths() {
    let leaked = model_of(&format!(
        r#"{PRELUDE}
async function leak(flag: Boolean): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  const p = load();
  await (flag ? p : undefined);
}}
leak;
"#
    ));
    assert!(has_code(&leaked, "E4073"), "{}", render(&leaked));

    let all_paths = model_of(&format!(
        r#"{PRELUDE}
async function ok(flag: Boolean): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  const p = load();
  if (flag) {{
    await p;
  }} else {{
    await p;
  }}
}}
ok;
"#
    ));
    assert!(!all_paths.has_errors(), "{}", render(&all_paths));
}

#[test]
fn awaiting_one_indexed_element_does_not_consume_the_whole_container() {
    let leaked = model_of(&format!(
        r#"{PRELUDE}
async function leak(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  const tasks = [load(), load()];
  await tasks[0];
}}
leak();
"#
    ));
    assert!(has_code(&leaked, "E4073"), "{}", render(&leaked));

    let accepted = model_of(&format!(
        r#"{PRELUDE}
async function ok(): Promise<void> {{
  @Provide(Db) await using db: Db = new MockDb();
  const tasks = [load(), load()];
  await tasks[0];
  await tasks[1];
}}
ok();
"#
    ));
    assert!(!accepted.has_errors(), "{}", render(&accepted));
}
