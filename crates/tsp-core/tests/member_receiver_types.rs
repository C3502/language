use tsp::{check, CheckPhase};

fn assert_diagnostics(source: &str, expected: &[(&str, &str)]) {
    let diagnostics = check(source).diagnostics;
    let actual = diagnostics
        .iter()
        .map(|entry| {
            assert_eq!(entry.phase, CheckPhase::Resolve);
            let span = entry.diagnostic.span;
            (entry.code(), &source[span.start..span.end])
        })
        .collect::<Vec<_>>();
    assert_eq!(actual, expected, "{diagnostics:#?}");
}

#[test]
fn method_body_checks_the_value_and_the_polymorphic_receiver_contract() {
    assert_diagnostics(
        r#"
class C {
    me(): this { return this }
    asBase(): C { return this }
    wrong(): String { return this }
    replaced(): this { return new C() }
}
interface I {
    me(): this { return this }
    bad(): Number { return this }
}
"#,
        &[
            ("return-type-mismatch", "this"),
            ("return-type-mismatch", "new C()"),
            ("return-type-mismatch", "this"),
        ],
    );
}

#[test]
fn inherited_and_extracted_methods_return_the_bound_instance() {
    assert_diagnostics(
        r#"
class Base { me(): this { return this } inferred() { return this } }
class Child extends Base { label: String = 'c' }
const child = new Child()
const same: Child = child.me()
const bound = child.me
const label: String = bound().label
const inferred: Child = child.inferred()
function needsChild(x: Child): void {}
needsChild(new Base().me())
needsChild(new Base().inferred())
"#,
        &[
            ("argument-type", "needsChild"),
            ("argument-type", "needsChild"),
        ],
    );
}

#[test]
fn interface_defaults_and_inherited_signatures_bind_the_receiving_type() {
    assert_diagnostics(
        r#"
interface Fluent {
    me(): this { return this }
    choose(other: this): this { return other }
}
interface Extended extends Fluent { label: String }
class Item implements Fluent { count: Number = 0 }
function read(value: Extended): String {
    const bound = value.me
    return bound().label
}
function use(item: Item, other: Fluent): void {
    const same: Item = item.me()
    const bound = item.choose
    const count: Number = bound(item).count
    bound(other)
}
"#,
        &[("argument-type", "bound")],
    );
}

#[test]
fn arrows_capture_the_receiver_and_functions_can_capture_a_saved_value() {
    assert_diagnostics(
        r#"
class Box<T> {
    value: T
    read(): T { return this.value }
    me(): this {
        const get = (): this => this
        const saved = get()
        function local(): Box<T> { return saved }
        return saved
    }
}
const get = new Box<Number>().me
const number: Number = get().read()
const wrong: String = get().read()
"#,
        &[("initializer-type-mismatch", "get().read()")],
    );
}

#[test]
fn ordinary_functions_and_module_scope_do_not_supply_a_receiver() {
    let source = r#"
const outside = this
type Invalid = this
class C {
    me(): this {
        function nested(): this { return this }
        return this
    }
}
"#;
    let diagnostics = check(source).diagnostics;
    let sites = diagnostics
        .iter()
        .map(|d| {
            let span = d.diagnostic.span;
            assert_eq!(&source[span.start..span.end], "this");
            (
                source[..span.start].lines().count(),
                d.code() == "unknown-type",
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        sites,
        [(2, false), (3, true), (6, true), (6, false)],
        "{diagnostics:#?}"
    );
}

#[test]
fn exported_methods_specialize_the_receiver_in_the_importing_module() {
    use tsp::{check_project_sources, project::ProjectSource};
    let library = r#"
export class Base {
    explicit(): this { return this }
    closure() { return () => this }
}
"#;
    let main = r#"
import { Base } from "./base"
class Child extends Base { value: Number = 1 }
const child = new Child()
const explicit = child.explicit
const get = child.closure()
const n: Number = explicit().value
const s: String = get().value
"#;
    let diagnostics = check_project_sources(&[
        ProjectSource::new("base.tsp", library),
        ProjectSource::new("main.tsp", main),
    ]);
    assert_eq!(diagnostics.len(), 1, "{diagnostics:#?}");
    let d = &diagnostics[0];
    assert_eq!(d.path.to_str(), Some("main.tsp"));
    assert_eq!(
        d.diagnostic.code.as_deref(),
        Some("initializer-type-mismatch")
    );
    let span = d.diagnostic.span;
    assert_eq!(&main[span.start..span.end], "get().value");
}

#[test]
fn static_members_bind_the_constructor_and_instance_fields_bind_the_instance() {
    assert_diagnostics(
        r#"
class Base {
    same: this
    static method(): this { return this }
}
class Child extends Base {
    value: Number = 1
    static text: String = 'child'
}
const ctor = Child.method
const text: String = ctor().text
const wrong: Number = ctor().text
const instance = new Child()
const value: Number = instance.same.value
const mismatch: String = instance.same.value
"#,
        &[
            ("initializer-type-mismatch", "ctor().text"),
            ("initializer-type-mismatch", "instance.same.value"),
        ],
    );
}

#[test]
fn an_override_cannot_widen_a_receiver_result_to_the_declaring_class() {
    assert_diagnostics(
        r#"
class Base { me(): this { return this } }
class Child extends Base {
    override me(): this { return this }
}
class Bad extends Base {
    override me(): Base { return new Base() }
}
"#,
        &[(
            "override-method-signature",
            "override me(): Base { return new Base() }",
        )],
    );
}

#[test]
fn primitive_interface_defaults_return_the_primitive_receiver() {
    assert_diagnostics(
        r#"
declare global {
    interface Number { me(): this { return this } }
}
const good: Number = (4).me()
const wrong: String = (4).me()
"#,
        &[("initializer-type-mismatch", "(4).me()")],
    );
}
