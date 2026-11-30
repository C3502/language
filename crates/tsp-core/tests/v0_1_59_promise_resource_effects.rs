use tsp::{check, CheckPhase};

fn expect(body: &str, codes: &[&str]) {
    let source = format!(
        r#"
import {{ Error, SuppressedError, type Disposable, type Nullable, type Union }} from "std"
import {{ Promise }} from "std/async"
class ReadError extends Error {{}}
class CloseError extends Error {{}}
declare function request(): Promise<Number, ReadError>
declare function nested(): Promise<Promise<Number, ReadError>, CloseError>
{body}
"#
    );
    let diagnostics = check(&source).diagnostics;
    let actual: Vec<_> = diagnostics
        .iter()
        .map(|entry| (entry.phase, entry.code()))
        .collect();
    let expected: Vec<_> = codes
        .iter()
        .map(|code| (CheckPhase::Resolve, *code))
        .collect();
    assert_eq!(actual, expected, "{source}\n{diagnostics:#?}");
}

#[test]
fn async_return_annotations_require_a_promise() {
    for body in [
        "async function wrong(): Number { return 1 }",
        "class Service { async wrong(): Number { return 1 } }",
        "const wrong = async (): Number => 1",
        "declare async function wrong(): Number",
    ] {
        expect(body, &["async-return-type"]);
    }
    expect(
        "const wrong: () => Number = async () => 1",
        &["initializer-type-mismatch"],
    );
    expect(
        "type Task<T> = Promise<T>\nasync function good(): Task<Number> { return 1 }\nconst callback: () => Task<Number> = async () => 1",
        &[],
    );
}

#[test]
fn only_reachable_awaits_contribute_rejections() {
    expect(
        r#"
async function done(): Promise<Number> { return 1; await request() }
async function skipped(): Promise<Number> {
  if (false) { await request() }
  while (false) { await request() }
  false && (await request() === 0)
  return true ? 1 : await request()
}
const inferred = async (flag: Boolean) => {
  if (flag) { return 1 } else { return 2 }
  await request()
}
const ok: Promise<Number> = inferred(true)
"#,
        &[],
    );
    expect(
        "async function live(flag: Boolean): Promise<Number> { if (flag) { return 1 }; return await request() }",
        &["promise-error-mismatch"],
    );
    expect(
        "async function done(): Promise<void> { try { return; await request() } catch {} }",
        &["catch-without-rejection"],
    );
    expect(
        "async function done(): Promise<void> { return; async function inner(): Promise<void> { await request() } }",
        &["promise-error-mismatch"],
    );
}

