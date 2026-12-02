use tsp::check;

fn assert_codes(source: &str, expected: &[&str]) {
    let diagnostics = check(source).diagnostics;
    let codes: Vec<_> = diagnostics.iter().map(|item| item.code()).collect();
    assert_eq!(codes, expected, "{source}\n{diagnostics:#?}");
}

#[test]
fn explicit_and_inferred_calls_preserve_the_arrow_result_through_aliases() {
    assert_codes(
        r#"
const id = <T>(x: T): T => x
const alias = id
const explicit: Number = id<Number>(1)
const inferred: String = id('s')
const wrong: String = alias<Number>(1)
const alsoWrong: Number = alias('s')
alias<Number>('s')
alias<Number, String>(1)
"#,
        &[
            "initializer-type-mismatch",
            "initializer-type-mismatch",
            "argument-type",
            "type-argument-count",
        ],
    );
}

#[test]
fn inferred_arrow_returns_share_the_constrained_and_defaulted_parameter() {
    assert_codes(
        r#"
const onlyNumbers = <T extends Number>(x: T) => x
const alias = onlyNumbers
const a: Number = alias(1)
const b: String = alias(2)
alias<String>('s')
alias('s')
const create = <T = String>(): T => 's' as T
const c: Number = create()
"#,
        &[
            "initializer-type-mismatch",
            "type-argument-constraint",
            "type-argument-constraint",
        ],
    );
}

#[test]
fn generic_callback_contexts_rename_their_parameters() {
    assert_codes(
        r#"
function invoke(f: <U>(x: U) => U): Number { return f<Number>(1) }
const alias: <U>(x: U) => U = <T>(x): T => x
const n: Number = invoke(<V>(value: V): V => value)
const wrong: Number = alias('s')
"#,
        &["initializer-type-mismatch"],
    );
}

#[test]
fn descriptor_requirements_follow_the_arrow_alias_and_the_forwarded_slot() {
    assert_codes(
        r#"
const checked = <T>(value: T): Boolean => value instanceof T
const alias = checked
const pure = <T>(value: T): T => value
function forward<U>(value: U): Boolean { return alias<U>(value) }
function run(value: unknown): void {
  alias<Number>(1)
  pure<unknown>(value)
  alias<unknown>(value)
  forward<unknown>(value)
}
"#,
        &[
            "runtime-descriptor-unavailable",
            "runtime-descriptor-unavailable",
        ],
    );
}

#[test]
fn exported_generic_arrows_keep_their_binders_and_runtime_requirements() {
    use tsp::project::ProjectSource;
    let library = r#"
export const id = <T>(x: T): T => x
export const checked = <T>(x: T): Boolean => x instanceof T
"#;
    let main = r#"
import { id, checked } from "./arrows"
import type { Model } from "./model"
const alias = id
const n: Number = alias<Number>(1)
const wrong: Number = alias('s')
function test(x: Model): void {
    id<Model>(x)
    checked(x)
    checked<Model>(x)
}
"#;
    let errors = tsp::check_project_sources(&[
        ProjectSource::new("arrows.tsp", library),
        ProjectSource::new("model.tsp", "export class Model {}"),
        ProjectSource::new("main.tsp", main),
    ]);
    let codes: Vec<_> = errors
        .iter()
        .map(|entry| entry.diagnostic.code.as_deref())
        .collect();
    assert_eq!(
        codes,
        [
            Some("initializer-type-mismatch"),
            Some("runtime-descriptor-unavailable"),
            Some("runtime-descriptor-unavailable")
        ],
        "{errors:#?}"
    );
    let descriptor_sites: Vec<_> = errors
        .iter()
        .skip(1)
        .map(|entry| {
            assert_eq!(entry.path.to_str(), Some("main.tsp"));
            let span = entry.diagnostic.span;
            &main[span.start..span.end]
        })
        .collect();
    assert_eq!(descriptor_sites, ["checked", "Model"]);
}

#[test]
fn annotated_aliases_preserve_the_concrete_arrows_descriptor_slots() {
    assert_codes(
        r#"
type Predicate = <T>(x: unknown) => Boolean
const checked: Predicate = <T>(x: unknown): Boolean => x instanceof T
const pure: Predicate = <T>(x: unknown): Boolean => true
const alias = checked
alias<unknown>(1)
pure<unknown>(1)
"#,
        &["runtime-descriptor-unavailable"],
    );
}

#[test]
fn generic_arrow_can_be_used_as_a_concrete_callback() {
    assert_codes(
        r#"
function run(f: (n: Number) => Number): Number { return f(42) }
const id = <T>(x: T): T => x
const n: Number = run(id)
const direct: Number = run(<T>(x: T): T => x)
run(<T extends String>(x: T): T => x)
run(<T>(x: T): String => 'wrong')
"#,
        &["argument-type", "argument-type"],
    );
}

#[test]
fn concrete_callback_context_passes_its_instantiation_to_the_arrow() {
    assert_codes(
        r#"
const checked = <T>(x: T): Boolean => x instanceof T
const pure = <T>(x: T): Boolean => true
function invoke(f: (x: unknown) => Boolean): Boolean { return f(1) }
const invokeNumber = (f: (x: Number) => Boolean): Boolean => f(1)
const invokeOpaque = (f: (x: unknown) => Boolean): Boolean => f(1)
invoke(pure)
invokeNumber(checked)
invoke(checked)
invokeOpaque(checked)
const erased: (x: unknown) => Boolean = checked
"#,
        &[
            "runtime-descriptor-unavailable",
            "runtime-descriptor-unavailable",
            "runtime-descriptor-unavailable",
        ],
    );
}

#[test]
fn immediate_and_returned_generic_arrow_calls_use_the_selected_binders() {
    assert_codes(
        r#"
const n: String = (<T>(x: T): T => x)<Number>(1)
const outer = <T>(x: T) => <U extends T>(y: U): T => x
const s: String = outer('s')<String>('v')
const bad: Number = outer('s')<String>('v')
outer('s')<Number>(1)
"#,
        &[
            "initializer-type-mismatch",
            "type-argument-constraint",
            "type-argument-constraint",
            "type-argument-constraint",
        ],
    );
}
#[test]
fn comparisons_and_shifts_do_not_consume_a_later_generic_call_suffix() {
    let source = r#"
function id<T>(value: T): T { return value }
const condition = 1 < 2 && 3 > (1)
const mixed = (2 << 3) < id<Number>(4) || 16 >> (2) > 1
"#;
    let diagnostics = tsp::check(source).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
}
