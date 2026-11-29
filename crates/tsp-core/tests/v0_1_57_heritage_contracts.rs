use tsp::{check, CheckPhase};

fn expect_validation(source: &str, expected: &[&str]) {
    let result = check(source);
    let actual: Vec<_> = result
        .diagnostics
        .iter()
        .map(|item| (item.phase, item.code()))
        .collect();
    let expected: Vec<_> = expected
        .iter()
        .map(|code| (CheckPhase::Validate, *code))
        .collect();
    assert_eq!(actual, expected, "{source}\n{result:?}");
}

#[test]
fn combines_inherited_property_contracts_after_substitution() {
    let parents = "type Count = Number
        interface Slot<T> { value: T }
        interface Numeric extends Slot<Count> {}
        interface Textual extends Slot<String> {}
        interface AlsoNumeric extends Slot<Number> {}";
    expect_validation(
        &format!("{parents}\ninterface Bad extends Numeric, Textual {{}}"),
        &["inherited-member-conflict"],
    );
    expect_validation(
        &format!("{parents}\ninterface Good extends Numeric, AlsoNumeric {{}}"),
        &[],
    );
    expect_validation("interface A { readonly value: Number } interface B { readonly value: String } interface Both extends B, A {}", &[]);
    expect_validation("class Base {} class Child extends Base {} interface A { readonly value: Base } interface B { value: Child } interface Both extends A, B {}", &[]);
    expect_validation("class Base {} class Child extends Base {} interface A { readonly value: Child } interface B { value: Base } interface Both extends B, A {}", &["inherited-member-conflict"]);
}

#[test]
fn merges_method_overloads_by_instantiated_parameter_signature() {
    let parents = "interface A<P> { read(value: P): Number }
        interface B { read(other: String): String }";
    expect_validation(
        &format!("{parents}\ninterface Overload extends A<Number>, B {{}}"),
        &[],
    );
    expect_validation(
        &format!("{parents}\ninterface Bad extends A<String>, B {{}}"),
        &["inherited-member-conflict"],
    );
    expect_validation("class Base {} class Child extends Base {} interface A { read<T>(value: T): Base } interface B { read<U>(other: U): Child } interface Both extends A, B {}", &[]);
}

#[test]
fn validates_concrete_arguments_for_generic_parent_lists() {
    let definitions = "interface Combined<A, B> extends A, B {}
        interface Text { slot: String } interface Count { slot: Number }
        interface AlsoText { slot: String }";
    for declaration in [
        "type Bad = Combined<Text, Count>",
        "interface Bad extends Combined<Count, Text> {}",
        "class Bad implements Combined<Text, Count> { slot: String = '' }",
    ] {
        expect_validation(
            &format!("{definitions}\n{declaration}"),
            &["inherited-member-conflict"],
        );
    }
    expect_validation(
        &format!("{definitions}\ntype Good = Combined<Text, AlsoText>"),
        &[],
    );
}

#[test]
fn keeps_all_readonly_constraints_when_a_writable_parent_is_added() {
    let parents = "interface A { readonly value: String }
        interface B { readonly value: Number }
        interface AB extends A, B {}
        interface C { value: Number }";
    expect_validation(
        &format!("{parents}\ninterface Bad extends C, AB {{}}"),
        &["inherited-member-conflict"],
    );
}

#[test]
fn checks_accessor_visibility_in_either_order_and_per_side() {
    for members in [
        "private get value(): Number { return 1 } public set value(v: Number) {}",
        "protected set value(v: Number) {} get value(): Number { return 1 }",
    ] {
        expect_validation(
            &format!("class C {{ {members} }}"),
            &["accessor-access-mismatch"],
        );
    }
    expect_validation("class C { get value(): Number { return 1 } public set value(v: Number) {} private static get value(): Number { return 2 } }", &[]);
}

#[test]
fn checks_access_to_implicit_super_constructor() {
    expect_validation(
        "class D extends C {} class C { private constructor() {} }",
        &["inaccessible-constructor"],
    );
    expect_validation(
        "class D extends C {} class C { protected constructor() {} }",
        &[],
    );
    expect_validation("class C { private constructor() {} } class Other {}", &[]);
}

#[test]
fn rejects_namespace_as_heritage_but_allows_namespaced_types() {
    for child in [
        "class Child extends N {}",
        "class Child implements N {}",
        "interface Child extends N {}",
    ] {
        expect_validation(&format!("{child}\nnamespace N {{}}"), &["invalid-heritage"]);
    }
    tsp::parse("namespace N { export class Base {} export interface Shape {} } class Child extends N.Base implements N.Shape {}").expect("qualified class and interface targets pass validation");
    expect_validation(
        "class Base {} namespace Base { export class Nested {} } class Child extends Base {}",
        &[],
    );
}

#[test]
fn class_instances_have_no_anonymous_call_signature() {
    expect_validation("interface Fn { (input: Number): String } class C implements Fn { call(input: Number): String { return String(input) } }", &["implements-call-signature"]);
    expect_validation("interface Mapper { call(input: Number): String } class C implements Mapper { call(input: Number): String { return String(input) } }", &[]);
}

#[test]
fn checks_constructor_interface_public_static_contracts() {
    let contract = "interface Factory { new (): C; readonly version: Number; create(): C }";
    for members in [
        "version: Number = 1",
        "private static version: Number = 1",
        "static readonly version: String = 'bad'",
        "static readonly version = 'bad'",
    ] {
        expect_validation(&format!("{contract} class C implements Factory {{ {members}; static create(): C {{ return new C() }} }}"), &["implements-static-member"]);
    }
    expect_validation(&format!("{contract} class Parent {{ static readonly version: Number = 1 }} class C extends Parent implements Factory {{ static create(): C {{ return new C() }} }}"), &[]);
}

#[test]
fn checks_static_method_contract_arity_and_result() {
    let contract = "interface Factory { new (): C; describe(value: Number): String }";
    for method in [
        "describe(): String { return '' }",
        "describe(value: String): String { return value }",
        "describe(value: Number): Number { return value }",
    ] {
        expect_validation(
            &format!("{contract} class C implements Factory {{ static {method} }}"),
            &["implements-static-member"],
        );
    }
    expect_validation(&format!("{contract} class C implements Factory {{ static describe(value: unknown): String {{ return '' }} }}"), &[]);
}
