use tsp::check;

fn expect(source: &str, codes: &[&str]) {
    let diagnostics = check(source).diagnostics;
    let actual: Vec<_> = diagnostics.iter().map(|d| d.code()).collect();
    assert_eq!(actual, codes, "{source}\n{diagnostics:#?}");
}

const STD: &str = "import type { Intersection, Union } from 'std';";

#[test]
fn transparent_alternatives_with_a_shared_type_name_keep_their_arguments() {
    let source = r#"
import { Transparent } from "std"
class Box<T> { constructor(public readonly value: T) {} }
@Transparent enum Boxes { Box<String>, Box<Number>, Box<String> }
const text: Boxes = new Box<String>("ok")
const number: Boxes = new Box<Number>(2)
"#;
    expect(source, &[]);
    expect(
        &format!("{source} const other: Boxes = new Box<Boolean>(true)"),
        &["initializer-type-mismatch"],
    );
}

#[test]
fn transparent_enum_values_use_their_member_types() {
    let enums = "import { Transparent } from 'std'; @Transparent enum Scalar { Number, String } @Transparent enum Wrapped<T> { T, Boolean }";
    expect(
        &format!(
            "{STD} {enums}
        const s: Scalar = 's'
        function wrap(n: Number): Wrapped<Scalar> {{ return n }}
        function unwrap(x: Scalar): Union<String,Number> {{ return x }}
        function rewrap(x: Union<String,Number>): Scalar {{ return x }}"
        ),
        &[],
    );
    for declaration in ["const b: Scalar = true", "const x: Wrapped<String> = 1"] {
        expect(
            &format!("{enums} {declaration}"),
            &["initializer-type-mismatch"],
        );
    }
    expect(
        "enum Tag { Str(s: String) } const t: Tag = 's'",
        &["initializer-type-mismatch"],
    );
    expect(
        "enum Code { Ok = 1 } const c: Code = 1",
        &["initializer-type-mismatch"],
    );
}

#[test]
fn local_alias_captures_the_type_before_distribution() {
    let defs = format!(
        "{STD}
        type Both = Union<Number,String>
        interface Keep<T> {{ type All = T; return match (T) {{ Number => All, _ => never }} }}
        interface Narrow<T> {{ return match (T) {{ Number => T, _ => never }} }}"
    );
    expect(
        &format!("{defs} const s: Keep<Both> = 's'; const n: Narrow<Both> = 1"),
        &[],
    );
    expect(
        &format!("{defs} const b: Keep<Both> = true"),
        &["initializer-type-mismatch"],
    );
    expect(
        &format!("{defs} const s: Narrow<Both> = 's'"),
        &["initializer-type-mismatch"],
    );
}

#[test]
fn generic_local_alias_distinguishes_captured_and_explicit_arguments() {
    let defs = format!(
        "{STD} type Both = Union<Number,String>
        interface Select<T> {{ type Pair<U = T> = readonly [T,U]
          return match (T) {{ Number => Pair<T>, _ => never }} }}"
    );
    expect(
        &format!(
            "{defs} function first(x: Select<Both>): Both {{ return x[0] }}
        function second(x: Select<Both>): Number {{ return x[1] }}"
        ),
        &[],
    );
    expect(
        &format!("{defs} function first(x: Select<Both>): Number {{ return x[0] }}"),
        &["return-type-mismatch"],
    );
}

#[test]
fn intersection_distributes_through_transparent_unions() {
    let defs = format!(
        "{STD} import {{ Transparent }} from 'std'; @Transparent enum Scalar {{ Number, String }}"
    );
    for operands in [
        "Boolean,Scalar",
        "Union<Number,String>,Boolean",
        "Boolean,Union<Number,String>",
    ] {
        expect(
            &format!("{defs} function empty(x: Intersection<{operands}>): never {{ return x }}"),
            &[],
        );
    }
    expect(
        &format!("{defs} const s: Intersection<Scalar,String> = 's'"),
        &[],
    );
    expect(
        &format!("{defs} const n: Intersection<Scalar,String> = 1"),
        &["initializer-type-mismatch"],
    );
}

#[test]
fn tuple_intersections_combine_reads_and_preserve_writes() {
    let defs = format!(
        "{STD} interface A {{ a: Number }} interface B {{ b: Number }}
        type Both = Intersection<readonly [A], readonly [B]>;"
    );
    expect(
        &format!(
            "{defs} function read(x: Both): Number {{ return x[0].a + x[0].b }}
        function empty(x: Intersection<[], [Number]>): never {{ return x }}
        function write(x: Intersection<[Number], readonly [unknown]>): void {{ x[0] = 2 }}"
        ),
        &[],
    );
    expect(
        &format!("{defs} function write(x: Both, v: Intersection<A,B>): void {{ x[0] = v }}"),
        &["operator-protocol"],
    );
    expect(
        &format!("{defs} function bad(x: [Number]): Intersection<[Number], [1]> {{ return x }}"),
        &["return-type-mismatch"],
    );
    expect(
        &format!(
            "{defs} function bad(x: [Number]): Intersection<[Number], readonly [1]> {{ return x }}"
        ),
        &["return-type-mismatch"],
    );
}