#[test]
fn catching_one_release_does_not_catch_two_failures() {
    let run = |registrations: &str, catches: &str, error: &str| {
        format!(
        "type R = Disposable<Promise<void, CloseError>>\nasync function run(a: R, b: R): Promise<void, {error}> {{ try {{ {registrations} }} {catches} }}"
    )
    };
    let both = "await using first = a; await using second = b";
    let single = "catch (err: CloseError) {}";
    let aggregate = "catch (err: SuppressedError<Error, Error>) {}";
    expect(&run(both, single, "never"), &["promise-error-mismatch"]);
    expect(&run(both, single, "SuppressedError<Error, Error>"), &[]);
    expect(&run(both, aggregate, "never"), &["promise-error-mismatch"]);
    expect(&run(both, &format!("{aggregate} {single}"), "never"), &[]);
    expect(&run(both, "catch {}", "never"), &[]);
    expect(
        &run(
            "await using first = a; return; await using second = b",
            single,
            "never",
        ),
        &[],
    );
    expect(
        r#"
type R = Disposable<Promise<void, CloseError>>
async function recover(a: R, b: R) {
  try { await using first = a; await using second = b }
  catch (err: CloseError) {}
  catch (err: SuppressedError<Error, Error>) { return request() }
  return 0
}
declare const resource: R
const ok: Promise<Number, ReadError> = recover(resource, resource)
const wrong: Promise<Number> = recover(resource, resource)
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn nested_synchronous_callables_own_their_returns() {
    expect(
        r#"
async function outer(): Promise<void> {
  function inner(): Promise<Number, ReadError> { return request() }
  const closure = () => { return request() }
  inner()
}
"#,
        &[],
    );
    expect(
        "async function outer(): Promise<void> { await request() }",
        &["promise-error-mismatch"],
    );
}

#[test]
fn async_arrow_tails_propagate_only_returned_promises() {
    for body in [
        "Promise.reject(new ReadError())",
        "{ Promise.reject(new ReadError()) }",
    ] {
        expect(
            &format!("const f = async (): Promise<void> => {body}"),
            &["promise-error-mismatch"],
        );
    }
    expect(
        "const f = async (): Promise<void> => { Promise.reject(new ReadError()); }",
        &[],
    );
}

#[test]
fn nested_promise_adoption_preserves_both_errors() {
    expect(
        r#"
const resolved: Promise<Number, Error> = Promise.resolve(nested())
const mapped: Promise<Number, Error> = request().then(() => nested())
const combined: Promise<Number[], Error> = Promise.all([nested()])
async function forward(): Promise<Number, Error> { return nested() }
"#,
        &[],
    );
    for error in ["ReadError", "CloseError"] {
        expect(
            &format!("const lost: Promise<Number, {error}> = Promise.resolve(nested())"),
            &["initializer-type-mismatch"],
        );
    }
}

#[test]
fn absent_handlers_forward_both_outcomes() {
    for method in ["then()", "catch()", "catch(undefined)", "catch(null)"] {
        expect(
            &format!("const result: Promise<Number, ReadError> = request().{method}"),
            &[],
        );
        expect(
            &format!("const lost: Promise<Number> = request().{method}"),
            &["initializer-type-mismatch"],
        );
    }
    expect(
        "const lost: Promise<String> = request().catch(() => \"fallback\")",
        &["initializer-type-mismatch"],
    );
}

#[test]
fn inherited_and_inferred_dispose_contracts_control_mode_and_effects() {
    for resource in [
        "declare class Base<R> { dispose(): R }\nclass Resource extends Base<Promise<void, CloseError>> {}",
        "class Resource { dispose() { return Promise.reject(new CloseError()) } }",
    ] {
        let body = |signature: &str, statement: &str| format!("{resource}\n{signature} {{ {statement} }}");
        expect(&body("function run(value: Resource): void", "using item = value"), &["using-resource-type"]);
        expect(&body("async function run(value: Resource): Promise<void>", "await using item = value"), &["promise-error-mismatch"]);
        expect(&body("async function run(value: Resource): Promise<void, CloseError>", "await using item = value"), &[]);
    }
    expect("class Resource { dispose() { return 1 } }\nfunction run(value: Resource): void { using item = value }", &["using-resource-type"]);
}

#[test]
fn null_resources_skip_registration_and_unqualified_disposable_can_reject() {
    expect("async function run(): Promise<void> { await using item: Nullable<Disposable<Promise<void, CloseError>>> = null }", &[]);
    expect(
        "async function run(value: Disposable): Promise<void> { await using item = value }",
        &["promise-error-mismatch"],
    );
}

#[test]
fn release_rejections_reach_only_the_nearest_matching_catch() {
    expect(
        r#"
async function run(value: Disposable<Promise<void, ReadError>>): Promise<void> {
  try { await using a = value } catch {}
  try { await using b = value } catch {}
}
"#,
        &[],
    );
    expect(
        r#"
async function run(value: Disposable<Promise<void, ReadError>>): Promise<void> {
  try { try { await using a = value } catch {} } catch {}
}
"#,
        &["catch-without-rejection"],
    );
    expect(
        r#"
async function run(value: Disposable<Promise<void, Union<ReadError, CloseError>>>): Promise<void, CloseError> {
  try { await using a = value } catch (error: ReadError) {}
}
"#,
        &[],
    );
    expect(
        "async function direct(): Promise<void, SuppressedError<Error, Error>> { await request() }",
        &["promise-error-mismatch"],
    );
}

#[test]
fn repeated_release_error_types_can_still_aggregate() {
    expect(
        r#"
async function one(value: Disposable<Promise<void, CloseError>>): Promise<void, CloseError> {
  await using first = value
}
async function two(first: Disposable<Promise<void, CloseError>>, second: Disposable<Promise<void, CloseError>>): Promise<void, CloseError> {
  await using a = first
  await using b = second
}
"#,
        &["promise-error-mismatch"],
    );
}

#[test]
fn separately_closed_blocks_do_not_combine_release_errors() {
    expect(
        r#"
async function choose(flag: Boolean, a: Disposable<Promise<void, ReadError>>, b: Disposable<Promise<void, CloseError>>): Promise<void, Union<ReadError, CloseError>> {
  if (flag) { await using first = a } else { await using second = b }
}
async function successive(a: Disposable<Promise<void, ReadError>>, b: Disposable<Promise<void, CloseError>>): Promise<void, Union<ReadError, CloseError>> {
  { await using first = a }
  { await using second = b }
}
"#,
        &[],
    );
}