#[test]
fn validates_substituted_parents_at_instantiation_sites() {
    let defs = "interface Parent<T> extends T {} interface Pair<A,B> extends A,B {}
        interface I {} interface J extends I {} class C {} type Via<T> = Parent<T>;";
    expect(
        &format!("{defs} type Good = Pair<I,J>; type Nested = Parent<Parent<I>>"),
        &[],
    );
    for declaration in [
        "type Bad = Parent<C>",
        "function f(x: Via<C>): void {}",
        "type Bad = Parent<Parent<C>>",
    ] {
        expect(
            &format!("{defs} {declaration}"),
            &["interface-extends-class"],
        );
    }
    expect(
        &format!("{defs} function f(x: Parent<Number>): void {{}}"),
        &["invalid-heritage"],
    );
    for (declaration, message) in [
        (
            "type Alias = I; type Bad = Pair<I,Alias>",
            "duplicate inherited type",
        ),
        (
            "interface Loop extends Parent<Loop> {}",
            "circular inheritance",
        ),
    ] {
        let diagnostics = check(&format!("{defs} {declaration}")).diagnostics;
        assert_eq!(diagnostics.len(), 1, "{declaration}: {diagnostics:?}");
        assert!(
            diagnostics[0].diagnostic.message.contains(message),
            "{diagnostics:?}"
        );
    }
    expect(
        &format!("{defs} interface K extends I {{}} interface Diamond extends Pair<J,K> {{}}"),
        &[],
    );
}

#[test]
fn project_imports_use_the_declaring_modules_types() {
    use tsp::project::ProjectSource;
    let model = ProjectSource::new(
        "model.tsp",
        "
        import { Transparent } from 'std'
        export class Model {}
        @Transparent
        export enum Value<T = Model> { T, String }
        @Transparent
        export enum ModelOrText { Model, String }
        export interface Parent<T> extends T {}
    ",
    );
    let main = ProjectSource::new(
        "main.tsp",
        "
        import { Model as Item } from './model'
        import type { Value, ModelOrText, Parent } from './model'
        class Model {}
        const value: Value = new Item()
        const nested: ModelOrText = new Item()
        function bad(x: Parent<Item>): void {}
    ",
    );
    let diagnostics = tsp::check_project_sources(&[model, main]);
    let codes: Vec<_> = diagnostics
        .iter()
        .map(|d| d.diagnostic.code.as_deref())
        .collect();
    assert_eq!(codes, [Some("interface-extends-class")], "{diagnostics:#?}");
}

#[test]
fn transparent_constraints_expand_before_checking_sibling_parents() {
    let defs = "import { Transparent } from 'std'; interface X {} interface Y {}
        @Transparent interface Both<A,B> extends A,B {}
        interface Parent<A> extends A {} interface Pair<A,B> extends A,B {}";
    expect(
        &format!("{defs} type Good = Parent<Both<X,X>>; type Diamond = Parent<Both<X,Y>>"),
        &[],
    );
    expect(
        &format!("{defs} type Bad = Pair<Both<X,Y>,X>"),
        &["duplicate-inherited-type"],
    );
    expect(
        &format!("{defs} type Bad = Parent<Both<X,Number>>"),
        &["invalid-heritage"],
    );
}

#[test]
fn inherited_member_conflicts_are_checked_in_parameter_annotations() {
    let defs = "interface Pair<A,B> extends A,B {} interface Slot<T> { value: T }
        interface Text extends Slot<String> {} interface Count extends Slot<Number> {}";
    expect(
        &format!("{defs} function bad(x: Pair<Text,Count>): void {{}}"),
        &["inherited-member-conflict"],
    );
}

#[test]
fn ordinary_interfaces_only_extend_transparent_object_constraints() {
    let defs = "import { Transparent } from 'std'
        interface A { a: Number }
        class C {}
        @Transparent interface ObjectBoth<X, Y> extends X, Y {}
        @Transparent interface WithClass<X> extends X, C {}
        @Transparent interface WithString<X> extends X, String {}";
    expect(
        &format!("{defs} interface Good extends ObjectBoth<A, A> {{}}"),
        &[],
    );
    expect(
        &format!("{defs} interface Bad extends WithClass<A> {{}}"),
        &["invalid-transparent-heritage"],
    );
    expect(
        &format!("{defs} interface Bad extends WithString<A> {{}}"),
        &["invalid-transparent-heritage"],
    );
}

#[test]
fn defaulted_and_forwarded_parents_use_the_instantiation_bindings() {
    let defs = "interface I {} interface J {}
        interface Parent<T> extends T {} interface Forward<T> extends Parent<T> {}
        interface Pair<A,B = A> extends A,B {}";
    expect(&format!("{defs} type Good = Pair<I,J>"), &[]);
    expect(
        &format!("{defs} type Bad = Pair<I>"),
        &["duplicate-inherited-type"],
    );
    expect(
        &format!("{defs} type Bad = Forward<Boolean>"),
        &["invalid-heritage"],
    );
    expect(
        "namespace N { export interface Parent<T> extends T {} export interface I {} }
        type Good = N.Parent<N.I>",
        &[],
    );
}

#[test]
fn alias_defaults_and_alias_references_capture_the_declaration_scope() {
    let defs = format!(
        "{STD} type Both = Union<String,Number>
        interface Keep<T> {{ type All = T; type Pick<U = All> = U
          return match (T) {{ Number => Pick, _ => never }} }}"
    );
    expect(&format!("{defs} const s: Keep<Both> = 's'"), &[]);
    expect(
        &format!("{defs} const b: Keep<Both> = false"),
        &["initializer-type-mismatch"],
    );
}
